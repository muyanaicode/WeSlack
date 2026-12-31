//! 面向零基础小白的「最后一公里」本地交付工具（Track 4）：
//! 1. 原件只读加水印（PNG / JPG / JPEG / WebP / PDF）：严格只读原件，输出仅落入独立导出目录，
//!    防御 ImageMagick `@file` / `%` 注入，并无条件校验原件 SHA-256 前后逐字节一致（fail-closed）；
//! 2. 一键生成带真实公式的 Excel 报价单（.xlsx）：纯 Rust 零外部依赖生成标准 OOXML 压缩包，
//!    含真实可算公式（`=C*D`、`=SUM(...)`、税额、总计、汇率折算），防御公式注入与非有限数值溢出，
//!    严格 XML 1.0 转义，零 `#REF!`，只读参考模板目录绝不改动原件；
//! 3. 安全打开/访达定位导出文件或导出目录（先 canonicalize 再校验敏感目录与 macOS bundle 拦截，
//!    全部外部进程严格使用显式 argv，零 `sh -c`、零模拟按键）。

use crate::agent_acp::{resolve_canonical_safe_path, validate_workspace_write_path};
use crate::error::{Result, WeSlackError};
use crate::storage::HybridStore;
use chrono::Local;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const SUPPORTED_IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "webp"];
const SUPPORTED_WATERMARK_EXTS: &[&str] = &["png", "jpg", "jpeg", "webp", "pdf"];
const SAFE_OPEN_FILE_EXTS: &[&str] = &["xlsx", "pdf", "png", "jpg", "jpeg", "webp"];
const MAX_WATERMARK_SOURCE_BYTES: u64 = 50 * 1024 * 1024;
const MAX_XLSX_TEMPLATE_BYTES: u64 = 10 * 1024 * 1024;
const MAX_PDF_WATERMARK_PAGES: usize = 120;

#[cfg(target_os = "macos")]
const O_NOFOLLOW_FLAG: i32 = 0x0100;
#[cfg(target_os = "linux")]
const O_NOFOLLOW_FLAG: i32 = 0x20000;
#[cfg(all(unix, not(any(target_os = "macos", target_os = "linux"))))]
const O_NOFOLLOW_FLAG: i32 = 0x0100;
const FORBIDDEN_BUNDLE_OR_EXEC_EXTS: &[&str] = &[
    "app",
    "workflow",
    "action",
    "framework",
    "plugin",
    "bundle",
    "prefpane",
    "pkg",
    "mpkg",
    "scptd",
    "scpt",
    "applescript",
    "command",
    "sh",
    "bash",
    "zsh",
    "csh",
    "ksh",
    "py",
    "rb",
    "pl",
    "dmg",
    "iso",
    "osax",
    "qlgenerator",
    "mdimporter",
    "kext",
    "xpc",
    "service",
    "terminal",
    "webloc",
    "inetloc",
    "fileloc",
    "mobileconfig",
];
const SENSITIVE_DIR_OR_FILE_NAMES: &[&str] = &[
    ".weslack",
    ".ssh",
    ".gnupg",
    ".aws",
    ".netrc",
    ".npmrc",
    ".git-credentials",
    ".kube",
    ".docker",
    ".env",
    "id_rsa",
    "id_ed25519",
    "id_ecdsa",
    "known_hosts",
    "authorized_keys",
];
const SENSITIVE_FILE_SUFFIXES: &[&str] = &[
    ".db",
    ".db-wal",
    ".db-shm",
    ".sqlite",
    ".sqlite3",
    ".pem",
    ".p12",
    ".pfx",
    ".key",
    ".keychain",
    ".keychain-db",
];
const ALLOWED_CURRENCIES: &[&str] = &["CNY", "USD", "EUR", "HKD", "GBP", "JPY"];
const MAX_WATERMARK_TEXT_CHARS: usize = 120;

static TEMP_DIR_COUNTER: AtomicU64 = AtomicU64::new(1);

const FONT_CANDIDATES: &[&str] = &[
    "/System/Library/Fonts/STHeiti Medium.ttc",
    "/System/Library/Fonts/STHeiti Light.ttc",
    "/System/Library/Fonts/Supplemental/Songti.ttc",
    "/System/Library/Fonts/PingFang.ttc",
    "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
    "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
    "/System/Library/Fonts/Supplemental/Arial.ttf",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Medium.ttc",
    "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
];

const INLINE_PIL_IMAGE_SCRIPT: &str = r#"
import math, sys
from PIL import Image, ImageDraw, ImageFont

src, dst, text, opacity_s, angle_s, font_path = sys.argv[1:7]
opacity = float(opacity_s)
angle = float(angle_s)
with Image.open(src) as im:
    orig_mode = im.mode
    rgba = im.convert("RGBA")
    w, h = rgba.size
    units = max(3.0, sum(1.05 if ord(ch) > 127 else 0.62 for ch in text))
    hero_pt = max(14, min(int((w * 0.44) / units), int(min(w, h) * 0.095), 140))
    flank_pt = max(12, int(hero_pt * 0.58))
    hero_font = ImageFont.truetype(font_path, size=hero_pt)
    flank_font = ImageFont.truetype(font_path, size=flank_pt)
    diag = int(math.hypot(w, h)) + 64
    layer = Image.new("RGBA", (diag, diag), (0, 0, 0, 0))
    draw = ImageDraw.Draw(layer)
    cx, cy = diag // 2, diag // 2
    ink_a = max(1, min(255, int(round(opacity * 255))))
    halo_a = max(1, min(255, int(round(opacity * 0.45 * 255))))
    flank_a = max(1, min(255, int(round(opacity * 0.55 * 255))))
    def draw_c(y_off, x_off, fnt, fill):
        bb = draw.textbbox((0, 0), text, font=fnt)
        draw.text((cx + x_off - (bb[2] - bb[0]) / 2, cy + y_off - (bb[3] - bb[1]) / 2), text, font=fnt, fill=fill)
    draw_c(1, 1, hero_font, (255, 255, 255, halo_a))
    draw_c(0, 0, hero_font, (110, 110, 110, ink_a))
    dy = max(int(h * 0.17), hero_pt + 12)
    dx = int(w * 0.06)
    draw_c(-dy, -dx, flank_font, (110, 110, 110, flank_a))
    draw_c(dy, dx, flank_font, (110, 110, 110, flank_a))
    rotated = layer.rotate(-angle, resample=Image.BICUBIC, expand=False)
    left, top = (diag - w) // 2, (diag - h) // 2
    comp = Image.alpha_composite(rgba, rotated.crop((left, top, left + w, top + h)))
    ext = dst.lower().rsplit(".", 1)[-1]
    if ext in ("jpg", "jpeg"):
        comp.convert("RGB").save(dst, format="JPEG", quality=92)
    elif ext == "webp":
        comp.convert("RGBA" if "A" in orig_mode else "RGB").save(dst, format="WEBP", quality=90)
    else:
        comp.save(dst, format="PNG")
"#;

const INLINE_FITZ_PDF_SCRIPT: &str = r#"
import sys
import fitz

src, dst, text, opacity_s, angle_s, font_path = sys.argv[1:7]
opacity = float(opacity_s)
angle = float(angle_s)
doc = fitz.open(src)
try:
    if len(doc) == 0:
        raise RuntimeError("empty pdf")
    if len(doc) > 120:
        raise RuntimeError("too many pdf pages (limit 120)")
    for page in doc:
        w, h = float(page.rect.width), float(page.rect.height)
        units = max(3.0, sum(1.05 if ord(ch) > 127 else 0.62 for ch in text))
        hero_pt = max(14, min(int((w * 0.44) / units), int(min(w, h) * 0.095), 140))
        tw = fitz.get_text_length(text, fontname="cjk", fontsize=hero_pt)
        center = fitz.Point(w / 2.0, h / 2.0)
        pivot = fitz.Point(center.x - tw / 2.0, center.y + hero_pt * 0.35)
        page.insert_text(
            pivot,
            text,
            fontname="cjk",
            fontfile=font_path,
            fontsize=hero_pt,
            color=(110 / 255.0, 110 / 255.0, 110 / 255.0),
            fill_opacity=opacity,
            morph=(center, fitz.Matrix(-angle)),
            overlay=True,
        )
    doc.save(dst, deflate=True)
    print(len(doc))
finally:
    doc.close()
"#;

const INLINE_CLONE_FILL_XLSX_SCRIPT: &str = r##"
import copy
import io
import json
import posixpath
import re
import sys
import xml.etree.ElementTree as ET
import zipfile

MAIN_NS = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
REL_NS = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
PKG_REL_NS = "http://schemas.openxmlformats.org/package/2006/relationships"
CT_NS = "http://schemas.openxmlformats.org/package/2006/content-types"
XML_NS = "http://www.w3.org/XML/1998/namespace"
MC_NS = "http://schemas.openxmlformats.org/markup-compatibility/2006"
WS_CONTENT_TYPE = "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"
WS_REL_TYPE = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet"

MAX_ENTRIES = 120
MAX_TOTAL_UNCOMPRESSED = 24 * 1024 * 1024
MAX_COMPRESSION_RATIO = 50.0

XXE_BYTES_RE = re.compile(rb"<!\s*(?:DOCTYPE|ENTITY)\b", re.IGNORECASE)
XXE_TEXT_RE = re.compile(r"<!\s*(?:DOCTYPE|ENTITY)\b", re.IGNORECASE)
XML_ENCODING_RE = re.compile(rb'<\?xml[^>]{0,200}\bencoding\s*=\s*["\']([^"\']+)["\']', re.IGNORECASE)
ALLOWED_XML_ENCODINGS = {"utf-8", "utf8", "us-ascii", "ascii"}
CELL_REF_RE = re.compile(r"^([A-Z]{1,3})(\d+)$")
FORMULA_TOKEN_RE = re.compile(
    r'"(?:[^"]|"")*"'
    r"|(?:'(?:[^']|'')*'|[A-Za-z0-9_\u4e00-\u9fff]+)!(?:\$?[A-Z]{1,3}\$?\d+(?::\$?[A-Z]{1,3}\$?\d+)?)"
    r"|(?<![A-Za-z0-9_!])(\$?[A-Z]{1,3})(\$?)(\d+):(\$?[A-Z]{1,3})(\$?)(\d+)(?![A-Za-z0-9_(])"
    r"|(?<![A-Za-z0-9_!:])(\$?[A-Z]{1,3})(\$?)(\d+)(?![A-Za-z0-9_(:])"
)
BIDI_CODEPOINTS = set(range(0x202A, 0x202F)) | set(range(0x2066, 0x206A)) | {0x200E, 0x200F, 0x061C}


def fail(code, msg):
    sys.stderr.write(f"{code}: {msg}\n")
    sys.exit(2)


def is_valid_xml_1_0_char(ch):
    code = ord(ch)
    return (
        code in (0x09, 0x0A, 0x0D)
        or (0x20 <= code <= 0xD7FF)
        or (0xE000 <= code <= 0xFFFD)
        or (0x10000 <= code <= 0x10FFFF)
    )


def clean_xml_text(raw):
    if raw is None:
        return ""
    return "".join(
        ch for ch in str(raw) if is_valid_xml_1_0_char(ch) and ord(ch) not in BIDI_CODEPOINTS
    )


def neutralize_excel_formula(raw):
    s = clean_xml_text(raw)
    dangerous = ("=", "+", "-", "@", "\t", "\r")
    if s.startswith(dangerous) or s.lstrip().startswith(dangerous):
        return "'" + s
    return s


def col_to_num(col):
    n = 0
    for ch in col:
        n = n * 26 + (ord(ch) - ord("A") + 1)
    return n


def num_to_col(n):
    chars = []
    while n > 0:
        n, rem = divmod(n - 1, 26)
        chars.append(chr(ord("A") + rem))
    return "".join(reversed(chars))


def extract_ns_map(xml_bytes):
    ns_map = {}
    for _ev, (prefix, uri) in ET.iterparse(io.BytesIO(xml_bytes), events=("start-ns",)):
        if prefix not in ns_map:
            ns_map[prefix] = uri
    return ns_map


def serialize_xml(root, default_ns, ns_map=None):
    ET.register_namespace("", default_ns)
    if ns_map:
        for prefix, uri in ns_map.items():
            if prefix and uri != default_ns:
                ET.register_namespace(prefix, uri)
    if default_ns == MAIN_NS:
        ET.register_namespace("r", REL_NS)
    ign_key = f"{{{MC_NS}}}Ignorable"
    raw = ET.tostring(root, encoding="utf-8", xml_declaration=True)
    if ign_key in root.attrib:
        head = raw.split(b">", 1)[0].decode("utf-8", errors="ignore")
        prefixes = [p for p in root.attrib[ign_key].split() if f"xmlns:{p}=" in head]
        if prefixes:
            root.set(ign_key, " ".join(prefixes))
        else:
            del root.attrib[ign_key]
        raw = ET.tostring(root, encoding="utf-8", xml_declaration=True)
    return raw


def check_xxe_bytes(name, data):
    lower_name = name.lower()
    stripped = (data[3:] if data.startswith(b"\xef\xbb\xbf") else data).lstrip()
    has_non_utf8_bom = data.startswith((b"\xff\xfe\x00\x00", b"\x00\x00\xfe\xff", b"\xff\xfe", b"\xfe\xff"))
    looks_xml = (
        lower_name.endswith(".xml")
        or lower_name.endswith(".rels")
        or stripped.startswith((b"<", b"<\x00", b"\x00<"))
        or has_non_utf8_bom
    )
    if not looks_xml:
        return
    if has_non_utf8_bom or b"\x00" in data:
        fail("SECURITY_ERROR", f"模板 XML 条目（{name}）使用非 UTF-8 编码或含空字节，出于 XXE 安全策略已拒绝处理。")
    enc_match = XML_ENCODING_RE.search(data[:512])
    if enc_match:
        declared_enc = enc_match.group(1).decode("ascii", errors="ignore").strip().lower()
        if declared_enc not in ALLOWED_XML_ENCODINGS:
            fail("SECURITY_ERROR", f"模板 XML 条目（{name}）声明了不受支持的字符编码（{declared_enc}），已拒绝处理。")
    try:
        decoded_utf8 = data.decode("utf-8")
    except UnicodeDecodeError:
        fail("SECURITY_ERROR", f"模板 XML 条目（{name}）不是有效的 UTF-8 编码，已拒绝处理。")
    if XXE_BYTES_RE.search(data) or XXE_TEXT_RE.search(decoded_utf8):
        fail("SECURITY_ERROR", f"模板 XML 条目（{name}）包含不安全的 DTD/ENTITY 声明，已拒绝处理。")


def read_safe_xlsx_zip(src_path):
    if not zipfile.is_zipfile(src_path):
        fail("INVALID_XLSX", "所选模板文件不是有效的 Excel (.xlsx) 压缩包，请确认文件未损坏后重试。")
    entries = {}
    seen_lower = set()
    entry_order = []
    total_uncompressed = 0
    try:
        with zipfile.ZipFile(src_path, "r") as zf:
            infos = zf.infolist()
            if len(infos) == 0:
                fail("INVALID_XLSX", "所选模板压缩包为空，无法套用。")
            if len(infos) > MAX_ENTRIES:
                fail("SECURITY_ERROR", "所选模板内部条目数超过 120 安全上限，已拒绝处理。")
            for info in infos:
                name = info.filename
                if (
                    not name
                    or name.startswith("/")
                    or "\\" in name
                    or "\x00" in name
                    or ":" in name
                    or ".." in name.split("/")
                ):
                    fail("SECURITY_ERROR", "所选模板包含非法或目录穿越条目路径，已拒绝处理。")
                unix_mode = (info.external_attr >> 16) & 0o170000
                if unix_mode == 0o120000:
                    fail("SECURITY_ERROR", "所选模板压缩包内含符号链接条目，已拒绝处理。")
                if info.is_dir():
                    continue
                lower_name = name.lower()
                if (
                    lower_name.startswith("xl/externallinks/")
                    or lower_name == "xl/connections.xml"
                    or lower_name.startswith("xl/querytables/")
                    or lower_name.startswith("xl/embeddings/")
                    or lower_name.startswith("xl/activex/")
                ):
                    fail("SECURITY_ERROR", "所选模板包含外部数据连接、嵌入对象或控件，出于安全策略已拒绝处理。")
                if name in entries or lower_name in seen_lower:
                    fail("SECURITY_ERROR", "所选模板压缩包包含重复条目，已拒绝处理。")
                seen_lower.add(lower_name)
                if info.file_size > MAX_TOTAL_UNCOMPRESSED:
                    fail("SECURITY_ERROR", "所选模板解压体积超过 24 MB 安全上限，已拒绝处理。")
                if info.file_size > 0 and info.compress_size == 0:
                    fail("SECURITY_ERROR", "所选模板压缩元数据异常，已拒绝处理。")
                if (
                    info.file_size > 0
                    and info.compress_size > 0
                    and (info.file_size / info.compress_size) > MAX_COMPRESSION_RATIO
                ):
                    fail("SECURITY_ERROR", "所选模板压缩比超过 50 倍安全上限，已拒绝处理。")
                chunks = []
                entry_len = 0
                with zf.open(info, "r") as fp:
                    while True:
                        chunk = fp.read(65536)
                        if not chunk:
                            break
                        entry_len += len(chunk)
                        total_uncompressed += len(chunk)
                        if total_uncompressed > MAX_TOTAL_UNCOMPRESSED:
                            fail("SECURITY_ERROR", "所选模板解压总大小超过 24 MB 安全上限，已拒绝处理。")
                        chunks.append(chunk)
                data = b"".join(chunks)
                if (
                    entry_len > 0
                    and info.compress_size > 0
                    and (entry_len / info.compress_size) > MAX_COMPRESSION_RATIO
                ):
                    fail("SECURITY_ERROR", "所选模板实际压缩比超过 50 倍安全上限，已拒绝处理。")
                check_xxe_bytes(name, data)
                entries[name] = data
                entry_order.append(name)
    except SystemExit:
        raise
    except Exception as exc:
        fail("INVALID_XLSX", f"无法解析所选 .xlsx 模板文件（可能已损坏）：{exc}")
    return entries, entry_order


def parse_xml_strict(entries, path):
    if path not in entries:
        fail("INVALID_XLSX", f"所选 .xlsx 模板缺少关键结构文件：{path}")
    try:
        return ET.fromstring(entries[path])
    except Exception as exc:
        fail("INVALID_XLSX", f"所选 .xlsx 模板 XML 结构损坏（{path}）：{exc}")


def resolve_rel_target(base_dir, target):
    t = (target or "").strip()
    if not t or "\\" in t or "\x00" in t:
        fail("SECURITY_ERROR", "模板关系目标路径无效，已拒绝处理。")
    if t.startswith("/"):
        norm = posixpath.normpath(t.lstrip("/"))
    else:
        norm = posixpath.normpath(posixpath.join(base_dir, t)) if base_dir else posixpath.normpath(t)
    if norm.startswith("..") or "/../" in f"/{norm}/":
        fail("SECURITY_ERROR", "模板关系目标存在路径穿越，已拒绝处理。")
    return norm


def load_shared_strings(entries, wb_dir, wb_rels_root):
    ss_path = None
    for rel in wb_rels_root.findall(f"{{{PKG_REL_NS}}}Relationship"):
        if rel.attrib.get("Type", "").endswith("/sharedStrings"):
            ss_path = resolve_rel_target(wb_dir, rel.attrib.get("Target", ""))
            break
    if ss_path is None and "xl/sharedStrings.xml" in entries:
        ss_path = "xl/sharedStrings.xml"
    if ss_path is None or ss_path not in entries:
        return []
    ss_root = parse_xml_strict(entries, ss_path)
    out = []
    for si in ss_root.findall(f"{{{MAIN_NS}}}si"):
        parts = []
        for child in si:
            if child.tag == f"{{{MAIN_NS}}}t":
                parts.append(child.text or "")
            elif child.tag == f"{{{MAIN_NS}}}r":
                for t in child.findall(f"{{{MAIN_NS}}}t"):
                    parts.append(t.text or "")
        out.append("".join(parts))
    return out


def get_cell_text(c_elem, shared_strings):
    t_attr = c_elem.attrib.get("t", "")
    if t_attr == "s":
        v = c_elem.find(f"{{{MAIN_NS}}}v")
        if v is not None and v.text is not None:
            try:
                idx = int(v.text.strip())
                if 0 <= idx < len(shared_strings):
                    return shared_strings[idx]
            except ValueError:
                return None
        return None
    if t_attr == "inlineStr":
        return "".join(t.text or "" for t in c_elem.findall(f".//{{{MAIN_NS}}}t"))
    if t_attr == "str":
        v = c_elem.find(f"{{{MAIN_NS}}}v")
        return v.text or "" if v is not None else ""
    return None


def set_cell_inline_str(c_elem, text):
    safe = neutralize_excel_formula(text)
    style = c_elem.attrib.get("s")
    ref = c_elem.attrib.get("r", "")
    c_elem.clear()
    if ref:
        c_elem.set("r", ref)
    if style is not None:
        c_elem.set("s", style)
    c_elem.set("t", "inlineStr")
    is_el = ET.SubElement(c_elem, f"{{{MAIN_NS}}}is")
    t_el = ET.SubElement(is_el, f"{{{MAIN_NS}}}t")
    if safe.startswith(" ") or safe.endswith(" ") or "\n" in safe:
        t_el.set(f"{{{XML_NS}}}space", "preserve")
    t_el.text = safe


def set_cell_number(c_elem, num_val):
    style = c_elem.attrib.get("s")
    ref = c_elem.attrib.get("r", "")
    c_elem.clear()
    if ref:
        c_elem.set("r", ref)
    if style is not None:
        c_elem.set("s", style)
    v_el = ET.SubElement(c_elem, f"{{{MAIN_NS}}}v")
    v_el.text = f"{float(num_val):.6f}"


def set_cell_formula(c_elem, formula, cached_val=None):
    clean_f = formula.lstrip("=")
    if "#REF!" in clean_f or "#VALUE!" in clean_f:
        fail("INVALID_XLSX", "模板公式重算后出现无效引用，已中止生成。")
    style = c_elem.attrib.get("s")
    ref = c_elem.attrib.get("r", "")
    c_elem.clear()
    if ref:
        c_elem.set("r", ref)
    if style is not None:
        c_elem.set("s", style)
    f_el = ET.SubElement(c_elem, f"{{{MAIN_NS}}}f")
    f_el.text = clean_f
    if cached_val is not None:
        v_el = ET.SubElement(c_elem, f"{{{MAIN_NS}}}v")
        v_el.text = f"{float(cached_val):.6f}"


def shift_formula_for_insert(formula, tpl_row, delta):
    clean = (formula or "").lstrip("=")
    if delta == 0:
        return clean

    def repl(m):
        if m.group(1) is not None:
            c1, d1, r1s, c2, d2, r2s = m.group(1), m.group(2), m.group(3), m.group(4), m.group(5), m.group(6)
            r1, r2 = int(r1s), int(r2s)
            if r1 == tpl_row and r2 == tpl_row:
                r2 = tpl_row + delta
            elif r1 <= tpl_row <= r2:
                r2 += delta
            elif r1 > tpl_row and r2 > tpl_row:
                r1 += delta
                r2 += delta
            return f"{c1}{d1}{r1}:{c2}{d2}{r2}"
        if m.group(7) is not None:
            c1, d1, r1s = m.group(7), m.group(8), m.group(9)
            r1 = int(r1s)
            if r1 > tpl_row:
                r1 += delta
            return f"{c1}{d1}{r1}"
        return m.group(0)

    return FORMULA_TOKEN_RE.sub(repl, clean)


def shift_below_refs_for_template_row(formula, tpl_row, delta):
    """Shift only references strictly below `tpl_row` (leaving same-row refs for per-row cloning)."""
    clean = (formula or "").lstrip("=")
    if delta == 0:
        return clean

    def repl(m):
        if m.group(1) is not None:
            c1, d1, r1s, c2, d2, r2s = m.group(1), m.group(2), m.group(3), m.group(4), m.group(5), m.group(6)
            r1, r2 = int(r1s), int(r2s)
            if r1 > tpl_row:
                r1 += delta
            if r2 > tpl_row:
                r2 += delta
            return f"{c1}{d1}{r1}:{c2}{d2}{r2}"
        if m.group(7) is not None:
            c1, d1, r1s = m.group(7), m.group(8), m.group(9)
            r1 = int(r1s)
            if r1 > tpl_row:
                r1 += delta
            return f"{c1}{d1}{r1}"
        return m.group(0)

    return FORMULA_TOKEN_RE.sub(repl, clean)


def rewrite_formula_for_cloned_row(formula, tpl_row, target_row):
    clean = (formula or "").lstrip("=")
    if target_row == tpl_row:
        return clean

    def repl(m):
        if m.group(1) is not None:
            c1, d1, r1s, c2, d2, r2s = m.group(1), m.group(2), m.group(3), m.group(4), m.group(5), m.group(6)
            r1 = target_row if int(r1s) == tpl_row else int(r1s)
            r2 = target_row if int(r2s) == tpl_row else int(r2s)
            return f"{c1}{d1}{r1}:{c2}{d2}{r2}"
        if m.group(7) is not None:
            c1, d1, r1s = m.group(7), m.group(8), m.group(9)
            r1 = target_row if int(r1s) == tpl_row else int(r1s)
            return f"{c1}{d1}{r1}"
        return m.group(0)

    return FORMULA_TOKEN_RE.sub(repl, clean)


def shift_ref_range(ref_str, tpl_row, delta):
    if delta == 0 or not ref_str:
        return ref_str
    parts = ref_str.split(":")
    if len(parts) != 2:
        m = CELL_REF_RE.match(ref_str)
        if m and int(m.group(2)) > tpl_row:
            return f"{m.group(1)}{int(m.group(2)) + delta}"
        return ref_str
    m1 = CELL_REF_RE.match(parts[0])
    m2 = CELL_REF_RE.match(parts[1])
    if not m1 or not m2:
        return ref_str
    r1, r2 = int(m1.group(2)), int(m2.group(2))
    if r1 == tpl_row and r2 == tpl_row:
        r2 = tpl_row + delta
    elif r1 <= tpl_row <= r2:
        r2 += delta
    elif r1 > tpl_row and r2 > tpl_row:
        r1 += delta
        r2 += delta
    return f"{m1.group(1)}{r1}:{m2.group(1)}{r2}"


def build_scalar_map(payload):
    fx = payload.get("usd_cny_rate")
    tax_dec = float(payload.get("tax_decimal", 0.0))
    return {
        "{{customer_name}}": str(payload.get("customer_name", "")),
        "{{quote_title}}": str(payload.get("quote_title", "")),
        "{{date}}": str(payload.get("date_str", "")),
        "{{quote_date}}": str(payload.get("date_str", "")),
        "{{currency}}": str(payload.get("currency", "CNY")),
        "{{notes}}": str(payload.get("notes", "")),
        "{{usd_cny_rate}}": f"{fx}" if fx is not None else "未设置",
        "{{fx_rate}}": f"{fx}" if fx is not None else "未设置",
        "{{tax_rate}}": f"{tax_dec * 100.0:.1f}%",
        "{{subtotal}}": f"{float(payload.get('subtotal', 0.0)):.2f}",
        "{{tax_amount}}": f"{float(payload.get('tax_amount', 0.0)):.2f}",
        "{{grand_total}}": f"{float(payload.get('grand_total', 0.0)):.2f}",
    }


def fill_placeholder_worksheet(ws_root, shared_strings, payload):
    sheet_data = ws_root.find(f"{{{MAIN_NS}}}sheetData")
    if sheet_data is None:
        return False, 0

    items = payload["items"]
    scalar_map = build_scalar_map(payload)
    rows = list(sheet_data.findall(f"{{{MAIN_NS}}}row"))

    # Locate repeating template row containing {{item.name}} (or fallback any {{item.*}})
    tpl_row_idx = None
    tpl_row_num = None
    for idx, row in enumerate(rows):
        r_num = int(row.attrib.get("r", str(idx + 1)))
        row_texts = [get_cell_text(c, shared_strings) or "" for c in row.findall(f"{{{MAIN_NS}}}c")]
        if any("{{item.name}}" in t for t in row_texts):
            tpl_row_idx = idx
            tpl_row_num = r_num
            break
    if tpl_row_idx is None:
        for idx, row in enumerate(rows):
            r_num = int(row.attrib.get("r", str(idx + 1)))
            row_texts = [get_cell_text(c, shared_strings) or "" for c in row.findall(f"{{{MAIN_NS}}}c")]
            if any("{{item." in t for t in row_texts):
                tpl_row_idx = idx
                tpl_row_num = r_num
                break

    had_item_row = tpl_row_idx is not None
    if had_item_row:
        tpl_row_elem = rows[tpl_row_idx]
        delta = len(items) - 1

        # Detect qty & unit_price columns and whether row already has formula/total placeholder
        qty_col = None
        price_col = None
        has_row_formula = False
        for c_idx, c in enumerate(tpl_row_elem.findall(f"{{{MAIN_NS}}}c")):
            ref = c.attrib.get("r", "")
            m = CELL_REF_RE.match(ref)
            col = m.group(1) if m else num_to_col(c_idx + 1)
            if c.find(f"{{{MAIN_NS}}}f") is not None:
                has_row_formula = True
            txt = (get_cell_text(c, shared_strings) or "").strip()
            if txt == "{{item.qty}}":
                qty_col = col
            elif txt == "{{item.unit_price}}":
                price_col = col
            elif txt in ("{{item.total}}", "{{item.subtotal}}", "{{item.amount}}"):
                has_row_formula = True

        # Shift rows > tpl_row_num downward and update all formulas (including below-row refs in tpl_row_elem)
        if delta > 0:
            for c in tpl_row_elem.findall(f"{{{MAIN_NS}}}c"):
                f_el = c.find(f"{{{MAIN_NS}}}f")
                if f_el is not None and f_el.text:
                    shifted = shift_below_refs_for_template_row(f_el.text, tpl_row_num, delta)
                    if "#REF!" in shifted:
                        fail("INVALID_XLSX", "扩展明细行后公式出现无效引用，已中止生成。")
                    f_el.text = shifted
            for row in rows:
                r_num = int(row.attrib.get("r", "0"))
                if r_num == tpl_row_num:
                    continue
                new_r = r_num + delta if r_num > tpl_row_num else r_num
                if new_r != r_num:
                    row.set("r", str(new_r))
                for c in row.findall(f"{{{MAIN_NS}}}c"):
                    if new_r != r_num:
                        ref = c.attrib.get("r", "")
                        m = CELL_REF_RE.match(ref)
                        if m:
                            c.set("r", f"{m.group(1)}{new_r}")
                    f_el = c.find(f"{{{MAIN_NS}}}f")
                    if f_el is not None and f_el.text:
                        shifted = shift_formula_for_insert(f_el.text, tpl_row_num, delta)
                        if "#REF!" in shifted:
                            fail("INVALID_XLSX", "扩展明细行后公式出现无效引用，已中止生成。")
                        f_el.text = shifted
                        for attr in ("t", "si", "ref", "ca"):
                            f_el.attrib.pop(attr, None)
                        v_el = c.find(f"{{{MAIN_NS}}}v")
                        if v_el is not None:
                            c.remove(v_el)

            # Shift mergeCells & dimension if present
            merge_cells = ws_root.find(f"{{{MAIN_NS}}}mergeCells")
            if merge_cells is not None:
                for mc in merge_cells.findall(f"{{{MAIN_NS}}}mergeCell"):
                    if "ref" in mc.attrib:
                        mc.set("ref", shift_ref_range(mc.attrib["ref"], tpl_row_num, delta))
            dim = ws_root.find(f"{{{MAIN_NS}}}dimension")
            if dim is not None and "ref" in dim.attrib:
                dim.set("ref", shift_ref_range(dim.attrib["ref"], tpl_row_num, delta))

        # Clone template row for every item
        cloned_rows = []
        for item_idx, item in enumerate(items):
            target_r = tpl_row_num + item_idx
            new_row = copy.deepcopy(tpl_row_elem)
            new_row.set("r", str(target_r))
            line_total = float(item["qty"]) * float(item["unit_price"])
            item_tokens = {
                "{{item.index}}": str(item_idx + 1),
                "{{item.no}}": str(item_idx + 1),
                "{{item.name}}": str(item["name"]),
                "{{item.qty}}": str(item["qty"]),
                "{{item.unit_price}}": str(item["unit_price"]),
                "{{item.note}}": str(item.get("note") or ""),
            }
            occupied_cols = set()
            for c_idx, c in enumerate(new_row.findall(f"{{{MAIN_NS}}}c")):
                ref = c.attrib.get("r", "")
                m = CELL_REF_RE.match(ref)
                col = m.group(1) if m else num_to_col(c_idx + 1)
                c.set("r", f"{col}{target_r}")
                occupied_cols.add(col)

                f_el = c.find(f"{{{MAIN_NS}}}f")
                if f_el is not None and f_el.text:
                    rewritten = rewrite_formula_for_cloned_row(f_el.text, tpl_row_num, target_r)
                    set_cell_formula(c, rewritten, line_total if (qty_col and price_col and qty_col in rewritten and price_col in rewritten and "*" in rewritten) else None)
                    continue

                txt = get_cell_text(c, shared_strings)
                if txt is None:
                    continue
                stripped = txt.strip()
                if stripped in ("{{item.index}}", "{{item.no}}"):
                    set_cell_number(c, item_idx + 1)
                elif stripped == "{{item.qty}}":
                    set_cell_number(c, item["qty"])
                elif stripped == "{{item.unit_price}}":
                    set_cell_number(c, item["unit_price"])
                elif stripped in ("{{item.total}}", "{{item.subtotal}}", "{{item.amount}}"):
                    qc = qty_col or "C"
                    pc = price_col or "D"
                    set_cell_formula(c, f"{qc}{target_r}*{pc}{target_r}", line_total)
                elif stripped == "{{item.name}}":
                    set_cell_inline_str(c, item["name"])
                elif stripped == "{{item.note}}":
                    set_cell_inline_str(c, item.get("note") or "")
                elif "{{" in txt:
                    replaced = txt
                    for k, v in item_tokens.items():
                        replaced = replaced.replace(k, v)
                    for k, v in scalar_map.items():
                        replaced = replaced.replace(k, v)
                    set_cell_inline_str(c, replaced)

            if not has_row_formula and qty_col and price_col:
                next_col_num = max(col_to_num(qty_col), col_to_num(price_col)) + 1
                next_col = num_to_col(next_col_num)
                if next_col not in occupied_cols:
                    fc = ET.Element(f"{{{MAIN_NS}}}c", {"r": f"{next_col}{target_r}"})
                    set_cell_formula(fc, f"{qty_col}{target_r}*{price_col}{target_r}", line_total)
                    # Insert in strictly ascending OOXML column order so Excel never triggers a repair prompt.
                    insert_pos = len(new_row)
                    for idx_child, child in enumerate(list(new_row)):
                        cm = CELL_REF_RE.match(child.attrib.get("r", ""))
                        if cm and col_to_num(cm.group(1)) > next_col_num:
                            insert_pos = idx_child
                            break
                    new_row.insert(insert_pos, fc)

            cloned_rows.append(new_row)

        # Replace tpl_row_elem in sheetData at exact position
        children = list(sheet_data)
        pos = children.index(tpl_row_elem)
        sheet_data.remove(tpl_row_elem)
        for offset, cr in enumerate(cloned_rows):
            sheet_data.insert(pos + offset, cr)

    # Substitute scalar placeholders across all non-formula cells in this sheet
    fx = payload.get("usd_cny_rate")
    tax_dec = float(payload.get("tax_decimal", 0.0))
    for row in sheet_data.findall(f"{{{MAIN_NS}}}row"):
        for c in row.findall(f"{{{MAIN_NS}}}c"):
            if c.find(f"{{{MAIN_NS}}}f") is not None:
                continue
            txt = get_cell_text(c, shared_strings)
            if not txt or "{{" not in txt:
                continue
            stripped = txt.strip()
            if stripped in ("{{usd_cny_rate}}", "{{fx_rate}}") and fx is not None:
                set_cell_number(c, fx)
            elif stripped == "{{tax_rate}}":
                set_cell_number(c, tax_dec)
            elif stripped == "{{subtotal}}":
                set_cell_number(c, payload["subtotal"])
            elif stripped == "{{tax_amount}}":
                set_cell_number(c, payload["tax_amount"])
            elif stripped == "{{grand_total}}":
                set_cell_number(c, payload["grand_total"])
            else:
                replaced = txt
                for k, v in scalar_map.items():
                    replaced = replaced.replace(k, v)
                set_cell_inline_str(c, replaced)

    # Verify zero #REF! and count real formulas in this sheet
    formula_count = 0
    for f_el in sheet_data.findall(f".//{{{MAIN_NS}}}f"):
        ftxt = (f_el.text or "").strip()
        if ftxt:
            if "#REF!" in ftxt or "#VALUE!" in ftxt:
                fail("INVALID_XLSX", "模板公式检查发现无效引用，已中止生成。")
            formula_count += 1

    return had_item_row, formula_count


def build_appended_quote_sheet(payload):
    ws = ET.Element(f"{{{MAIN_NS}}}worksheet")
    cols = ET.SubElement(ws, f"{{{MAIN_NS}}}cols")
    for idx, width in ((1, "10"), (2, "34"), (3, "14"), (4, "20"), (5, "20"), (6, "26")):
        ET.SubElement(cols, f"{{{MAIN_NS}}}col", {"min": str(idx), "max": str(idx), "width": width, "customWidth": "1"})
    sd = ET.SubElement(ws, f"{{{MAIN_NS}}}sheetData")

    def add_row(r_num, ht=None):
        attrs = {"r": str(r_num)}
        if ht is not None:
            attrs["ht"] = str(ht)
            attrs["customHeight"] = "1"
        return ET.SubElement(sd, f"{{{MAIN_NS}}}row", attrs)

    def add_str(row_el, ref, text, user_text=False):
        c = ET.SubElement(row_el, f"{{{MAIN_NS}}}c", {"r": ref, "t": "inlineStr"})
        safe = neutralize_excel_formula(text) if user_text else clean_xml_text(text)
        is_el = ET.SubElement(c, f"{{{MAIN_NS}}}is")
        t_el = ET.SubElement(is_el, f"{{{MAIN_NS}}}t")
        if safe.startswith(" ") or safe.endswith(" ") or "\n" in safe:
            t_el.set(f"{{{XML_NS}}}space", "preserve")
        t_el.text = safe

    def add_num(row_el, ref, val):
        c = ET.SubElement(row_el, f"{{{MAIN_NS}}}c", {"r": ref})
        v = ET.SubElement(c, f"{{{MAIN_NS}}}v")
        v.text = f"{float(val):.6f}"

    def add_formula(row_el, ref, formula, cached_val):
        c = ET.SubElement(row_el, f"{{{MAIN_NS}}}c", {"r": ref})
        f_el = ET.SubElement(c, f"{{{MAIN_NS}}}f")
        f_el.text = formula
        v_el = ET.SubElement(c, f"{{{MAIN_NS}}}v")
        v_el.text = f"{float(cached_val):.6f}"

    currency = payload["currency"]
    fx = payload.get("usd_cny_rate")
    tax_dec = float(payload.get("tax_decimal", 0.0))

    r1 = add_row(1, 26)
    add_str(r1, "A1", payload["quote_title"], user_text=True)

    r2 = add_row(2)
    add_str(r2, "A2", "客户名称")
    add_str(r2, "B2", payload["customer_name"], user_text=True)
    add_str(r2, "C2", "报价日期")
    add_str(r2, "D2", payload["date_str"])

    r3 = add_row(3)
    add_str(r3, "A3", "报价币种")
    add_str(r3, "B3", currency)
    add_str(r3, "C3", "美元汇率 (1 USD = CNY)")
    if fx is not None:
        add_num(r3, "D3", fx)
    else:
        add_str(r3, "D3", "未设置")

    r4 = add_row(4)
    add_str(r4, "A4", "税率")
    add_num(r4, "B4", tax_dec)
    add_str(r4, "C4", "备注说明")
    add_str(r4, "D4", f"套用只读模板：{payload['template_stem']}（原工作表与原模板均完好未改动）", user_text=True)

    r6 = add_row(6, 22)
    add_str(r6, "A6", "序号")
    add_str(r6, "B6", "产品名称 / 规格")
    add_str(r6, "C6", "数量")
    add_str(r6, "D6", f"单价 ({currency})")
    add_str(r6, "E6", f"小计 ({currency})")
    add_str(r6, "F6", "备注")

    first_item_row = 7
    formula_count = 0
    items = payload["items"]
    for idx, item in enumerate(items):
        r = first_item_row + idx
        line_total = float(item["qty"]) * float(item["unit_price"])
        row_el = add_row(r)
        add_num(row_el, f"A{r}", idx + 1)
        add_str(row_el, f"B{r}", item["name"], user_text=True)
        add_num(row_el, f"C{r}", item["qty"])
        add_num(row_el, f"D{r}", item["unit_price"])
        add_formula(row_el, f"E{r}", f"C{r}*D{r}", line_total)
        add_str(row_el, f"F{r}", item.get("note") or "", user_text=True)
        formula_count += 1

    last_item_row = first_item_row + len(items) - 1
    sub_row = last_item_row + 1
    tax_row = sub_row + 1
    grand_row = tax_row + 1

    r_sub = add_row(sub_row)
    add_str(r_sub, f"D{sub_row}", "小计 (Subtotal)")
    add_formula(r_sub, f"E{sub_row}", f"SUM(E{first_item_row}:E{last_item_row})", payload["subtotal"])
    formula_count += 1

    r_tax = add_row(tax_row)
    add_str(r_tax, f"D{tax_row}", "税额 (Tax)")
    add_formula(r_tax, f"E{tax_row}", f"E{sub_row}*$B$4", payload["tax_amount"])
    formula_count += 1

    r_grand = add_row(grand_row, 22)
    add_str(r_grand, f"D{grand_row}", f"总计 ({currency})")
    add_formula(r_grand, f"E{grand_row}", f"E{sub_row}+E{tax_row}", payload["grand_total"])
    formula_count += 1

    next_row = grand_row + 1
    conv_cur = payload.get("converted_currency")
    conv_val = payload.get("converted_total")
    if conv_cur == "USD" and conv_val is not None:
        r_fx = add_row(next_row)
        add_str(r_fx, f"D{next_row}", "折合美元 (USD)")
        add_formula(r_fx, f"E{next_row}", f"E{grand_row}/$D$3", conv_val)
        formula_count += 1
        next_row += 1
    elif conv_cur == "CNY" and conv_val is not None:
        r_fx = add_row(next_row)
        add_str(r_fx, f"D{next_row}", "折合人民币 (CNY)")
        add_formula(r_fx, f"E{next_row}", f"E{grand_row}*$D$3", conv_val)
        formula_count += 1
        next_row += 1

    notes = (payload.get("notes") or "").strip()
    if notes:
        next_row += 1
        r_note = add_row(next_row)
        add_str(r_note, f"A{next_row}", "条款说明")
        add_str(r_note, f"B{next_row}", notes, user_text=True)

    return serialize_xml(ws, MAIN_NS), formula_count


def append_new_worksheet(entries, entry_order, wb_root, wb_dir, wb_rels_root, ct_root, payload):
    sheets_el = wb_root.find(f"{{{MAIN_NS}}}sheets")
    existing_sheets = list(sheets_el.findall(f"{{{MAIN_NS}}}sheet"))
    existing_names_lower = {(s.attrib.get("name") or "").lower() for s in existing_sheets}
    existing_ids = []
    for s in existing_sheets:
        try:
            existing_ids.append(int(s.attrib.get("sheetId", "0")))
        except ValueError:
            pass
    new_sheet_id = max(existing_ids, default=0) + 1

    existing_rids = set()
    max_rid_num = 0
    for rel in wb_rels_root.findall(f"{{{PKG_REL_NS}}}Relationship"):
        rid = rel.attrib.get("Id", "")
        existing_rids.add(rid)
        m = re.match(r"^rId(\d+)$", rid)
        if m:
            max_rid_num = max(max_rid_num, int(m.group(1)))
    rid_num = max_rid_num + 1
    while f"rId{rid_num}" in existing_rids:
        rid_num += 1
    new_rid = f"rId{rid_num}"

    sheet_num = len(existing_sheets) + 1
    ws_rel_target = f"worksheets/sheet{sheet_num}.xml"
    ws_zip_path = posixpath.join(wb_dir, ws_rel_target) if wb_dir else ws_rel_target
    while ws_zip_path in entries:
        sheet_num += 1
        ws_rel_target = f"worksheets/sheet{sheet_num}.xml"
        ws_zip_path = posixpath.join(wb_dir, ws_rel_target) if wb_dir else ws_rel_target

    base_name = "自动算价明细"
    cand_name = base_name
    suffix = 2
    while cand_name.lower() in existing_names_lower:
        cand_name = f"{base_name}_{suffix}"
        suffix += 1

    ws_bytes, formula_count = build_appended_quote_sheet(payload)
    entries[ws_zip_path] = ws_bytes
    entry_order.append(ws_zip_path)

    ET.SubElement(
        sheets_el,
        f"{{{MAIN_NS}}}sheet",
        {"name": cand_name, "sheetId": str(new_sheet_id), f"{{{REL_NS}}}id": new_rid},
    )
    ET.SubElement(
        wb_rels_root,
        f"{{{PKG_REL_NS}}}Relationship",
        {"Id": new_rid, "Type": WS_REL_TYPE, "Target": ws_rel_target},
    )
    ET.SubElement(
        ct_root,
        f"{{{CT_NS}}}Override",
        {"PartName": f"/{ws_zip_path}", "ContentType": WS_CONTENT_TYPE},
    )
    return cand_name, formula_count


DANGEROUS_TEMPLATE_FORMULA_RE = re.compile(
    r"(?:\b(?:WEBSERVICE|HYPERLINK|FILTERXML|RTD|CALL|REGISTER\.ID|EXEC|SQL\.REQUEST)\s*\(|\[\d+\]|!.*\|)",
    re.IGNORECASE,
)
ITEM_PLACEHOLDER_TOKEN_RE = re.compile(r"\{\{item\.[A-Za-z0-9_]+\}\}")


def fill_scalar_only_mode2_fallback(ws_root, shared_strings, payload, appended_sheet_name):
    """Mode 2 bail-out helper: substitute scalar placeholders in-place WITHOUT shifting rows,
    and replace any {{item.*}} placeholders with a clean pointer to the appended formula sheet
    so zero raw template tokens remain while shared formulas / definedNames stay 100% intact."""
    sheet_data = ws_root.find(f"{{{MAIN_NS}}}sheetData")
    if sheet_data is None:
        return
    scalar_map = build_scalar_map(payload)
    pointer_note = f"详见「{appended_sheet_name}」工作表"
    for c in sheet_data.findall(f".//{{{MAIN_NS}}}c"):
        if c.find(f"{{{MAIN_NS}}}f") is not None:
            continue
        txt = get_cell_text(c, shared_strings)
        if not txt or "{{" not in txt:
            continue
        new_txt = txt
        for k, v in scalar_map.items():
            if k in new_txt:
                new_txt = new_txt.replace(k, v)
        if "{{item.name}}" in new_txt:
            new_txt = new_txt.replace("{{item.name}}", pointer_note)
        if "{{item." in new_txt:
            new_txt = ITEM_PLACEHOLDER_TOKEN_RE.sub("", new_txt)
        if new_txt != txt:
            set_cell_inline_str(c, new_txt)


def main():
    src_xlsx, dst_xlsx, payload_path = sys.argv[1:4]
    with open(payload_path, "r", encoding="utf-8") as fp:
        payload = json.load(fp)

    entries, entry_order = read_safe_xlsx_zip(src_xlsx)
    ct_ns = extract_ns_map(entries["[Content_Types].xml"]) if "[Content_Types].xml" in entries else {}
    ct_root = parse_xml_strict(entries, "[Content_Types].xml")

    wb_path = "xl/workbook.xml"
    if "_rels/.rels" in entries:
        root_rels = parse_xml_strict(entries, "_rels/.rels")
        for rel in root_rels.findall(f"{{{PKG_REL_NS}}}Relationship"):
            if rel.attrib.get("Type", "").endswith("/officeDocument"):
                wb_path = resolve_rel_target("", rel.attrib.get("Target", "xl/workbook.xml"))
                break

    wb_dir = posixpath.dirname(wb_path)
    wb_base = posixpath.basename(wb_path)
    wb_rels_path = posixpath.join(wb_dir, "_rels", f"{wb_base}.rels") if wb_dir else posixpath.join("_rels", f"{wb_base}.rels")

    wb_ns = extract_ns_map(entries[wb_path]) if wb_path in entries else {}
    wb_rels_ns = extract_ns_map(entries[wb_rels_path]) if wb_rels_path in entries else {}
    wb_root = parse_xml_strict(entries, wb_path)
    wb_rels_root = parse_xml_strict(entries, wb_rels_path)

    sheets_el = wb_root.find(f"{{{MAIN_NS}}}sheets")
    if sheets_el is None:
        fail("INVALID_XLSX", "所选 .xlsx 模板缺少工作表清单。")
    sheet_elems = list(sheets_el.findall(f"{{{MAIN_NS}}}sheet"))
    if not sheet_elems:
        fail("INVALID_XLSX", "所选 .xlsx 模板不包含任何工作表。")

    # Reject external-target or dangerous data/object relationships across ALL .rels parts
    # and reject external data sources inside pivot caches.
    forbidden_rel_suffixes = (
        "/externallink",
        "/connections",
        "/querytable",
        "/oleobject",
        "/package",
        "/control",
    )
    for part_name, part_bytes in entries.items():
        lower_part = part_name.lower()
        if lower_part.endswith(".rels"):
            rel_root = parse_xml_strict(entries, part_name)
            for rel in rel_root.findall(f"{{{PKG_REL_NS}}}Relationship"):
                tmode = (rel.attrib.get("TargetMode") or "").strip().lower()
                rtype = (rel.attrib.get("Type") or "").strip().lower()
                rtgt = (rel.attrib.get("Target") or "").strip().lower()
                if tmode == "external" or rtype.endswith(forbidden_rel_suffixes) or "externallinks/" in rtgt:
                    fail("SECURITY_ERROR", "所选模板包含外部链接或外部数据连接关系，出于安全策略已拒绝处理。")
        elif lower_part.startswith("xl/pivotcache/") and lower_part.endswith(".xml"):
            pc_text = part_bytes.decode("utf-8", errors="ignore").lower()
            if "externaldata" in pc_text or 'type="external"' in pc_text or "type='external'" in pc_text:
                fail("SECURITY_ERROR", "所选模板透视表包含外部数据源连接，出于安全策略已拒绝处理。")

    rid_to_target = {}
    for rel in wb_rels_root.findall(f"{{{PKG_REL_NS}}}Relationship"):
        rid_to_target[rel.attrib.get("Id", "")] = rel.attrib.get("Target", "")

    sheet_paths = []
    for s in sheet_elems:
        rid = s.attrib.get(f"{{{REL_NS}}}id", "")
        if rid not in rid_to_target:
            fail("INVALID_XLSX", "所选 .xlsx 模板工作表关系缺失。")
        ws_path = resolve_rel_target(wb_dir, rid_to_target[rid])
        if ws_path not in entries:
            fail("INVALID_XLSX", f"所选 .xlsx 模板缺少工作表文件：{ws_path}")
        sheet_paths.append(ws_path)

    # Clear stale calcChain.xml so Excel cleanly recalculates formulas on open
    calc_chain_paths = [p for p in list(entries.keys()) if p.lower().endswith("/calcchain.xml") or p.lower() == "calcchain.xml"]
    for cp in calc_chain_paths:
        entries.pop(cp, None)
        if cp in entry_order:
            entry_order.remove(cp)
    for rel in list(wb_rels_root.findall(f"{{{PKG_REL_NS}}}Relationship")):
        if rel.attrib.get("Type", "").lower().endswith("/calcchain") or "calcchain.xml" in rel.attrib.get("Target", "").lower():
            wb_rels_root.remove(rel)
    for ov in list(ct_root.findall(f"{{{CT_NS}}}Override")):
        if ov.attrib.get("PartName", "").lower().endswith("/calcchain.xml"):
            ct_root.remove(ov)

    calc_pr = wb_root.find(f"{{{MAIN_NS}}}calcPr")
    if calc_pr is not None:
        calc_pr.set("fullCalcOnLoad", "1")
    else:
        new_calc = ET.Element(f"{{{MAIN_NS}}}calcPr", {"fullCalcOnLoad": "1"})
        insert_idx = len(wb_root)
        after_calc_tags = {
            f"{{{MAIN_NS}}}oleSize",
            f"{{{MAIN_NS}}}customWorkbookViews",
            f"{{{MAIN_NS}}}pivotCaches",
            f"{{{MAIN_NS}}}smartTagPr",
            f"{{{MAIN_NS}}}smartTagTypes",
            f"{{{MAIN_NS}}}webPublishing",
            f"{{{MAIN_NS}}}fileRecoveryPr",
            f"{{{MAIN_NS}}}webPublishObjects",
            f"{{{MAIN_NS}}}extLst",
        }
        for i, child in enumerate(list(wb_root)):
            if child.tag in after_calc_tags:
                insert_idx = i
                break
        wb_root.insert(insert_idx, new_calc)

    shared_strings = load_shared_strings(entries, wb_dir, wb_rels_root)

    # Inspect worksheets for placeholder tags ({{item.name}} / {{customer_name}})
    sheet_names_by_path = {}
    sheets_container = wb_root.find(f"{{{MAIN_NS}}}sheets")
    if sheets_container is not None:
        rel_targets = {
            rel.attrib.get("Id", ""): rel.attrib.get("Target", "")
            for rel in wb_rels_root.findall(f"{{{PKG_REL_NS}}}Relationship")
        }
        for sh in sheets_container.findall(f"{{{MAIN_NS}}}sheet"):
            rid = sh.attrib.get(f"{{{REL_NS}}}id") or sh.attrib.get("r:id") or ""
            tgt = rel_targets.get(rid, "")
            if tgt:
                norm_tgt = tgt.lstrip("/")
                if not norm_tgt.startswith("xl/"):
                    norm_tgt = posixpath.normpath(posixpath.join(wb_dir, norm_tgt)) if wb_dir else norm_tgt
                sheet_names_by_path[norm_tgt] = sh.attrib.get("name", "")

    parsed_sheets = {}
    placeholder_sheets = []
    placeholder_has_item_row = {}
    for ws_path in sheet_paths:
        ws_root = parse_xml_strict(entries, ws_path)
        for f_el in ws_root.findall(f".//{{{MAIN_NS}}}f"):
            ftxt = (f_el.text or "").strip()
            if ftxt and DANGEROUS_TEMPLATE_FORMULA_RE.search(ftxt):
                fail("SECURITY_ERROR", "所选模板包含外部链接、网络请求或 DDE 风险公式，出于安全策略已拒绝处理。")
        parsed_sheets[ws_path] = ws_root
        has_trigger = False
        has_item = False
        for c in ws_root.findall(f".//{{{MAIN_NS}}}c"):
            txt = get_cell_text(c, shared_strings)
            if txt:
                if "{{item.name}}" in txt or "{{customer_name}}" in txt:
                    has_trigger = True
                if "{{item." in txt:
                    has_item = True
        if has_trigger:
            placeholder_sheets.append(ws_path)
            placeholder_has_item_row[ws_path] = has_item

    def can_safely_shift_in_place():
        items_len = len(payload.get("items") or [])
        needs_row_shift = any(placeholder_has_item_row.get(p, False) for p in placeholder_sheets) and items_len != 1
        placeholder_names = {
            sheet_names_by_path.get(p, "").lower()
            for p in placeholder_sheets
            if sheet_names_by_path.get(p)
        }
        for ws_path in placeholder_sheets:
            ws_root = parsed_sheets[ws_path]
            for f_el in ws_root.findall(f".//{{{MAIN_NS}}}f"):
                ftype = (f_el.attrib.get("t") or "").strip().lower()
                if ftype and ftype != "normal":
                    return False
        if not needs_row_shift:
            return True
        if wb_root.find(f"{{{MAIN_NS}}}definedNames") is not None:
            return False
        safe_ws_children = {
            "sheetPr",
            "dimension",
            "sheetViews",
            "sheetFormatPr",
            "cols",
            "sheetData",
            "mergeCells",
            "pageMargins",
            "pageSetup",
            "headerFooter",
            "printOptions",
            "phoneticPr",
        }
        unsafe_shift_formula_re = re.compile(
            r"(?:^|[^A-Za-z0-9_])(?:\$?[A-Z]{1,3}:\$?[A-Z]{1,3}|\$?\d+:\$?\d+)(?:[^A-Za-z0-9_]|$)|[^!]+:[^!]+!|\[[^\]]+\]"
        )
        for ws_path in placeholder_sheets:
            ws_root = parsed_sheets[ws_path]
            for child in list(ws_root):
                local_tag = child.tag.rsplit("}", 1)[-1] if "}" in child.tag else child.tag
                if local_tag not in safe_ws_children:
                    return False
                if local_tag == "sheetViews":
                    if child.find(f".//{{{MAIN_NS}}}pane") is not None:
                        return False
            for f_el in ws_root.findall(f".//{{{MAIN_NS}}}f"):
                ftxt = (f_el.text or "").strip()
                if ftxt and unsafe_shift_formula_re.search(ftxt):
                    return False
        # Check ALL sheets (including self-sheet qualified refs like `='报价'!E20`, INDIRECT, and cross-sheet refs)
        for _any_path, any_root in parsed_sheets.items():
            for f_el in any_root.findall(f".//{{{MAIN_NS}}}f"):
                ftxt = (f_el.text or "").lower()
                if "indirect(" in ftxt:
                    return False
                for pname in placeholder_names:
                    pname_esc = pname.replace("'", "''")
                    if f"{pname}!" in ftxt or f"'{pname_esc}'!" in ftxt:
                        return False
        return True

    original_sheet_count = len(sheet_paths)
    if placeholder_sheets and can_safely_shift_in_place():
        mode = "template_placeholder_fill"
        any_item_row = False
        total_formulas = 0
        for ws_path in placeholder_sheets:
            ws_ns = extract_ns_map(entries[ws_path])
            ws_root = parsed_sheets[ws_path]
            had_items, f_cnt = fill_placeholder_worksheet(ws_root, shared_strings, payload)
            any_item_row = any_item_row or had_items
            total_formulas += f_cnt
            entries[ws_path] = serialize_xml(ws_root, MAIN_NS, ws_ns)
        preserved_sheets = original_sheet_count
        if not any_item_row:
            _appended_name, appended_f = append_new_worksheet(
                entries, entry_order, wb_root, wb_dir, wb_rels_root, ct_root, payload
            )
            total_formulas += appended_f
            preserved_sheets += 1
    else:
        mode = "template_sheet_append"
        appended_name, total_formulas = append_new_worksheet(
            entries, entry_order, wb_root, wb_dir, wb_rels_root, ct_root, payload
        )
        if placeholder_sheets:
            for ws_path in placeholder_sheets:
                ws_ns = extract_ns_map(entries[ws_path])
                ws_root = parsed_sheets[ws_path]
                fill_scalar_only_mode2_fallback(ws_root, shared_strings, payload, appended_name)
                entries[ws_path] = serialize_xml(ws_root, MAIN_NS, ws_ns)
        preserved_sheets = original_sheet_count + 1

    entries[wb_path] = serialize_xml(wb_root, MAIN_NS, wb_ns)
    entries[wb_rels_path] = serialize_xml(wb_rels_root, PKG_REL_NS, wb_rels_ns)
    entries["[Content_Types].xml"] = serialize_xml(ct_root, CT_NS, ct_ns)

    with zipfile.ZipFile(dst_xlsx, "w", compression=zipfile.ZIP_DEFLATED) as out_zf:
        for name in entry_order:
            if name in entries:
                out_zf.writestr(name, entries[name])

    print(
        json.dumps(
            {
                "mode": mode,
                "preserved_sheets": preserved_sheets,
                "formula_count": total_formulas,
            },
            ensure_ascii=False,
        )
    )


if __name__ == "__main__":
    main()
"##;

#[derive(Debug, Clone, Deserialize)]
pub struct WatermarkDeliverableRequest {
    pub source_path: String,
    pub recipient_label: String,
    #[serde(default)]
    pub watermark_text: Option<String>,
    #[serde(default)]
    pub opacity: Option<f64>,
    #[serde(default)]
    pub angle: Option<f64>,
    #[serde(default)]
    pub output_filename: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatermarkDeliverableReceipt {
    pub ok: bool,
    pub source_path: String,
    pub output_path: String,
    pub export_dir: String,
    pub format: String,
    pub watermark_text: String,
    pub source_sha256_before: String,
    pub source_sha256_after: String,
    pub original_untouched: bool,
    pub source_unchanged: bool,
    pub output_sha256: String,
    pub output_bytes: u64,
    pub backend: String,
    pub pages: Option<usize>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct QuoteLineItemInput {
    pub name: String,
    pub qty: f64,
    pub unit_price: f64,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FormulaQuoteExportRequest {
    pub customer_name: String,
    #[serde(default)]
    pub quote_title: Option<String>,
    #[serde(default)]
    pub currency: Option<String>,
    #[serde(default)]
    pub usd_cny_rate: Option<f64>,
    #[serde(default)]
    pub tax_rate_percent: Option<f64>,
    pub items: Vec<QuoteLineItemInput>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub output_filename: Option<String>,
    #[serde(default)]
    pub template_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FormulaQuoteExportReceipt {
    pub ok: bool,
    pub output_path: String,
    pub export_dir: String,
    pub customer_name: String,
    pub currency: String,
    pub usd_cny_rate: Option<f64>,
    pub item_count: usize,
    pub subtotal: f64,
    pub tax_amount: f64,
    pub grand_total: f64,
    pub converted_currency: Option<String>,
    pub converted_total: Option<f64>,
    pub formula_count: usize,
    pub template_used: Option<String>,
    pub template_untouched: bool,
    #[serde(default)]
    pub template_mode: String,
    #[serde(default)]
    pub preserved_sheet_count: usize,
    pub output_bytes: u64,
}

/// 从已打开的文件描述符逐块计算 SHA-256（十六进制小写），避免二次按路径打开带来的 TOCTOU。
fn sha256_reader_hex(reader: &mut dyn Read) -> Result<String> {
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| WeSlackError::StorageIo(format!("读取文件数据失败：{e}")))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    Ok(out)
}

/// 从已通过 `O_NOFOLLOW` 校验打开的源文件句柄单次流式读取：同步计算 SHA-256 并写入隔离临时副本（上限 `max_bytes`），
/// 彻底消除校验 → 哈希 → 拷贝之间的符号链接替换 TOCTOU 窗口。
fn hash_and_copy_from_pinned_fd(
    src_file: &mut fs::File,
    dst_path: &Path,
    max_bytes: u64,
) -> Result<String> {
    let meta = src_file
        .metadata()
        .map_err(|e| WeSlackError::StorageIo(format!("读取原件大小失败：{e}")))?;
    if meta.len() > max_bytes {
        return Err(WeSlackError::InvalidInput(format!(
            "原件体积超过 {} MB 上限，请先精简后再重试。",
            max_bytes / (1024 * 1024)
        )));
    }
    let mut dst_file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dst_path)
        .map_err(|e| WeSlackError::StorageIo(format!("创建原件只读临时副本失败：{e}")))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    let mut total: u64 = 0;
    loop {
        let n = src_file
            .read(&mut buf)
            .map_err(|e| WeSlackError::StorageIo(format!("读取原件数据失败：{e}")))?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n as u64);
        if total > max_bytes {
            let _ = fs::remove_file(dst_path);
            return Err(WeSlackError::InvalidInput(format!(
                "原件体积超过 {} MB 上限，已中止处理。",
                max_bytes / (1024 * 1024)
            )));
        }
        hasher.update(&buf[..n]);
        dst_file
            .write_all(&buf[..n])
            .map_err(|e| WeSlackError::StorageIo(format!("写入原件只读临时副本失败：{e}")))?;
    }
    dst_file
        .flush()
        .map_err(|e| WeSlackError::StorageIo(format!("刷新原件临时副本失败：{e}")))?;
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    Ok(out)
}

/// 逐块计算文件 SHA-256（十六进制小写），用于原件只读逐字节无损证明。
pub fn sha256_file_hex(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path)
        .map_err(|e| WeSlackError::StorageIo(format!("读取文件失败（{}）：{e}", path.display())))?;
    sha256_reader_hex(&mut file)
}

fn expand_tilde_lexical(raw: &Path) -> PathBuf {
    let raw_str = raw.to_string_lossy();
    if raw_str == "~" {
        if let Ok(home) = std::env::var("HOME") {
            if !home.trim().is_empty() {
                return PathBuf::from(home);
            }
        }
    } else if let Some(rest) = raw_str.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            if !home.trim().is_empty() {
                return PathBuf::from(home).join(rest);
            }
        }
    }
    raw.to_path_buf()
}

fn lexical_normalize_no_parent(path: &Path) -> Result<PathBuf> {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Prefix(p) => out.push(p.as_os_str()),
            Component::RootDir => out.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                return Err(WeSlackError::InvalidInput(
                    "目标路径不允许包含上级目录穿越符号（..），已拒绝访问。".to_string(),
                ));
            }
            Component::Normal(seg) => out.push(seg),
        }
    }
    Ok(out)
}

fn is_bidi_control_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{061C}'
    )
}

fn load_export_policy(
    store: &HybridStore,
) -> Result<(Vec<PathBuf>, PathBuf, Option<PathBuf>, Option<f64>)> {
    let settings = store.load_settings()?;
    let fallback_base = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let mut readonly_dirs = Vec::new();
    if !settings.product_catalog_dir.trim().is_empty() {
        readonly_dirs.push(resolve_canonical_safe_path(
            Path::new(settings.product_catalog_dir.trim()),
            &fallback_base,
        ));
    }
    let template_dir = if !settings.quote_template_dir.trim().is_empty() {
        let resolved = resolve_canonical_safe_path(
            Path::new(settings.quote_template_dir.trim()),
            &fallback_base,
        );
        readonly_dirs.push(resolved.clone());
        Some(resolved)
    } else {
        None
    };

    let raw_export = settings.export_output_dir.trim();
    if raw_export.is_empty() {
        return Err(WeSlackError::InvalidInput(
            "尚未配置独立导出文件夹，请先在「设置 → 价格表、报价模板与每日用量守护」中选择导出文件夹。"
                .to_string(),
        ));
    }
    let raw_export_expanded = expand_tilde_lexical(Path::new(raw_export));
    if let Ok(lmeta) = fs::symlink_metadata(&raw_export_expanded) {
        if lmeta.file_type().is_symlink() {
            return Err(WeSlackError::InvalidInput(
                "出于安全保护，导出文件夹不能是符号链接，请重新选择真实的本地文件夹。".to_string(),
            ));
        }
    }
    let export_dir = resolve_canonical_safe_path(Path::new(raw_export), &fallback_base);
    if is_sensitive_open_path(&raw_export_expanded) || is_sensitive_open_path(&export_dir) {
        return Err(WeSlackError::InvalidInput(
            "出于安全保护，不能将密钥、凭据、配置或数据库目录设为导出文件夹，请重新选择独立导出文件夹。"
                .to_string(),
        ));
    }
    if has_forbidden_bundle_or_exec_component(&raw_export_expanded)
        || has_forbidden_bundle_or_exec_component(&export_dir)
    {
        return Err(WeSlackError::InvalidInput(
            "出于安全保护，不能将应用程序包、工作流包或脚本目录设为导出文件夹，请重新选择普通文件夹。"
                .to_string(),
        ));
    }
    Ok((readonly_dirs, export_dir, template_dir, settings.usd_cny_rate))
}

fn sanitize_filename_segment(raw: &str, max_chars: usize, fallback: &str) -> String {
    let mut out = String::new();
    let mut prev_sep = false;
    for ch in raw.trim().chars() {
        if out.chars().count() >= max_chars {
            break;
        }
        let code = ch as u32;
        let is_unicode_nonchar = (0xFDD0..=0xFDEF).contains(&code) || (code & 0xFFFE) == 0xFFFE;
        if !is_valid_xml_1_0_char(ch) || is_unicode_nonchar || is_bidi_control_char(ch) {
            continue;
        }
        let forbidden = ch.is_control()
            || matches!(
                ch,
                '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0' | '\''
            );
        if forbidden || ch.is_whitespace() {
            if !prev_sep && !out.is_empty() {
                out.push('_');
                prev_sep = true;
            }
        } else {
            out.push(ch);
            prev_sep = false;
        }
    }
    let trimmed = out
        .trim_matches(|c| matches!(c, '_' | '.' | '-' | '=' | '+' | '@'))
        .to_string();
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed
    }
}

fn validate_single_filename(raw: &str, required_ext: &str) -> Result<String> {
    if raw
        .chars()
        .any(|c| c.is_control() || is_bidi_control_char(c))
    {
        return Err(WeSlackError::InvalidInput(
            "输出文件名不能包含控制字符、换行符或隐藏方向控制符，请更换普通文件名。".to_string(),
        ));
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(WeSlackError::InvalidInput("输出文件名不能为空".to_string()));
    }
    if trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.contains('\0')
        || trimmed.starts_with('.')
        || trimmed.ends_with('.')
    {
        return Err(WeSlackError::InvalidInput(
            "输出文件名不允许包含路径分隔符或上级目录穿越符号（..），所有生成文件仅保存在导出文件夹内。"
                .to_string(),
        ));
    }
    let req_ext = required_ext.trim_start_matches('.').to_ascii_lowercase();
    let expected_suffix = format!(".{req_ext}");
    if let Some(given_ext) = Path::new(trimmed).extension().and_then(|e| e.to_str()) {
        if !given_ext.eq_ignore_ascii_case(&req_ext) {
            return Err(WeSlackError::InvalidInput(format!(
                "输出文件后缀（.{given_ext}）与原件格式（.{req_ext}）不一致，请去掉后缀或改用 .{req_ext} 后缀。"
            )));
        }
        let stem_len = trimmed.len().saturating_sub(given_ext.len() + 1);
        let stem = &trimmed[..stem_len];
        if stem.trim().is_empty() || stem.ends_with('.') {
            return Err(WeSlackError::InvalidInput(
                "输出文件名主体不能为空，请重新填写文件名。".to_string(),
            ));
        }
        Ok(format!("{stem}{expected_suffix}"))
    } else {
        Ok(format!("{trimmed}{expected_suffix}"))
    }
}

struct StagedFileGuard(PathBuf);

impl Drop for StagedFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn is_cross_device_or_hardlink_unsupported(err: &io::Error) -> bool {
    #[cfg(unix)]
    {
        if matches!(err.raw_os_error(), Some(18) | Some(45) | Some(95) | Some(1)) {
            return true;
        }
    }
    matches!(
        err.kind(),
        ErrorKind::Unsupported | ErrorKind::PermissionDenied
    )
}

/// 原子无覆写落盘：优先使用 `fs::hard_link` 在导出目录内原子占位（遇 `AlreadyExists` 自动追加 `_2`/`_3`…），
/// 跨卷（`EXDEV`）或不支持硬链的文件系统回退为 `OpenOptions::create_new(true)` + `io::copy`，彻底杜绝 check-then-act 覆写竞态。
fn place_staged_file_atomically_no_clobber(
    staged_path: &Path,
    export_dir: &Path,
    filename: &str,
    readonly_dirs: &[PathBuf],
) -> Result<PathBuf> {
    let stem = Path::new(filename)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("deliverable");
    let ext = Path::new(filename)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("bin");

    for attempt in 0..100u32 {
        let name = if attempt == 0 {
            filename.to_string()
        } else {
            format!("{stem}_{}.{ext}", attempt + 1)
        };
        let candidate = export_dir.join(&name);
        let validated = validate_workspace_write_path(&candidate, readonly_dirs, export_dir)
            .map_err(WeSlackError::InvalidInput)?;

        match fs::hard_link(staged_path, &validated) {
            Ok(()) => {
                let _ = fs::remove_file(staged_path);
                return Ok(validated);
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) if is_cross_device_or_hardlink_unsupported(&e) => {
                match fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&validated)
                {
                    Ok(mut dst_file) => {
                        let copy_res = (|| -> io::Result<()> {
                            let mut src_file = fs::File::open(staged_path)?;
                            io::copy(&mut src_file, &mut dst_file)?;
                            dst_file.sync_all()?;
                            Ok(())
                        })();
                        if let Err(ce) = copy_res {
                            drop(dst_file);
                            let _ = fs::remove_file(&validated);
                            return Err(WeSlackError::StorageIo(format!(
                                "跨卷保存交付文件失败：{ce}"
                            )));
                        }
                        let _ = fs::remove_file(staged_path);
                        return Ok(validated);
                    }
                    Err(oe) if oe.kind() == ErrorKind::AlreadyExists => continue,
                    Err(oe) => {
                        return Err(WeSlackError::StorageIo(format!(
                            "创建目标交付文件失败：{oe}"
                        )));
                    }
                }
            }
            Err(e) => {
                return Err(WeSlackError::StorageIo(format!(
                    "原子保存交付文件失败：{e}"
                )));
            }
        }
    }
    Err(WeSlackError::StorageIo(
        "导出文件夹内同名文件过多，请更换文件名后重试。".to_string(),
    ))
}

/// 仅接受绝对路径中的可执行文件（跳过 `PATH` 中的相对路径项如 `.`，防止当前目录劫持）。
fn find_executable(name: &str) -> Option<PathBuf> {
    let extra_dirs = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"];
    if let Ok(path_env) = std::env::var("PATH") {
        for dir in path_env.split(':') {
            let dir_path = Path::new(dir);
            if dir.is_empty() || !dir_path.is_absolute() {
                continue;
            }
            let cand = dir_path.join(name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    for dir in extra_dirs {
        let cand = Path::new(dir).join(name);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

fn find_system_font() -> Result<PathBuf> {
    for cand in FONT_CANDIDATES {
        let p = Path::new(cand);
        if p.is_file() {
            return Ok(p.to_path_buf());
        }
    }
    Err(WeSlackError::StorageIo(
        "未在系统中找到可用的中文字体，暂时无法绘制水印。".to_string(),
    ))
}

/// 校验并规整水印文本：拒绝控制字符、双向文字控制符（Bidi override）与换行符，限制总长度 <= 120 字符。
fn validate_watermark_text_input(raw: &str, field_name: &str) -> Result<String> {
    if raw
        .chars()
        .any(|ch| ch.is_control() || is_bidi_control_char(ch))
    {
        return Err(WeSlackError::InvalidInput(format!(
            "{field_name}不能包含换行符、双向排版控制符或不可见控制字符，请改为普通单行文字后重试。"
        )));
    }
    let clean = raw.trim().to_string();
    if clean.is_empty() {
        return Err(WeSlackError::InvalidInput(format!("{field_name}不能为空。")));
    }
    if clean.chars().count() > MAX_WATERMARK_TEXT_CHARS {
        return Err(WeSlackError::InvalidInput(format!(
            "{field_name}不能超过 {MAX_WATERMARK_TEXT_CHARS} 个字符，请精简后重试。"
        )));
    }
    Ok(clean)
}

/// 防御 ImageMagick `-annotate` 的 `@file` 读取与 `%` 属性/反斜杠转义注入：
/// - `\` → `\\`（阻止 `\n` 等序列及双重反转义）
/// - `%` → `%%`（阻止 `%f` / `%[...]` 等属性展开）
/// - 首字符 `@` → `\@`（ImageMagick 实证验证：阻止 `@/etc/hosts` 读文件并按字面绘制 `@`）
pub fn escape_magick_annotate_text(text: &str) -> String {
    let escaped = text.trim().replace('\\', "\\\\").replace('%', "%%");
    if escaped.starts_with('@') {
        format!("\\{escaped}")
    } else {
        escaped
    }
}

fn compute_hero_font_size(width: u32, height: u32, text: &str) -> u32 {
    let visual_units: f64 = text
        .chars()
        .map(|ch| if (ch as u32) > 127 { 1.05 } else { 0.62 })
        .sum::<f64>()
        .max(3.0);
    let by_width = ((width as f64 * 0.44) / visual_units) as u32;
    let by_height = ((width.min(height) as f64) * 0.095) as u32;
    by_width.min(by_height).clamp(14, 140)
}

fn arg_for_work_dir(path: &Path, work_dir: &Path) -> String {
    if path.parent() == Some(work_dir) {
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            return name.to_string();
        }
    }
    path.to_string_lossy().to_string()
}

fn magick_identify_size(
    magick_bin: &Path,
    image_path: &Path,
    work_dir: &Path,
) -> Result<(u32, u32)> {
    let safe_path = arg_for_work_dir(image_path, work_dir);
    let first_frame = format!("{safe_path}[0]");
    let output = Command::new(magick_bin)
        .current_dir(work_dir)
        .args(["identify", "-format", "%w %h", &first_frame])
        .output()
        .map_err(|e| WeSlackError::StorageIo(format!("读取图片尺寸失败：{e}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(WeSlackError::StorageIo(format!(
            "无法识别该图片格式，请确认原件未损坏：{}",
            stderr.trim()
        )));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut parts = stdout.split_whitespace();
    let w = parts
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        .ok_or_else(|| WeSlackError::StorageIo("无法解析图片宽度".to_string()))?;
    let h = parts
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        .ok_or_else(|| WeSlackError::StorageIo("无法解析图片高度".to_string()))?;
    Ok((w.max(1), h.max(1)))
}

fn watermark_image_with_magick(
    magick_bin: &Path,
    src: &Path,
    tmp_out: &Path,
    text: &str,
    opacity: f64,
    angle: f64,
    font_path: &Path,
    work_dir: &Path,
) -> Result<String> {
    let (w, h) = magick_identify_size(magick_bin, src, work_dir)?;
    let safe_text = escape_magick_annotate_text(text);
    let hero_pt = compute_hero_font_size(w, h, text);
    let flank_pt = ((hero_pt as f64) * 0.58).round().max(12.0) as u32;
    let halo_alpha = (opacity * 0.45).min(1.0);
    let flank_alpha = opacity * 0.55;
    // In ImageMagick `-annotate tx x ty`, equal tx == ty rotates cleanly without shearing.
    let ang = format!("{angle:.2}x{angle:.2}");
    let dy = ((h as f64 * 0.17) as u32).max(hero_pt + 12);
    let dx = (w as f64 * 0.06) as u32;

    let size_arg = format!("{w}x{h}");
    let font_arg = font_path.to_string_lossy().to_string();
    let src_arg = arg_for_work_dir(src, work_dir);
    let out_arg = arg_for_work_dir(tmp_out, work_dir);
    let hero_pt_s = hero_pt.to_string();
    let flank_pt_s = flank_pt.to_string();
    let halo_fill = format!("rgba(255,255,255,{halo_alpha:.3})");
    let ink_fill = format!("rgba(110,110,110,{opacity:.3})");
    let flank_fill = format!("rgba(110,110,110,{flank_alpha:.3})");
    let halo_ann = format!("{ang}+1+1");
    let hero_ann = format!("{ang}+0+0");
    let flank_top_ann = format!("{ang}-{dx}-{dy}");
    let flank_bot_ann = format!("{ang}+{dx}+{dy}");

    let output = Command::new(magick_bin)
        .current_dir(work_dir)
        .args([
            &src_arg,
            "(",
            "-size",
            &size_arg,
            "xc:none",
            "-font",
            &font_arg,
            "-gravity",
            "center",
            "-pointsize",
            &hero_pt_s,
            "-fill",
            &halo_fill,
            "-annotate",
            &halo_ann,
            &safe_text,
            "-fill",
            &ink_fill,
            "-annotate",
            &hero_ann,
            &safe_text,
            "-pointsize",
            &flank_pt_s,
            "-fill",
            &flank_fill,
            "-annotate",
            &flank_top_ann,
            &safe_text,
            "-annotate",
            &flank_bot_ann,
            &safe_text,
            ")",
            "-composite",
            &out_arg,
        ])
        .output()
        .map_err(|e| WeSlackError::StorageIo(format!("执行图片加水印失败：{e}")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(WeSlackError::StorageIo(format!(
            "图片加水印未完成，请确认原图可正常打开：{}",
            stderr.trim()
        )));
    }
    Ok("magick".to_string())
}

fn python_has_module(python_bin: &Path, module: &str) -> bool {
    Command::new(python_bin)
        .current_dir(std::env::temp_dir())
        .args([
            "-I",
            "-c",
            "import importlib.util, sys; sys.exit(0 if importlib.util.find_spec(sys.argv[1]) else 1)",
            module,
        ])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn watermark_image_with_pil(
    python_bin: &Path,
    src: &Path,
    tmp_out: &Path,
    text: &str,
    opacity: f64,
    angle: f64,
    font_path: &Path,
    work_dir: &Path,
) -> Result<String> {
    let output = Command::new(python_bin)
        .current_dir(work_dir)
        .args([
            "-I",
            "-c",
            INLINE_PIL_IMAGE_SCRIPT,
            &src.to_string_lossy(),
            &tmp_out.to_string_lossy(),
            text,
            &format!("{opacity:.4}"),
            &format!("{angle:.2}"),
            &font_path.to_string_lossy(),
        ])
        .output()
        .map_err(|e| WeSlackError::StorageIo(format!("调用本地图片引擎失败：{e}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(WeSlackError::StorageIo(format!(
            "本地图片加水印失败：{}",
            stderr.trim()
        )));
    }
    Ok("pil".to_string())
}

fn parse_pdftoppm_page_index(path: &Path) -> (u32, String) {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let idx = stem
        .rsplit('-')
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    (idx, name)
}

struct TempWorkDir(PathBuf);

impl TempWorkDir {
    /// 以独占 `create_dir` + Unix `0o700` 权限创建临时目录（不使用 `create_dir_all`，冲突时自动递增重试）。
    fn create(prefix: &str) -> Result<Self> {
        let base = std::env::temp_dir();
        for attempt in 0..32u32 {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let seq = TEMP_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = base.join(format!(
                "weslack-{prefix}-{}-{nanos}-{seq}-{attempt}",
                std::process::id()
            ));
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(&dir) {
                Ok(()) => return Ok(Self(dir)),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                Err(e) => {
                    return Err(WeSlackError::StorageIo(format!(
                        "创建隔离临时工作目录失败：{e}"
                    )));
                }
            }
        }
        Err(WeSlackError::StorageIo(
            "临时目录创建发生多次命名冲突，请稍后重试。".to_string(),
        ))
    }
}

impl Drop for TempWorkDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn watermark_pdf_deliverable(
    src: &Path,
    tmp_out: &Path,
    text: &str,
    opacity: f64,
    angle: f64,
    font_path: &Path,
    work_dir: &Path,
) -> Result<(String, usize)> {
    if let (Some(pdftoppm_bin), Some(magick_bin)) =
        (find_executable("pdftoppm"), find_executable("magick"))
    {
        let src_arg = arg_for_work_dir(src, work_dir);
        let max_probe_page = (MAX_PDF_WATERMARK_PAGES + 1).to_string();
        let render = Command::new(&pdftoppm_bin)
            .current_dir(work_dir)
            .args([
                "-png",
                "-r",
                "150",
                "-f",
                "1",
                "-l",
                &max_probe_page,
                &src_arg,
                "pdf-page",
            ])
            .output()
            .map_err(|e| WeSlackError::StorageIo(format!("读取 PDF 页面失败：{e}")))?;
        if !render.status.success() {
            let stderr = String::from_utf8_lossy(&render.stderr);
            return Err(WeSlackError::StorageIo(format!(
                "无法解析该 PDF 文件，请确认未加密或损坏：{}",
                stderr.trim()
            )));
        }

        let mut pages: Vec<PathBuf> = fs::read_dir(work_dir)
            .map_err(|e| WeSlackError::StorageIo(format!("扫描渲染页失败：{e}")))?
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                p.is_file()
                    && name.starts_with("pdf-page-")
                    && p.extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.eq_ignore_ascii_case("png"))
                        .unwrap_or(false)
            })
            .collect();
        pages.sort_by_key(|p| parse_pdftoppm_page_index(p));
        if pages.is_empty() {
            return Err(WeSlackError::InvalidInput(
                "该 PDF 不包含可加水印的页面。".to_string(),
            ));
        }
        if pages.len() > MAX_PDF_WATERMARK_PAGES {
            return Err(WeSlackError::InvalidInput(format!(
                "该 PDF 超过 {MAX_PDF_WATERMARK_PAGES} 页上限，请拆分后再加水印。"
            )));
        }

        let mut wm_pages: Vec<PathBuf> = Vec::with_capacity(pages.len());
        for (i, page_png) in pages.iter().enumerate() {
            let wm_png = work_dir.join(format!("wm-{:04}.png", i + 1));
            watermark_image_with_magick(
                &magick_bin,
                page_png,
                &wm_png,
                text,
                opacity,
                angle,
                font_path,
                work_dir,
            )?;
            wm_pages.push(wm_png);
        }

        let mut combine_args: Vec<String> = wm_pages
            .iter()
            .map(|p| arg_for_work_dir(p, work_dir))
            .collect();
        combine_args.push(arg_for_work_dir(tmp_out, work_dir));
        let combine = Command::new(&magick_bin)
            .current_dir(work_dir)
            .args(&combine_args)
            .output()
            .map_err(|e| WeSlackError::StorageIo(format!("合并 PDF 页面失败：{e}")))?;
        if !combine.status.success() {
            let stderr = String::from_utf8_lossy(&combine.stderr);
            return Err(WeSlackError::StorageIo(format!(
                "输出带水印 PDF 失败：{}",
                stderr.trim()
            )));
        }
        return Ok(("pdftoppm+magick".to_string(), wm_pages.len()));
    }

    if let Some(python_bin) = find_executable("python3") {
        if python_has_module(&python_bin, "fitz") {
            let output = Command::new(&python_bin)
                .current_dir(work_dir)
                .args([
                    "-I",
                    "-c",
                    INLINE_FITZ_PDF_SCRIPT,
                    &src.to_string_lossy(),
                    &tmp_out.to_string_lossy(),
                    text,
                    &format!("{opacity:.4}"),
                    &format!("{angle:.2}"),
                    &font_path.to_string_lossy(),
                ])
                .output()
                .map_err(|e| WeSlackError::StorageIo(format!("PDF 加水印失败：{e}")))?;
            if output.status.success() {
                let pages = String::from_utf8_lossy(&output.stdout)
                    .trim()
                    .parse::<usize>()
                    .unwrap_or(1);
                return Ok(("fitz".to_string(), pages));
            }
        }
    }

    Err(WeSlackError::StorageIo(
        "当前电脑缺少 PDF 水印绘图组件，请先选择 PNG/JPG 图片或联系管理员补齐本地 PDF 渲染组件。"
            .to_string(),
    ))
}

/// 原件只读加水印（PNG / JPG / JPEG / WebP / PDF）：
/// - 严格校验源文件路径与导出目录非敏感、非 macOS bundle，且绝不触碰原件或只读目录；
/// - 将原件先拷贝到独立 `0o700` 临时工作区安全纯 ASCII 文件名后再传给绘图工具，既阻断 ImageMagick 文件名语法注入又保证工具物理隔离原件；
/// - 原子硬链/防覆写落盘至独立导出目录，强制校验原件 SHA-256 前后逐字节完全一致（失败立即清理落盘副本）。
pub fn export_watermarked_deliverable(
    store: &HybridStore,
    req: WatermarkDeliverableRequest,
) -> Result<WatermarkDeliverableReceipt> {
    let raw_src = req.source_path.trim();
    if raw_src.is_empty() || raw_src.contains('\0') {
        return Err(WeSlackError::InvalidInput(
            "请先选择一张需要加水印的图片或 PDF 文件。".to_string(),
        ));
    }

    let recipient = validate_watermark_text_input(&req.recipient_label, "客户名称/手机号")?;
    let watermark_text = match req.watermark_text.as_deref() {
        Some(custom) if !custom.trim().is_empty() => {
            validate_watermark_text_input(custom, "水印文字")?
        }
        _ => {
            let candidate = format!("仅供 {recipient} 查阅 · 严禁外传");
            if candidate.chars().count() > MAX_WATERMARK_TEXT_CHARS {
                recipient.clone()
            } else {
                candidate
            }
        }
    };

    let opacity = req.opacity.unwrap_or(0.28);
    if !opacity.is_finite() || opacity <= 0.05 || opacity > 0.85 {
        return Err(WeSlackError::InvalidInput(
            "水印透明度需在 0.06 到 0.85 之间。".to_string(),
        ));
    }
    let angle = req.angle.unwrap_or(-30.0);
    if !angle.is_finite() || !(-85.0..=85.0).contains(&angle) {
        return Err(WeSlackError::InvalidInput(
            "水印倾角需在 -85° 到 85° 之间。".to_string(),
        ));
    }

    let fallback_base = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let expanded_src = expand_tilde_lexical(Path::new(raw_src));
    if let Ok(lmeta) = fs::symlink_metadata(&expanded_src) {
        if lmeta.file_type().is_symlink() {
            return Err(WeSlackError::InvalidInput(
                "出于安全保护，原件不能是符号链接，请选择真实的图片或 PDF 文件。".to_string(),
            ));
        }
    }
    let resolved_src = resolve_canonical_safe_path(Path::new(raw_src), &fallback_base);
    if !resolved_src.exists() || !resolved_src.is_file() {
        return Err(WeSlackError::InvalidInput(format!(
            "找不到指定的原件文件，请重新选择：{}",
            raw_src
        )));
    }
    let canon_src = fs::canonicalize(&resolved_src).map_err(|_| {
        WeSlackError::InvalidInput(format!("无法读取指定的原件文件，请重新选择：{raw_src}"))
    })?;
    if !canon_src.is_file() {
        return Err(WeSlackError::InvalidInput(
            "请选择普通图片或 PDF 文件作为加水印原件。".to_string(),
        ));
    }
    if is_sensitive_open_path(&expanded_src) || is_sensitive_open_path(&canon_src) {
        return Err(WeSlackError::InvalidInput(
            "出于安全保护，禁止读取密钥、凭据、配置或数据库目录中的文件。".to_string(),
        ));
    }
    if has_forbidden_bundle_or_exec_component(&expanded_src)
        || has_forbidden_bundle_or_exec_component(&canon_src)
    {
        return Err(WeSlackError::InvalidInput(
            "出于安全保护，禁止读取应用程序包、工作流包或脚本目录中的文件。".to_string(),
        ));
    }

    // 以 O_NOFOLLOW 打开原件并锁定 inode，后续哈希与临时副本拷贝均直接读取此单一句柄，杜绝校验→读取间符号链接替换 TOCTOU
    let mut pinned_src_file = open_nofollow_and_verify_identity(&canon_src, false)?;
    #[cfg(unix)]
    let pinned_src_dev_ino = {
        use std::os::unix::fs::MetadataExt;
        let m = pinned_src_file
            .metadata()
            .map_err(|e| WeSlackError::StorageIo(format!("读取原件描述符状态失败：{e}")))?;
        (m.dev(), m.ino())
    };

    let ext = canon_src
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if !SUPPORTED_WATERMARK_EXTS.contains(&ext.as_str()) {
        return Err(WeSlackError::InvalidInput(
            "目前支持 PNG、JPG、JPEG、WebP 图片和 PDF 文档加水印，请选择这几类文件。".to_string(),
        ));
    }

    let (readonly_dirs, export_dir, _template_dir, _fx) = load_export_policy(store)?;
    fs::create_dir_all(&export_dir).map_err(|e| {
        WeSlackError::StorageIo(format!(
            "无法创建导出文件夹（{}）：{e}",
            export_dir.display()
        ))
    })?;
    let canon_export_dir = fs::canonicalize(&export_dir).map_err(|e| {
        WeSlackError::StorageIo(format!(
            "无法解析导出文件夹（{}）：{e}",
            export_dir.display()
        ))
    })?;
    if is_sensitive_open_path(&canon_export_dir)
        || has_forbidden_bundle_or_exec_component(&canon_export_dir)
    {
        return Err(WeSlackError::InvalidInput(
            "出于安全保护，导出文件夹无效（禁止指向敏感目录或应用包），请重新选择。".to_string(),
        ));
    }

    let desired_name = if let Some(explicit) = req.output_filename.as_deref() {
        validate_single_filename(explicit, &ext)?
    } else {
        let stem = canon_src
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("file");
        let safe_stem = sanitize_filename_segment(stem, 40, "file");
        let safe_recipient = sanitize_filename_segment(&recipient, 24, "customer");
        let stamp = Local::now().format("%Y%m%d_%H%M%S");
        format!("{safe_stem}_水印_{safe_recipient}_{stamp}.{ext}")
    };

    let font_path = find_system_font()?;

    // 隔离 0o700 临时工作区：直接从 O_NOFOLLOW 锁定的原件句柄同步流式计算 SHA-256 并拷贝至纯 ASCII 临时副本
    let work = TempWorkDir::create("wm-run")?;
    let staged_src = work.0.join(format!("source_input.{ext}"));
    let staged_out = work.0.join(format!("rendered_output.{ext}"));
    let source_sha256_before =
        hash_and_copy_from_pinned_fd(&mut pinned_src_file, &staged_src, MAX_WATERMARK_SOURCE_BYTES)?;
    drop(pinned_src_file);

    let (backend, pages): (String, Option<usize>) = if SUPPORTED_IMAGE_EXTS.contains(&ext.as_str())
    {
        if let Some(magick_bin) = find_executable("magick") {
            watermark_image_with_magick(
                &magick_bin,
                &staged_src,
                &staged_out,
                &watermark_text,
                opacity,
                angle,
                &font_path,
                &work.0,
            )
            .map(|b| (b, None))?
        } else if let Some(py) = find_executable("python3").filter(|p| python_has_module(p, "PIL"))
        {
            watermark_image_with_pil(
                &py,
                &staged_src,
                &staged_out,
                &watermark_text,
                opacity,
                angle,
                &font_path,
                &work.0,
            )
            .map(|b| (b, None))?
        } else {
            return Err(WeSlackError::StorageIo(
                "当前电脑未安装本地图片水印组件，暂时无法生成带水印副本。".to_string(),
            ));
        }
    } else {
        watermark_pdf_deliverable(
            &staged_src,
            &staged_out,
            &watermark_text,
            opacity,
            angle,
            &font_path,
            &work.0,
        )
        .map(|(b, p)| (b, Some(p)))?
    };

    let out_len = fs::metadata(&staged_out).map(|m| m.len()).unwrap_or(0);
    if out_len == 0 {
        return Err(WeSlackError::StorageIo(
            "生成的水印副本为空文件，已自动中止并清理临时文件。".to_string(),
        ));
    }

    let dst_path = place_staged_file_atomically_no_clobber(
        &staged_out,
        &canon_export_dir,
        &desired_name,
        &readonly_dirs,
    )?;
    if dst_path == canon_src {
        let _ = fs::remove_file(&dst_path);
        return Err(WeSlackError::InvalidInput(
            "拒绝覆写原件文件：带水印副本必须另存为新文件。".to_string(),
        ));
    }

    let mut after_src_file = match open_nofollow_and_verify_identity(&canon_src, false) {
        Ok(f) => f,
        Err(e) => {
            let _ = fs::remove_file(&dst_path);
            return Err(e);
        }
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let after_meta = match after_src_file.metadata() {
            Ok(m) => m,
            Err(e) => {
                let _ = fs::remove_file(&dst_path);
                return Err(WeSlackError::StorageIo(format!("复核原件描述符状态失败：{e}")));
            }
        };
        if (after_meta.dev(), after_meta.ino()) != pinned_src_dev_ino {
            let _ = fs::remove_file(&dst_path);
            return Err(WeSlackError::StorageIo(
                "检测到原件在加水印期间被替换，已中止交付并清理导出副本，请立即核查原件。".to_string(),
            ));
        }
    }
    let source_sha256_after = match sha256_reader_hex(&mut after_src_file) {
        Ok(sha) => sha,
        Err(e) => {
            let _ = fs::remove_file(&dst_path);
            return Err(e);
        }
    };
    if source_sha256_after != source_sha256_before {
        let _ = fs::remove_file(&dst_path);
        return Err(WeSlackError::StorageIo(
            "检测到原件完整性校验不一致，已中止交付并清理导出副本，请立即核查原件。".to_string(),
        ));
    }

    let output_sha256 = match sha256_file_hex(&dst_path) {
        Ok(sha) => sha,
        Err(e) => {
            let _ = fs::remove_file(&dst_path);
            return Err(e);
        }
    };
    if output_sha256 == source_sha256_before {
        let _ = fs::remove_file(&dst_path);
        return Err(WeSlackError::StorageIo(
            "导出副本与原件完全相同，水印未生效，已自动中止。".to_string(),
        ));
    }

    let output_bytes = fs::metadata(&dst_path).map(|m| m.len()).unwrap_or(out_len);
    Ok(WatermarkDeliverableReceipt {
        ok: true,
        source_path: canon_src.to_string_lossy().to_string(),
        output_path: dst_path.to_string_lossy().to_string(),
        export_dir: canon_export_dir.to_string_lossy().to_string(),
        format: ext,
        watermark_text,
        source_sha256_before,
        source_sha256_after,
        original_untouched: true,
        source_unchanged: true,
        output_sha256,
        output_bytes,
        backend,
        pages,
    })
}

/// 标准 IEEE 802.3 CRC-32（零外部依赖，用于纯 Rust OOXML `.xlsx` ZIP 打包）。
fn crc32_ieee(bytes: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

/// 纯 Rust 标准 PKZIP 2.0（STORE 无压缩，UTF-8 文件名标志 `0x0800`）写入器。
fn build_zip_store_archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut buf: Vec<u8> = Vec::new();
    let mut central_dir: Vec<u8> = Vec::new();
    let dos_time: u16 = 0x0000;
    let dos_date: u16 = 0x5421; // 2022-01-01 valid MS-DOS date

    for &(name, data) in entries {
        let name_bytes = name.as_bytes();
        let crc = crc32_ieee(data);
        let size = data.len() as u32;
        let name_len = name_bytes.len() as u16;
        let local_offset = buf.len() as u32;

        // Local File Header
        buf.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        buf.extend_from_slice(&20u16.to_le_bytes());
        buf.extend_from_slice(&0x0800u16.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&dos_time.to_le_bytes());
        buf.extend_from_slice(&dos_date.to_le_bytes());
        buf.extend_from_slice(&crc.to_le_bytes());
        buf.extend_from_slice(&size.to_le_bytes());
        buf.extend_from_slice(&size.to_le_bytes());
        buf.extend_from_slice(&name_len.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(name_bytes);
        buf.extend_from_slice(data);

        // Central Directory File Header
        central_dir.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central_dir.extend_from_slice(&20u16.to_le_bytes());
        central_dir.extend_from_slice(&20u16.to_le_bytes());
        central_dir.extend_from_slice(&0x0800u16.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&dos_time.to_le_bytes());
        central_dir.extend_from_slice(&dos_date.to_le_bytes());
        central_dir.extend_from_slice(&crc.to_le_bytes());
        central_dir.extend_from_slice(&size.to_le_bytes());
        central_dir.extend_from_slice(&size.to_le_bytes());
        central_dir.extend_from_slice(&name_len.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes());
        central_dir.extend_from_slice(&0u32.to_le_bytes());
        central_dir.extend_from_slice(&local_offset.to_le_bytes());
        central_dir.extend_from_slice(name_bytes);
    }

    let cd_offset = buf.len() as u32;
    let cd_size = central_dir.len() as u32;
    let count = entries.len() as u16;
    buf.extend_from_slice(&central_dir);

    // End of Central Directory Record
    buf.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf.extend_from_slice(&count.to_le_bytes());
    buf.extend_from_slice(&count.to_le_bytes());
    buf.extend_from_slice(&cd_size.to_le_bytes());
    buf.extend_from_slice(&cd_offset.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf
}

/// W3C XML 1.0 §2.2 合法字符过滤：剔除控制字符（除 `\t`/`\n`/`\r`）及 `U+FFFE`/`U+FFFF`。
fn is_valid_xml_1_0_char(ch: char) -> bool {
    let code = ch as u32;
    matches!(
        code,
        0x09 | 0x0A | 0x0D | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10FFFF
    )
}

fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 8);
    for ch in input.chars() {
        if !is_valid_xml_1_0_char(ch) || is_bidi_control_char(ch) {
            continue;
        }
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

/// 防御 Excel / CSV 公式与 DDE 注入：凡原始或去前导空白后以 `=`/`+`/`-`/`@`/`\t`/`\r` 开头的用户文本，
/// 一律前置单引号 `'` 使 Excel 严格按字面文本显示，绝不触发公式或外部命令求值。
pub fn neutralize_excel_formula_injection(input: &str) -> String {
    let starts_dangerous = |s: &str| {
        s.starts_with(|c| matches!(c, '=' | '+' | '-' | '@' | '\t' | '\r'))
    };
    if starts_dangerous(input) || starts_dangerous(input.trim_start()) {
        format!("'{input}")
    } else {
        input.to_string()
    }
}

fn xml_inline_str_cell(cell_ref: &str, style_idx: u32, text: &str) -> String {
    let escaped = xml_escape(text);
    let preserve = if escaped.starts_with(' ') || escaped.ends_with(' ') || escaped.contains('\n') {
        r#" xml:space="preserve""#
    } else {
        ""
    };
    format!(
        r#"<c r="{cell_ref}" s="{style_idx}" t="inlineStr"><is><t{preserve}>{escaped}</t></is></c>"#
    )
}

fn xml_user_str_cell(cell_ref: &str, style_idx: u32, text: &str) -> String {
    let neutralized = neutralize_excel_formula_injection(text);
    xml_inline_str_cell(cell_ref, style_idx, &neutralized)
}

fn xml_number_cell(cell_ref: &str, style_idx: u32, val: f64) -> String {
    let clean = if val.is_finite() { val } else { 0.0 };
    format!(r#"<c r="{cell_ref}" s="{style_idx}"><v>{clean:.6}</v></c>"#)
}

fn xml_formula_cell(cell_ref: &str, style_idx: u32, formula: &str, cached_val: f64) -> String {
    let clean = if cached_val.is_finite() {
        cached_val
    } else {
        0.0
    };
    format!(
        r#"<c r="{cell_ref}" s="{style_idx}"><f>{}</f><v>{clean:.6}</v></c>"#,
        xml_escape(formula)
    )
}

fn check_finite_money(val: f64, label: &str) -> Result<f64> {
    if !val.is_finite() || !(val * 100.0).is_finite() {
        return Err(WeSlackError::InvalidInput(format!(
            "{label}超出有效数值范围，请核对数量与单价后重试。"
        )));
    }
    Ok(val)
}

fn find_readonly_xlsx_template(template_dir: &Path) -> Option<PathBuf> {
    if !template_dir.is_dir() {
        return None;
    }
    let mut candidates: Vec<PathBuf> = fs::read_dir(template_dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if name.starts_with('.') || name.starts_with("~$") {
                return false;
            }
            let is_xlsx = p
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("xlsx"))
                .unwrap_or(false);
            if !is_xlsx {
                return false;
            }
            match fs::symlink_metadata(p) {
                Ok(m) => m.file_type().is_file(),
                Err(_) => false,
            }
        })
        .collect();
    candidates.sort();
    candidates.into_iter().next()
}

struct PinnedXlsxTemplate {
    canon_path: PathBuf,
    stem: String,
    sha256_before: String,
    #[cfg(unix)]
    dev_ino: (u64, u64),
    staged_path: PathBuf,
    explicit: bool,
}

#[derive(Debug, Deserialize)]
struct CloneFillOutcome {
    mode: String,
    preserved_sheets: usize,
    formula_count: usize,
}

fn file_starts_with_zip_magic(path: &Path) -> bool {
    let mut f = match fs::File::open(path) {
        Ok(f) => f,
        Err(_) => return false,
    };
    let mut magic = [0u8; 4];
    f.read_exact(&mut magic).is_ok() && magic == *b"PK\x03\x04"
}

/// 严格校验 `.xlsx` 模板路径并以单一 `O_NOFOLLOW` 句柄同步哈希拷贝到隔离 `0o700` 临时工作区（上限 10 MB），
/// 彻底隔离外部子进程与原件，杜绝符号链接/敏感目录/应用包访问与 TOCTOU 替换。
fn stage_pinned_xlsx_template(
    raw_tpl: &str,
    explicit: bool,
    fallback_base: &Path,
) -> Result<(TempWorkDir, PinnedXlsxTemplate)> {
    let trimmed = raw_tpl.trim();
    if trimmed.is_empty()
        || trimmed.contains('\0')
        || trimmed
            .chars()
            .any(|c| c.is_control() || is_bidi_control_char(c))
    {
        return Err(WeSlackError::InvalidInput(
            "报价模板文件路径包含无效控制字符，请重新选择有效的 .xlsx 文件。".to_string(),
        ));
    }

    let expanded_tpl = expand_tilde_lexical(Path::new(trimmed));
    if expanded_tpl
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(WeSlackError::InvalidInput(
            "出于安全保护，报价模板路径不允许包含上级目录穿越符号（..），请重新选择。".to_string(),
        ));
    }
    if let Ok(lmeta) = fs::symlink_metadata(&expanded_tpl) {
        if lmeta.file_type().is_symlink() {
            return Err(WeSlackError::InvalidInput(
                "出于安全保护，报价模板不能是符号链接，请选择真实的本地 .xlsx 文件。".to_string(),
            ));
        }
    }
    if is_sensitive_open_path(&expanded_tpl) {
        return Err(WeSlackError::InvalidInput(
            "出于安全保护，禁止读取密钥、凭据、配置或数据库目录中的模板文件。".to_string(),
        ));
    }
    if has_forbidden_bundle_or_exec_component(&expanded_tpl) {
        return Err(WeSlackError::InvalidInput(
            "出于安全保护，禁止读取应用程序包、工作流包或脚本目录中的模板文件。".to_string(),
        ));
    }

    let resolved_tpl = resolve_canonical_safe_path(Path::new(trimmed), fallback_base);
    if !resolved_tpl.exists() || !resolved_tpl.is_file() {
        return Err(WeSlackError::InvalidInput(format!(
            "找不到指定的报价模板文件，请重新选择：{trimmed}"
        )));
    }
    let canon_tpl = fs::canonicalize(&resolved_tpl).map_err(|_| {
        WeSlackError::InvalidInput(format!("无法读取指定的报价模板文件，请重新选择：{trimmed}"))
    })?;
    if !canon_tpl.is_file() {
        return Err(WeSlackError::InvalidInput(
            "报价模板必须是普通 .xlsx 文件，请重新选择。".to_string(),
        ));
    }

    let ext_ok = |p: &Path| {
        p.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("xlsx"))
            .unwrap_or(false)
    };
    if !ext_ok(&expanded_tpl) || !ext_ok(&canon_tpl) {
        return Err(WeSlackError::InvalidInput(
            "报价模板仅支持 .xlsx 格式的 Excel 文件，请重新选择。".to_string(),
        ));
    }
    if is_sensitive_open_path(&canon_tpl) {
        return Err(WeSlackError::InvalidInput(
            "出于安全保护，禁止读取密钥、凭据、配置或数据库目录中的模板文件。".to_string(),
        ));
    }
    if has_forbidden_bundle_or_exec_component(&canon_tpl) {
        return Err(WeSlackError::InvalidInput(
            "出于安全保护，禁止读取应用程序包、工作流包或脚本目录中的模板文件。".to_string(),
        ));
    }

    let mut tpl_file = open_nofollow_and_verify_identity(&canon_tpl, false)?;
    #[cfg(unix)]
    let dev_ino = {
        use std::os::unix::fs::MetadataExt;
        let m = tpl_file
            .metadata()
            .map_err(|e| WeSlackError::StorageIo(format!("读取报价模板文件描述符失败：{e}")))?;
        (m.dev(), m.ino())
    };

    let work = TempWorkDir::create("xlsx-tpl")?;
    let staged_tpl = work.0.join("template_input.xlsx");
    let sha256_before =
        hash_and_copy_from_pinned_fd(&mut tpl_file, &staged_tpl, MAX_XLSX_TEMPLATE_BYTES)?;
    drop(tpl_file);

    let stem = canon_tpl
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("报价单模板")
        .to_string();

    Ok((
        work,
        PinnedXlsxTemplate {
            canon_path: canon_tpl,
            stem,
            sha256_before,
            #[cfg(unix)]
            dev_ino,
            staged_path: staged_tpl,
            explicit,
        },
    ))
}

/// 在隔离 `0o700` 临时工作区内通过 `python3 -I`（仅 stdlib `zipfile`/`xml.etree.ElementTree`/`json`/`re`）
/// 真实克隆并填充多工作表 `.xlsx` 模板，永不向子进程传递原件路径。
fn clone_and_fill_xlsx_template(
    python_bin: &Path,
    work_dir: &Path,
    staged_tpl: &Path,
    staged_out: &Path,
    payload: &Value,
) -> Result<CloneFillOutcome> {
    let payload_path = work_dir.join("quote_payload.json");
    let payload_bytes = serde_json::to_vec(payload)
        .map_err(|e| WeSlackError::StorageIo(format!("序列化报价模板数据失败：{e}")))?;
    fs::write(&payload_path, &payload_bytes)
        .map_err(|e| WeSlackError::StorageIo(format!("写入临时报价参数失败：{e}")))?;

    let src_arg = arg_for_work_dir(staged_tpl, work_dir);
    let dst_arg = arg_for_work_dir(staged_out, work_dir);
    let payload_arg = arg_for_work_dir(&payload_path, work_dir);

    let stdout_path = work_dir.join("py_stdout.txt");
    let stderr_path = work_dir.join("py_stderr.txt");
    let stdout_file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&stdout_path)
        .map_err(|e| WeSlackError::StorageIo(format!("创建模板引擎输出缓冲失败：{e}")))?;
    let stderr_file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&stderr_path)
        .map_err(|e| WeSlackError::StorageIo(format!("创建模板引擎日志缓冲失败：{e}")))?;

    let mut child = Command::new(python_bin)
        .current_dir(work_dir)
        .args([
            "-I",
            "-c",
            INLINE_CLONE_FILL_XLSX_SCRIPT,
            &src_arg,
            &dst_arg,
            &payload_arg,
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::from(stdout_file))
        .stderr(std::process::Stdio::from(stderr_file))
        .spawn()
        .map_err(|e| WeSlackError::StorageIo(format!("调用本地模板引擎失败：{e}")))?;

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(WeSlackError::StorageIo(
                        "模板套用超过 20 秒未完成，已自动中止，请精简模板或改用标准公式表后重试。"
                            .to_string(),
                    ));
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(WeSlackError::StorageIo(format!("等待本地模板引擎退出失败：{e}")));
            }
        }
    };

    if !status.success() {
        let stderr = fs::read_to_string(&stderr_path)
            .unwrap_or_default()
            .trim()
            .to_string();
        if let Some(msg) = stderr
            .strip_prefix("SECURITY_ERROR:")
            .or_else(|| stderr.strip_prefix("INVALID_XLSX:"))
        {
            return Err(WeSlackError::InvalidInput(msg.trim().to_string()));
        }
        return Err(WeSlackError::InvalidInput(
            "无法解析或套用所选 Excel 模板，请确认文件为未加密的标准 .xlsx 格式后重试。"
                .to_string(),
        ));
    }

    let stdout = fs::read_to_string(&stdout_path)
        .map_err(|e| WeSlackError::StorageIo(format!("读取模板生成结果失败：{e}")))?
        .trim()
        .to_string();
    let outcome: CloneFillOutcome = serde_json::from_str(&stdout).map_err(|e| {
        WeSlackError::StorageIo(format!("解析模板生成结果失败：{e}（stdout={stdout}）"))
    })?;
    if outcome.mode != "template_placeholder_fill" && outcome.mode != "template_sheet_append" {
        return Err(WeSlackError::StorageIo(format!(
            "模板引擎返回了未知模式：{}",
            outcome.mode
        )));
    }
    if outcome.preserved_sheets == 0 || !staged_out.is_file() {
        return Err(WeSlackError::StorageIo(
            "模板套用结果缺少有效输出文件，已自动中止。".to_string(),
        ));
    }
    let out_len = fs::metadata(staged_out).map(|m| m.len()).unwrap_or(0);
    if out_len == 0 {
        return Err(WeSlackError::StorageIo(
            "生成的报价单文件为空，已自动中止。".to_string(),
        ));
    }
    Ok(outcome)
}

#[allow(clippy::too_many_arguments)]
fn build_builtin_formula_quote_xlsx(
    title: &str,
    customer_name: &str,
    date_str: &str,
    currency: &str,
    fx_rate: Option<f64>,
    tax_decimal: f64,
    source_note: &str,
    clean_items: &[QuoteLineItemInput],
    subtotal: f64,
    tax_amount: f64,
    grand_total: f64,
    converted_currency: Option<&str>,
    converted_total_exact: Option<f64>,
    notes: Option<&str>,
) -> (Vec<u8>, usize) {
    let mut rows_xml = String::with_capacity(4096);
    // Row 1: Title
    rows_xml.push_str(&format!(
        r#"<row r="1" ht="26" customHeight="1">{}</row>"#,
        xml_user_str_cell("A1", 1, title)
    ));
    // Row 2: Customer + Date
    rows_xml.push_str(&format!(
        r#"<row r="2">{}{}{}{}</row>"#,
        xml_inline_str_cell("A2", 2, "客户名称"),
        xml_user_str_cell("B2", 3, customer_name),
        xml_inline_str_cell("C2", 2, "报价日期"),
        xml_inline_str_cell("D2", 3, date_str),
    ));
    // Row 3: Currency + FX rate (D3 numeric when set)
    let fx_cell = match fx_rate {
        Some(rate) => xml_number_cell("D3", 4, rate),
        None => xml_inline_str_cell("D3", 3, "未设置"),
    };
    rows_xml.push_str(&format!(
        r#"<row r="3">{}{}{}{}</row>"#,
        xml_inline_str_cell("A3", 2, "报价币种"),
        xml_inline_str_cell("B3", 3, currency),
        xml_inline_str_cell("C3", 2, "美元汇率 (1 USD = CNY)"),
        fx_cell,
    ));
    // Row 4: Tax rate decimal in B4 + template note
    rows_xml.push_str(&format!(
        r#"<row r="4">{}{}{}{}</row>"#,
        xml_inline_str_cell("A4", 2, "税率"),
        xml_number_cell("B4", 7, tax_decimal),
        xml_inline_str_cell("C4", 2, "备注说明"),
        xml_user_str_cell("D4", 3, source_note),
    ));
    // Row 6: Table header
    rows_xml.push_str(&format!(
        r#"<row r="6" ht="22" customHeight="1">{}{}{}{}{}{}</row>"#,
        xml_inline_str_cell("A6", 2, "序号"),
        xml_inline_str_cell("B6", 2, "产品名称 / 规格"),
        xml_inline_str_cell("C6", 2, "数量"),
        xml_inline_str_cell("D6", 2, &format!("单价 ({currency})")),
        xml_inline_str_cell("E6", 2, &format!("小计 ({currency})")),
        xml_inline_str_cell("F6", 2, "备注"),
    ));

    let first_item_row: usize = 7;
    let mut formula_count: usize = 0;

    for (idx, item) in clean_items.iter().enumerate() {
        let r = first_item_row + idx;
        let line_total = item.qty * item.unit_price;
        formula_count += 1;
        rows_xml.push_str(&format!(
            r#"<row r="{r}">{}{}{}{}{}{}</row>"#,
            xml_number_cell(&format!("A{r}"), 4, (idx + 1) as f64),
            xml_user_str_cell(&format!("B{r}"), 3, &item.name),
            xml_number_cell(&format!("C{r}"), 4, item.qty),
            xml_number_cell(&format!("D{r}"), 5, item.unit_price),
            xml_formula_cell(&format!("E{r}"), 5, &format!("C{r}*D{r}"), line_total),
            xml_user_str_cell(&format!("F{r}"), 3, item.note.as_deref().unwrap_or("")),
        ));
    }

    let last_item_row = first_item_row + clean_items.len() - 1;
    let sub_row = last_item_row + 1;
    let tax_row = sub_row + 1;
    let grand_row = tax_row + 1;

    // Subtotal row: =SUM(E7:E{last_item_row})
    formula_count += 1;
    rows_xml.push_str(&format!(
        r#"<row r="{sub_row}">{}{}</row>"#,
        xml_inline_str_cell(&format!("D{sub_row}"), 2, "小计 (Subtotal)"),
        xml_formula_cell(
            &format!("E{sub_row}"),
            5,
            &format!("SUM(E{first_item_row}:E{last_item_row})"),
            subtotal,
        ),
    ));
    // Tax row: =E{sub_row}*$B$4
    formula_count += 1;
    rows_xml.push_str(&format!(
        r#"<row r="{tax_row}">{}{}</row>"#,
        xml_inline_str_cell(&format!("D{tax_row}"), 2, "税额 (Tax)"),
        xml_formula_cell(
            &format!("E{tax_row}"),
            5,
            &format!("E{sub_row}*$B$4"),
            tax_amount,
        ),
    ));
    // Grand Total row: =E{sub_row}+E{tax_row}
    formula_count += 1;
    rows_xml.push_str(&format!(
        r#"<row r="{grand_row}" ht="22" customHeight="1">{}{}</row>"#,
        xml_inline_str_cell(&format!("D{grand_row}"), 6, &format!("总计 ({currency})")),
        xml_formula_cell(
            &format!("E{grand_row}"),
            6,
            &format!("E{sub_row}+E{tax_row}"),
            grand_total,
        ),
    ));

    let mut next_row = grand_row + 1;
    if let (Some(conv_cur), Some(conv_val)) = (converted_currency, converted_total_exact) {
        if conv_cur == "USD" {
            formula_count += 1;
            rows_xml.push_str(&format!(
                r#"<row r="{next_row}">{}{}</row>"#,
                xml_inline_str_cell(&format!("D{next_row}"), 2, "折合美元 (USD)"),
                xml_formula_cell(&format!("E{next_row}"), 5, &format!("E{grand_row}/$D$3"), conv_val),
            ));
            next_row += 1;
        } else if conv_cur == "CNY" {
            formula_count += 1;
            rows_xml.push_str(&format!(
                r#"<row r="{next_row}">{}{}</row>"#,
                xml_inline_str_cell(&format!("D{next_row}"), 2, "折合人民币 (CNY)"),
                xml_formula_cell(&format!("E{next_row}"), 5, &format!("E{grand_row}*$D$3"), conv_val),
            ));
            next_row += 1;
        }
    }

    if let Some(note_text) = notes.map(str::trim).filter(|s| !s.is_empty()) {
        next_row += 1;
        rows_xml.push_str(&format!(
            r#"<row r="{next_row}">{}{}</row>"#,
            xml_inline_str_cell(&format!("A{next_row}"), 2, "条款说明"),
            xml_user_str_cell(&format!("B{next_row}"), 3, note_text),
        ));
    }

    let content_types_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>
</Types>"#;

    let root_rels_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#;

    let workbook_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets>
    <sheet name="报价单 Quote" sheetId="1" r:id="rId1"/>
  </sheets>
  <calcPr fullCalcOnLoad="1"/>
</workbook>"#;

    let workbook_rels_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"#;

    let styles_xml = r##"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <numFmts count="3">
    <numFmt numFmtId="164" formatCode="#,##0.##"/>
    <numFmt numFmtId="165" formatCode="#,##0.00"/>
    <numFmt numFmtId="166" formatCode="0.0%"/>
  </numFmts>
  <fonts count="3">
    <font><sz val="11"/><name val="PingFang SC"/></font>
    <font><b/><sz val="14"/><name val="PingFang SC"/></font>
    <font><b/><sz val="11"/><name val="PingFang SC"/></font>
  </fonts>
  <fills count="4">
    <fill><patternFill patternType="none"/></fill>
    <fill><patternFill patternType="gray125"/></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FFEEF2F6"/><bgColor indexed="64"/></patternFill></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FFE6F4EC"/><bgColor indexed="64"/></patternFill></fill>
  </fills>
  <borders count="2">
    <border><left/><right/><top/><bottom/><diagonal/></border>
    <border>
      <left style="thin"><color rgb="FFD0D7DE"/></left>
      <right style="thin"><color rgb="FFD0D7DE"/></right>
      <top style="thin"><color rgb="FFD0D7DE"/></top>
      <bottom style="thin"><color rgb="FFD0D7DE"/></bottom>
      <diagonal/>
    </border>
  </borders>
  <cellStyleXfs count="1">
    <xf numFmtId="0" fontId="0" fillId="0" borderId="0"/>
  </cellStyleXfs>
  <cellXfs count="8">
    <xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>
    <xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/>
    <xf numFmtId="0" fontId="2" fillId="2" borderId="1" xfId="0" applyFont="1" applyFill="1" applyBorder="1"/>
    <xf numFmtId="0" fontId="0" fillId="0" borderId="1" xfId="0" applyBorder="1"/>
    <xf numFmtId="164" fontId="0" fillId="0" borderId="1" xfId="0" applyNumberFormat="1" applyBorder="1"/>
    <xf numFmtId="165" fontId="0" fillId="0" borderId="1" xfId="0" applyNumberFormat="1" applyBorder="1"/>
    <xf numFmtId="165" fontId="2" fillId="3" borderId="1" xfId="0" applyNumberFormat="1" applyFont="1" applyFill="1" applyBorder="1"/>
    <xf numFmtId="166" fontId="0" fillId="0" borderId="1" xfId="0" applyNumberFormat="1" applyBorder="1"/>
  </cellXfs>
</styleSheet>"##;

    let sheet1_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <cols>
    <col min="1" max="1" width="10" customWidth="1"/>
    <col min="2" max="2" width="34" customWidth="1"/>
    <col min="3" max="3" width="14" customWidth="1"/>
    <col min="4" max="4" width="20" customWidth="1"/>
    <col min="5" max="5" width="20" customWidth="1"/>
    <col min="6" max="6" width="26" customWidth="1"/>
  </cols>
  <sheetData>{rows_xml}</sheetData>
</worksheet>"#
    );

    let zip_bytes = build_zip_store_archive(&[
        ("[Content_Types].xml", content_types_xml.as_bytes()),
        ("_rels/.rels", root_rels_xml.as_bytes()),
        ("xl/workbook.xml", workbook_xml.as_bytes()),
        ("xl/_rels/workbook.xml.rels", workbook_rels_xml.as_bytes()),
        ("xl/styles.xml", styles_xml.as_bytes()),
        ("xl/worksheets/sheet1.xml", sheet1_xml.as_bytes()),
    ]);
    (zip_bytes, formula_count)
}

/// 一键生成带真实可算 Excel 公式的报价单（`.xlsx`）：
/// - 纯 Rust 原生生成标准 OOXML，所有明细行含 `=C{r}*D{r}`、小计含 `=SUM(E7:E{last})`、
///   税额含 `=E{sub}*$B$4`、合计含 `=E{sub}+E{tax}`，若配置美元汇率则附带实时折算公式；
/// - 严格零 `#REF!`、防御公式注入、XML 1.0 合法字符过滤、拒绝非有限溢出总计、只写 `export_output_dir`；
/// - 若 `quote_template_dir` 存在 `.xlsx` 模板则只读参考其命名规范并校验前后 SHA-256 绝不改动。
pub fn export_formula_quote_xlsx(
    store: &HybridStore,
    req: FormulaQuoteExportRequest,
) -> Result<FormulaQuoteExportReceipt> {
    let customer_name = req.customer_name.trim().to_string();
    if customer_name.is_empty() {
        return Err(WeSlackError::InvalidInput(
            "请先填写客户名称再生成报价单。".to_string(),
        ));
    }
    if req.items.is_empty() {
        return Err(WeSlackError::InvalidInput(
            "请至少填写 1 行产品明细（品名、数量、单价）。".to_string(),
        ));
    }
    if req.items.len() > 200 {
        return Err(WeSlackError::InvalidInput(
            "单张报价单最多支持 200 行产品明细。".to_string(),
        ));
    }

    let mut clean_items: Vec<QuoteLineItemInput> = Vec::with_capacity(req.items.len());
    for (idx, item) in req.items.iter().enumerate() {
        let name = item.name.trim().to_string();
        if name.is_empty() {
            return Err(WeSlackError::InvalidInput(format!(
                "第 {} 行产品名称不能为空，请补充后重试。",
                idx + 1
            )));
        }
        if !item.qty.is_finite() || item.qty <= 0.0 {
            return Err(WeSlackError::InvalidInput(format!(
                "第 {} 行「{name}」的数量必须大于 0。",
                idx + 1
            )));
        }
        if !item.unit_price.is_finite() || item.unit_price < 0.0 {
            return Err(WeSlackError::InvalidInput(format!(
                "第 {} 行「{name}」的单价不能为负数。",
                idx + 1
            )));
        }
        let line_total = item.qty * item.unit_price;
        check_finite_money(line_total, &format!("第 {} 行「{name}」小计金额", idx + 1))?;
        clean_items.push(QuoteLineItemInput {
            name,
            qty: item.qty,
            unit_price: item.unit_price,
            note: item
                .note
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from),
        });
    }

    let currency = req
        .currency
        .as_deref()
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "CNY".to_string());
    if !ALLOWED_CURRENCIES.contains(&currency.as_str()) {
        return Err(WeSlackError::InvalidInput(format!(
            "暂不支持币种「{currency}」，请选择 CNY、USD 或 EUR。"
        )));
    }

    let tax_pct = req.tax_rate_percent.unwrap_or(0.0);
    if !tax_pct.is_finite() || !(0.0..=100.0).contains(&tax_pct) {
        return Err(WeSlackError::InvalidInput(
            "税率需在 0% 到 100% 之间。".to_string(),
        ));
    }
    let tax_decimal = tax_pct / 100.0;

    let (readonly_dirs, export_dir, template_dir, saved_fx) = load_export_policy(store)?;
    if let Some(raw_fx) = req.usd_cny_rate {
        if !raw_fx.is_finite() || raw_fx <= 0.0 {
            return Err(WeSlackError::InvalidInput(
                "美元汇率必须为大于 0 的有限数字。".to_string(),
            ));
        }
    }
    let fx_rate = req
        .usd_cny_rate
        .or(saved_fx)
        .filter(|v| v.is_finite() && *v > 0.0);

    // 先做全额有限性校验，确保绝不会出现 NaN / Infinity 落盘或 JSON 序列化成 null
    let mut subtotal = 0.0_f64;
    for (idx, item) in clean_items.iter().enumerate() {
        let line_total = check_finite_money(
            item.qty * item.unit_price,
            &format!("第 {} 行小计金额", idx + 1),
        )?;
        subtotal = check_finite_money(subtotal + line_total, "报价单小计金额")?;
    }
    let tax_amount = check_finite_money(subtotal * tax_decimal, "报价单税额")?;
    let grand_total = check_finite_money(subtotal + tax_amount, "报价单合计金额")?;

    let mut converted_currency: Option<String> = None;
    let mut converted_total_exact: Option<f64> = None;
    if let Some(rate) = fx_rate {
        if currency == "CNY" {
            let usd = check_finite_money(grand_total / rate, "折合美元金额")?;
            converted_currency = Some("USD".to_string());
            converted_total_exact = Some(usd);
        } else if currency == "USD" {
            let cny = check_finite_money(grand_total * rate, "折合人民币金额")?;
            converted_currency = Some("CNY".to_string());
            converted_total_exact = Some(cny);
        }
    }

    // 只读探测与单句柄锁定模板：支持显式 template_path 或自动读取 quote_template_dir 中首个 .xlsx；
    // 全程 O_NOFOLLOW + (dev, ino) + 隔离 0o700 临时副本，绝不向外部进程暴露原件路径。
    let fallback_base = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let explicit_tpl = req
        .template_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);

    let staged_tpl_state: Option<(TempWorkDir, PinnedXlsxTemplate)> =
        if let Some(raw_tpl) = explicit_tpl {
            Some(stage_pinned_xlsx_template(&raw_tpl, true, &fallback_base)?)
        } else if let Some(auto_tpl) = template_dir.as_deref().and_then(find_readonly_xlsx_template)
        {
            Some(stage_pinned_xlsx_template(
                &auto_tpl.to_string_lossy(),
                false,
                &fallback_base,
            )?)
        } else {
            None
        };

    fs::create_dir_all(&export_dir).map_err(|e| {
        WeSlackError::StorageIo(format!(
            "无法创建导出文件夹（{}）：{e}",
            export_dir.display()
        ))
    })?;
    let canon_export_dir = fs::canonicalize(&export_dir).map_err(|e| {
        WeSlackError::StorageIo(format!(
            "无法解析导出文件夹（{}）：{e}",
            export_dir.display()
        ))
    })?;
    if is_sensitive_open_path(&canon_export_dir)
        || has_forbidden_bundle_or_exec_component(&canon_export_dir)
    {
        return Err(WeSlackError::InvalidInput(
            "出于安全保护，导出文件夹无效（禁止指向敏感目录或应用包），请重新选择。".to_string(),
        ));
    }

    let desired_name = if let Some(explicit) = req.output_filename.as_deref() {
        validate_single_filename(explicit, "xlsx")?
    } else {
        let safe_customer = sanitize_filename_segment(&customer_name, 30, "客户");
        let stamp = Local::now().format("%Y%m%d_%H%M%S");
        format!("报价单_{safe_customer}_{currency}_{stamp}.xlsx")
    };

    let date_str = Local::now().format("%Y-%m-%d").to_string();
    let title = req
        .quote_title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .or_else(|| {
            staged_tpl_state
                .as_ref()
                .map(|(_, tpl)| format!("{} · {customer_name}", tpl.stem))
        })
        .unwrap_or_else(|| format!("报价单 / Proforma Invoice · {customer_name}"));

    let source_note = match &staged_tpl_state {
        Some((_, tpl)) => format!("参考只读模板：{}（原模板未改动）", tpl.stem),
        None => "WeSlack 标准公式报价单（所有合计均为实时 Excel 公式）".to_string(),
    };
    let converted_total = converted_total_exact.map(|v| (v * 100.0).round() / 100.0);

    // 若锁定了真实 .xlsx 模板且本机存在 python3，则在隔离工作区内真实克隆并保留全部工作表与样式；
    // 显式指定了无效/非 ZIP 模板时严格 fail-closed 拒绝；仅当自动发现非 ZIP 占位文件或无 python3 时优雅回退纯 Rust 内置生成器。
    let mut cloned_result: Option<(PathBuf, String, usize, usize)> = None;
    if let Some((ref work, ref tpl)) = staged_tpl_state {
        let is_zip = file_starts_with_zip_magic(&tpl.staged_path);
        if !is_zip {
            if tpl.explicit {
                return Err(WeSlackError::InvalidInput(
                    "所选模板文件不是有效的 Excel (.xlsx) 压缩包，请确认文件未损坏后重试。"
                        .to_string(),
                ));
            }
        } else if let Some(python_bin) = find_executable("python3") {
            let staged_out = work.0.join("rendered_quote.xlsx");
            let payload = json!({
                "customer_name": customer_name,
                "quote_title": title,
                "date_str": date_str,
                "currency": currency,
                "usd_cny_rate": fx_rate,
                "tax_decimal": tax_decimal,
                "notes": req.notes.as_deref().map(str::trim).unwrap_or(""),
                "template_stem": tpl.stem,
                "items": clean_items,
                "subtotal": subtotal,
                "tax_amount": tax_amount,
                "grand_total": grand_total,
                "converted_currency": converted_currency,
                "converted_total": converted_total_exact,
            });
            let outcome = clone_and_fill_xlsx_template(
                &python_bin,
                &work.0,
                &tpl.staged_path,
                &staged_out,
                &payload,
            )?;
            let staged_out_sha = sha256_file_hex(&staged_out)?;
            let placed = place_staged_file_atomically_no_clobber(
                &staged_out,
                &canon_export_dir,
                &desired_name,
                &readonly_dirs,
            )?;
            let placed_sha = match open_nofollow_and_verify_identity(&placed, false)
                .and_then(|mut f| sha256_reader_hex(&mut f))
            {
                Ok(s) => s,
                Err(e) => {
                    let _ = fs::remove_file(&placed);
                    return Err(e);
                }
            };
            if placed_sha != staged_out_sha {
                let _ = fs::remove_file(&placed);
                return Err(WeSlackError::StorageIo(
                    "导出文件落盘校验不一致，已自动清理，请重新生成。".to_string(),
                ));
            }
            cloned_result = Some((
                placed,
                outcome.mode,
                outcome.preserved_sheets,
                outcome.formula_count,
            ));
        } else if tpl.explicit {
            return Err(WeSlackError::StorageIo(
                "当前环境未找到 Python 3 运行时，无法套用自定义 Excel 模板，请安装后重试或清空模板改用标准报价单。"
                    .to_string(),
            ));
        }
    }

    let (dst_path, template_mode, preserved_sheet_count, formula_count) =
        if let Some(res) = cloned_result {
            res
        } else {
            let (zip_bytes, built_in_formulas) = build_builtin_formula_quote_xlsx(
                &title,
                &customer_name,
                &date_str,
                &currency,
                fx_rate,
                tax_decimal,
                &source_note,
                &clean_items,
                subtotal,
                tax_amount,
                grand_total,
                converted_currency.as_deref(),
                converted_total_exact,
                req.notes.as_deref(),
            );
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let seq = TEMP_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
            let tmp_out = validate_workspace_write_path(
                &canon_export_dir.join(format!(
                    ".weslack-quote-tmp-{}-{nanos}-{seq}.xlsx",
                    std::process::id()
                )),
                &readonly_dirs,
                &canon_export_dir,
            )
            .map_err(WeSlackError::InvalidInput)?;

            {
                let mut staged_file = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&tmp_out)
                    .map_err(|e| {
                        WeSlackError::StorageIo(format!("创建报价单暂存文件失败：{e}"))
                    })?;
                if let Err(e) = staged_file
                    .write_all(&zip_bytes)
                    .and_then(|_| staged_file.sync_all())
                {
                    drop(staged_file);
                    let _ = fs::remove_file(&tmp_out);
                    return Err(WeSlackError::StorageIo(format!("写入报价单文件失败：{e}")));
                }
            }
            let staged_guard = StagedFileGuard(tmp_out);
            let expected_builtin_sha = sha256_file_hex(&staged_guard.0)?;
            let placed = place_staged_file_atomically_no_clobber(
                &staged_guard.0,
                &canon_export_dir,
                &desired_name,
                &readonly_dirs,
            )?;
            let placed_builtin_sha = match open_nofollow_and_verify_identity(&placed, false)
                .and_then(|mut f| sha256_reader_hex(&mut f))
            {
                Ok(s) => s,
                Err(e) => {
                    let _ = fs::remove_file(&placed);
                    return Err(e);
                }
            };
            if placed_builtin_sha != expected_builtin_sha {
                let _ = fs::remove_file(&placed);
                return Err(WeSlackError::StorageIo(
                    "标准报价单落盘校验不一致，已自动清理，请重新生成。".to_string(),
                ));
            }
            (placed, "built_in".to_string(), 0usize, built_in_formulas)
        };

    let mut template_used: Option<String> = None;
    if let Some((_work, tpl)) = &staged_tpl_state {
        if dst_path == tpl.canon_path {
            return Err(WeSlackError::InvalidInput(
                "拒绝覆写原模板文件：新报价单必须另存为新文件。".to_string(),
            ));
        }
        let mut after_tpl_file = match open_nofollow_and_verify_identity(&tpl.canon_path, false) {
            Ok(f) => f,
            Err(e) => {
                let _ = fs::remove_file(&dst_path);
                return Err(e);
            }
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let after_meta = match after_tpl_file.metadata() {
                Ok(m) => m,
                Err(e) => {
                    let _ = fs::remove_file(&dst_path);
                    return Err(WeSlackError::StorageIo(format!(
                        "复核报价模板描述符状态失败：{e}"
                    )));
                }
            };
            if (after_meta.dev(), after_meta.ino()) != tpl.dev_ino {
                let _ = fs::remove_file(&dst_path);
                return Err(WeSlackError::StorageIo(
                    "检测到报价模板在导出期间被替换，已中止交付并清理导出副本，请立即核查原模板。"
                        .to_string(),
                ));
            }
        }
        let sha_after = match sha256_reader_hex(&mut after_tpl_file) {
            Ok(sha) => sha,
            Err(e) => {
                let _ = fs::remove_file(&dst_path);
                return Err(e);
            }
        };
        if sha_after != tpl.sha256_before {
            let _ = fs::remove_file(&dst_path);
            return Err(WeSlackError::StorageIo(
                "检测到报价模板文件校验不一致，已中止交付并清理导出副本。".to_string(),
            ));
        }
        template_used = Some(tpl.canon_path.to_string_lossy().to_string());
    }

    let output_bytes = fs::metadata(&dst_path).map(|m| m.len()).unwrap_or(0);
    if output_bytes == 0 {
        let _ = fs::remove_file(&dst_path);
        return Err(WeSlackError::StorageIo(
            "生成的报价单文件为空，已自动清理。".to_string(),
        ));
    }

    Ok(FormulaQuoteExportReceipt {
        ok: true,
        output_path: dst_path.to_string_lossy().to_string(),
        export_dir: canon_export_dir.to_string_lossy().to_string(),
        customer_name,
        currency,
        usd_cny_rate: fx_rate,
        item_count: clean_items.len(),
        subtotal: (subtotal * 100.0).round() / 100.0,
        tax_amount: (tax_amount * 100.0).round() / 100.0,
        grand_total: (grand_total * 100.0).round() / 100.0,
        converted_currency,
        converted_total,
        formula_count,
        template_used,
        template_untouched: true,
        template_mode,
        preserved_sheet_count,
        output_bytes,
    })
}

/// 逐组件检查规范路径是否落入敏感目录或密钥/数据库文件（无论末尾有无斜杠均阻断）。
fn is_sensitive_open_path(canon: &Path) -> bool {
    for comp in canon.components() {
        if let Component::Normal(seg) = comp {
            let lower = seg.to_string_lossy().to_ascii_lowercase();
            if SENSITIVE_DIR_OR_FILE_NAMES.contains(&lower.as_str())
                || lower.starts_with(".env.")
                || lower.contains("keychain")
            {
                return true;
            }
        }
    }
    if let Some(name) = canon.file_name().and_then(|n| n.to_str()) {
        let lower = name.to_ascii_lowercase();
        if SENSITIVE_FILE_SUFFIXES.iter().any(|s| lower.ends_with(s)) {
            return true;
        }
    }
    let full_lower = canon.to_string_lossy().to_ascii_lowercase();
    full_lower.ends_with("/.weslack/config.json")
}

/// 阻断 macOS 应用包 / 工作流包 / 脚本与可执行包扩展名（含目录型 `.app`/`.workflow`/`.scptd` 等及祖先目录）。
fn has_forbidden_bundle_or_exec_component(canon: &Path) -> bool {
    for comp in canon.components() {
        if let Component::Normal(seg) = comp {
            let seg_path = Path::new(seg);
            if let Some(ext) = seg_path.extension().and_then(|e| e.to_str()) {
                let lower = ext.to_ascii_lowercase();
                if FORBIDDEN_BUNDLE_OR_EXEC_EXTS.contains(&lower.as_str()) {
                    return true;
                }
            }
        }
    }
    false
}

/// 校验并规范化可供访达定位的本地路径（Fail-Closed，零符号链接）：
/// 1. 统一展开 `~`，拒绝 `..` 与末段符号链接，并逐级校验从规范 `export_dir` 到目标的每一段均零符号链接；
/// 2. 严格限制仅允许定位已配置的独立导出文件夹自身，或该文件夹内白名单交付文件（`.xlsx`/`.pdf`/`.png`/`.jpg`/`.jpeg`/`.webp`）；
/// 3. 严禁访问敏感凭据/数据库目录或 `.app`/`.workflow`/`.pkg`/`.scptd`/`.sh` 等包/脚本路径。
pub fn validate_reveal_or_open_path(
    raw_path: &str,
    configured_export_dir: Option<&str>,
    _open_file: bool,
) -> Result<PathBuf> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err(WeSlackError::InvalidInput(
            "请指定要在访达中定位的本地文件或导出文件夹路径。".to_string(),
        ));
    }
    let fallback_base = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let expanded_input_raw = expand_tilde_lexical(Path::new(trimmed));
    let expanded_input = if expanded_input_raw.is_absolute() {
        expanded_input_raw
    } else {
        fallback_base.join(expanded_input_raw)
    };
    let lex_input = lexical_normalize_no_parent(&expanded_input)?;

    let effective_export_raw = configured_export_dir
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("~/Downloads/WeSlack-Exports");
    let expanded_export_raw = expand_tilde_lexical(Path::new(effective_export_raw));
    let expanded_export = if expanded_export_raw.is_absolute() {
        expanded_export_raw
    } else {
        fallback_base.join(expanded_export_raw)
    };
    let lex_export = lexical_normalize_no_parent(&expanded_export)?;

    if is_sensitive_open_path(&lex_export) || has_forbidden_bundle_or_exec_component(&lex_export) {
        return Err(WeSlackError::InvalidInput(
            "出于安全保护，导出文件夹配置无效（禁止敏感目录或应用包），请重新设置导出文件夹。"
                .to_string(),
        ));
    }

    let canon_home = std::env::var("HOME")
        .ok()
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .and_then(|h| fs::canonicalize(Path::new(&h)).ok());
    let canon_tmp = fs::canonicalize(std::env::temp_dir()).ok();

    // 若用户点击「打开导出文件夹」且目录尚未创建，仅当其严格匹配配置导出目录、非敏感、非 bundle 且在安全根内时自动创建
    if fs::symlink_metadata(&lex_export).is_err() && lex_input == lex_export {
        let resolved_export_probe = resolve_canonical_safe_path(&lex_export, &fallback_base);
        let export_in_safe_root = canon_home
            .as_ref()
            .map(|h| resolved_export_probe.starts_with(h))
            .unwrap_or(false)
            || canon_tmp
                .as_ref()
                .map(|t| resolved_export_probe.starts_with(t))
                .unwrap_or(false);
        if export_in_safe_root
            && !is_sensitive_open_path(&resolved_export_probe)
            && !has_forbidden_bundle_or_exec_component(&resolved_export_probe)
        {
            fs::create_dir_all(&lex_export)
                .map_err(|e| WeSlackError::StorageIo(format!("创建导出文件夹失败：{e}")))?;
        }
    }

    let export_lmeta = fs::symlink_metadata(&lex_export).map_err(|_| {
        WeSlackError::InvalidInput(format!(
            "尚未找到已配置的导出文件夹，请先在设置中核对：{}",
            lex_export.display()
        ))
    })?;
    if export_lmeta.file_type().is_symlink() || !export_lmeta.is_dir() {
        return Err(WeSlackError::InvalidInput(
            "出于安全保护，导出文件夹必须是真实本地文件夹，不能是符号链接。".to_string(),
        ));
    }
    let canon_export = fs::canonicalize(&lex_export).map_err(|_| {
        WeSlackError::InvalidInput(format!(
            "无法解析导出文件夹路径：{}",
            lex_export.display()
        ))
    })?;
    if is_sensitive_open_path(&canon_export)
        || has_forbidden_bundle_or_exec_component(&canon_export)
    {
        return Err(WeSlackError::InvalidInput(
            "出于安全保护，禁止访问密钥、凭据、配置、数据库或应用包目录。".to_string(),
        ));
    }

    // 1. 先检查原始输入路径末段：凡符号链接立即拒绝
    let raw_lmeta = fs::symlink_metadata(&lex_input).map_err(|_| {
        WeSlackError::InvalidInput(format!(
            "找不到该文件或文件夹，可能已被移动：{}",
            lex_input.display()
        ))
    })?;
    if raw_lmeta.file_type().is_symlink() {
        return Err(WeSlackError::InvalidInput(
            "出于安全保护，禁止通过符号链接打开或定位文件。".to_string(),
        ));
    }

    // 2. 目标必须严格落在配置导出文件夹内（或即导出文件夹自身），剥离前缀后逐段核验零中间符号链接
    let rel = if let Ok(r) = lex_input.strip_prefix(&canon_export) {
        r.to_path_buf()
    } else if let Ok(r) = lex_input.strip_prefix(&lex_export) {
        r.to_path_buf()
    } else {
        return Err(WeSlackError::InvalidInput(
            "出于安全保护，仅允许定位独立导出文件夹自身或该文件夹内生成的交付文件。".to_string(),
        ));
    };

    let mut cursor = canon_export.clone();
    for comp in rel.components() {
        match comp {
            Component::Normal(seg) => {
                cursor.push(seg);
                let seg_lmeta = fs::symlink_metadata(&cursor).map_err(|_| {
                    WeSlackError::InvalidInput(format!(
                        "找不到目标文件或文件夹：{}",
                        cursor.display()
                    ))
                })?;
                if seg_lmeta.file_type().is_symlink() {
                    return Err(WeSlackError::InvalidInput(
                        "出于安全保护，检测到路径中存在符号链接，已拒绝访问。".to_string(),
                    ));
                }
            }
            Component::CurDir => {}
            _ => {
                return Err(WeSlackError::InvalidInput(
                    "目标路径包含非法目录片段，已拒绝访问。".to_string(),
                ));
            }
        }
    }

    let canon = fs::canonicalize(&cursor).map_err(|_| {
        WeSlackError::InvalidInput(format!(
            "无法解析目标路径（可能为失效软链接）：{}",
            cursor.display()
        ))
    })?;
    if canon != cursor || !(canon == canon_export || canon.starts_with(&canon_export)) {
        return Err(WeSlackError::InvalidInput(
            "目标路径超出独立导出文件夹范围，已拒绝访问。".to_string(),
        ));
    }
    if is_sensitive_open_path(&canon) {
        return Err(WeSlackError::InvalidInput(
            "出于安全保护，禁止访问密钥、凭据、配置或数据库目录与文件。".to_string(),
        ));
    }
    if has_forbidden_bundle_or_exec_component(&canon) {
        return Err(WeSlackError::InvalidInput(
            "出于安全保护，禁止打开应用程序包、工作流包或可执行脚本。".to_string(),
        ));
    }

    let final_lmeta = fs::symlink_metadata(&canon).map_err(|e| {
        WeSlackError::InvalidInput(format!("核验目标文件状态失败：{e}"))
    })?;
    if final_lmeta.file_type().is_symlink() {
        return Err(WeSlackError::InvalidInput(
            "出于安全保护，禁止通过符号链接打开或定位文件。".to_string(),
        ));
    }

    if canon == canon_export && final_lmeta.is_dir() {
        return Ok(canon);
    }

    if !final_lmeta.is_file() {
        return Err(WeSlackError::InvalidInput(
            "出于安全保护，仅支持定位独立导出文件夹自身或该文件夹内的普通交付文件。".to_string(),
        ));
    }
    let ext = canon
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if !SAFE_OPEN_FILE_EXTS.contains(&ext.as_str()) {
        return Err(WeSlackError::InvalidInput(
            "出于安全保护，仅支持定位导出文件夹内的报价表格（.xlsx）、PDF 或图片（PNG/JPG/WebP）交付文件。"
                .to_string(),
        ));
    }
    Ok(canon)
}

/// 在调用访达前立即执行 TOCTOU 防护：再次校验 `symlink_metadata`、重规范化路径，并以 `O_NOFOLLOW` 打开核对 `(dev, ino)` 与文件类型。
fn open_nofollow_and_verify_identity(canon: &Path, expect_dir: bool) -> Result<fs::File> {
    let lmeta = fs::symlink_metadata(canon).map_err(|e| {
        WeSlackError::InvalidInput(format!("目标路径状态核验失败：{e}"))
    })?;
    if lmeta.file_type().is_symlink() {
        return Err(WeSlackError::InvalidInput(
            "检测到目标路径在打开前被替换为符号链接，已中止操作。".to_string(),
        ));
    }
    let recanon = fs::canonicalize(canon).map_err(|e| {
        WeSlackError::InvalidInput(format!("目标路径复核失败：{e}"))
    })?;
    if recanon != canon {
        return Err(WeSlackError::InvalidInput(
            "检测到目标路径在打开前发生变化，已中止操作。".to_string(),
        ));
    }

    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(O_NOFOLLOW_FLAG);
    }
    let file = opts.open(canon).map_err(|e| {
        WeSlackError::InvalidInput(format!(
            "拒绝定位该路径（可能为符号链接或无权读取）：{e}"
        ))
    })?;
    let fmeta = file.metadata().map_err(|e| {
        WeSlackError::StorageIo(format!("读取目标文件描述符元数据失败：{e}"))
    })?;
    if expect_dir {
        if !fmeta.is_dir() {
            return Err(WeSlackError::InvalidInput(
                "目标文件夹在打开前类型发生变化，已中止操作。".to_string(),
            ));
        }
    } else if !fmeta.is_file() {
        return Err(WeSlackError::InvalidInput(
            "目标文件在打开前类型发生变化，已中止操作。".to_string(),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if fmeta.dev() != lmeta.dev() || fmeta.ino() != lmeta.ino() {
            return Err(WeSlackError::InvalidInput(
                "检测到目标文件在打开前被替换，已中止操作。".to_string(),
            ));
        }
    }
    Ok(file)
}

/// 供 Tauri `reveal_in_finder` 与本地 RPC `open_export_path` 共用的安全访达定位入口：
/// 统一展开 `~`、阻断一切符号链接、执行 `O_NOFOLLOW` + `(dev, ino)` 复核，并一律使用 `/usr/bin/open -R -- <canonical>` 仅在访达中高亮显示（永不执行文件）。
pub fn reveal_validated_export_path_native(
    raw_path: &str,
    configured_export_dir: Option<&str>,
    open_file: bool,
) -> Result<(PathBuf, bool)> {
    let canon = validate_reveal_or_open_path(raw_path, configured_export_dir, open_file)?;
    let expect_dir = canon.is_dir();
    let _pinned_fd = open_nofollow_and_verify_identity(&canon, expect_dir)?;

    let skip_native = std::env::var("WESLACK_NO_OSASCRIPT")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let mut native_opened = false;

    #[cfg(target_os = "macos")]
    if !skip_native {
        // Safety boundary: macOS Finder / LaunchServices has no `reveal_by_fd(int)` API, so `/usr/bin/open -R`
        // takes a path. Critically, `-R` (`--reveal`) ONLY sends Finder `kAERevealSelection` to highlight the item
        // in its enclosing window and NEVER launches or executes the path (even for `.app`, `.command`, or symlinks).
        // Combined with symlink-free export_dir walk + `O_NOFOLLOW` + `(dev, ino)` verification above, no code execution
        // or symlink launch is possible.
        let status = Command::new("/usr/bin/open")
            .args(["-R", "--"])
            .arg(&canon)
            .status()
            .map_err(|e| WeSlackError::StorageIo(format!("无法在访达中定位路径：{e}")))?;
        if !status.success() {
            return Err(WeSlackError::StorageIo(
                "访达定位该位置失败，请确认文件或文件夹未被移动。".to_string(),
            ));
        }
        native_opened = true;
    }

    #[cfg(not(target_os = "macos"))]
    if !skip_native {
        return Err(WeSlackError::InvalidInput(
            "当前仅支持在 macOS 访达中自动定位导出文件，请手动打开导出文件夹查看。".to_string(),
        ));
    }

    Ok((canon, native_opened))
}

/// RPC 版「在访达中定位导出文件或导出文件夹」（兼容桌面与本地浏览器预览，测试环境 `WESLACK_NO_OSASCRIPT=1` 静默跳过弹窗）。
pub fn open_export_path(store: &HybridStore, raw_path: &str, open_file: bool) -> Result<Value> {
    let settings = store.load_settings().ok();
    let export_cfg = settings
        .as_ref()
        .map(|s| s.export_output_dir.as_str())
        .filter(|s| !s.trim().is_empty());
    let (canon, native_opened) =
        reveal_validated_export_path_native(raw_path, export_cfg, open_file)?;

    Ok(json!({
        "ok": true,
        "path": canon.to_string_lossy().to_string(),
        "open_file": false,
        "native_opened": native_opened,
        "hint": if canon.is_dir() {
            "已在访达中定位导出文件夹"
        } else {
            "已在访达中选中该文件，可直接预览或拖入微信"
        }
    }))
}
