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
            "原件体积超过 {} MB 上限，请先压缩后再加水印。",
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
            if !p.is_file() {
                return false;
            }
            let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
            !name.starts_with('.')
                && !name.starts_with("~$")
                && p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("xlsx"))
                    .unwrap_or(false)
        })
        .collect();
    candidates.sort();
    candidates.into_iter().next()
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

    // 只读探测模板夹（如存在 .xlsx 模板，记录前后 SHA-256 严格验证未改动原件）
    let template_probe = template_dir
        .as_deref()
        .and_then(find_readonly_xlsx_template)
        .map(|p| -> Result<(PathBuf, String, String)> {
            let sha = sha256_file_hex(&p)?;
            let stem = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("报价单模板")
                .to_string();
            Ok((p, sha, stem))
        })
        .transpose()?;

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
            template_probe
                .as_ref()
                .map(|(_, _, stem)| format!("{stem} · {customer_name}"))
        })
        .unwrap_or_else(|| format!("报价单 / Proforma Invoice · {customer_name}"));

    let source_note = match &template_probe {
        Some((_, _, stem)) => format!("参考只读模板：{stem}（原模板未改动）"),
        None => "WeSlack 标准公式报价单（所有合计均为实时 Excel 公式）".to_string(),
    };

    let mut rows_xml = String::with_capacity(4096);
    // Row 1: Title
    rows_xml.push_str(&format!(
        r#"<row r="1" ht="26" customHeight="1">{}</row>"#,
        xml_user_str_cell("A1", 1, &title)
    ));
    // Row 2: Customer + Date
    rows_xml.push_str(&format!(
        r#"<row r="2">{}{}{}{}</row>"#,
        xml_inline_str_cell("A2", 2, "客户名称"),
        xml_user_str_cell("B2", 3, &customer_name),
        xml_inline_str_cell("C2", 2, "报价日期"),
        xml_inline_str_cell("D2", 3, &date_str),
    ));
    // Row 3: Currency + FX rate (D3 numeric when set)
    let fx_cell = match fx_rate {
        Some(rate) => xml_number_cell("D3", 4, rate),
        None => xml_inline_str_cell("D3", 3, "未设置"),
    };
    rows_xml.push_str(&format!(
        r#"<row r="3">{}{}{}{}</row>"#,
        xml_inline_str_cell("A3", 2, "报价币种"),
        xml_inline_str_cell("B3", 3, &currency),
        xml_inline_str_cell("C3", 2, "美元汇率 (1 USD = CNY)"),
        fx_cell,
    ));
    // Row 4: Tax rate decimal in B4 + template note
    rows_xml.push_str(&format!(
        r#"<row r="4">{}{}{}{}</row>"#,
        xml_inline_str_cell("A4", 2, "税率"),
        xml_number_cell("B4", 7, tax_decimal),
        xml_inline_str_cell("C4", 2, "备注说明"),
        xml_user_str_cell("D4", 3, &source_note),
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
    let mut converted_total: Option<f64> = None;

    if let (Some(conv_cur), Some(conv_val)) = (&converted_currency, converted_total_exact) {
        if conv_cur == "USD" {
            formula_count += 1;
            rows_xml.push_str(&format!(
                r#"<row r="{next_row}">{}{}</row>"#,
                xml_inline_str_cell(&format!("D{next_row}"), 2, "折合美元 (USD)"),
                xml_formula_cell(&format!("E{next_row}"), 5, &format!("E{grand_row}/$D$3"), conv_val),
            ));
            converted_total = Some((conv_val * 100.0).round() / 100.0);
            next_row += 1;
        } else if conv_cur == "CNY" {
            formula_count += 1;
            rows_xml.push_str(&format!(
                r#"<row r="{next_row}">{}{}</row>"#,
                xml_inline_str_cell(&format!("D{next_row}"), 2, "折合人民币 (CNY)"),
                xml_formula_cell(&format!("E{next_row}"), 5, &format!("E{grand_row}*$D$3"), conv_val),
            ));
            converted_total = Some((conv_val * 100.0).round() / 100.0);
            next_row += 1;
        }
    }

    if let Some(note_text) = req.notes.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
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
        use std::io::Write;
        let mut staged_file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_out)
            .map_err(|e| WeSlackError::StorageIo(format!("创建报价单暂存文件失败：{e}")))?;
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
    let dst_path = place_staged_file_atomically_no_clobber(
        &staged_guard.0,
        &canon_export_dir,
        &desired_name,
        &readonly_dirs,
    )?;

    let mut template_used: Option<String> = None;
    if let Some((tpl_path, sha_before, _)) = &template_probe {
        let sha_after = match sha256_file_hex(tpl_path) {
            Ok(sha) => sha,
            Err(e) => {
                let _ = fs::remove_file(&dst_path);
                return Err(e);
            }
        };
        if &sha_after != sha_before {
            let _ = fs::remove_file(&dst_path);
            return Err(WeSlackError::StorageIo(
                "检测到报价模板文件校验不一致，已中止交付并清理导出副本。".to_string(),
            ));
        }
        template_used = Some(tpl_path.to_string_lossy().to_string());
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
        output_bytes: zip_bytes.len() as u64,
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
