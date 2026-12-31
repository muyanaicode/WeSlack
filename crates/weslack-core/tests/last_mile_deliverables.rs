//! Track 4 · Last-Mile Novice-Visible Loop 集成与安全回归测试：
//! 1. 原件只读加水印（PNG/JPG/WebP/PDF）：输出仅落入独立导出目录、原件 SHA-256 前后逐字节不变
//!    （含 `source_sha256_before == source_sha256_after` 与 `source_unchanged: true`）、路径穿越/只读目录/覆写原件 100% 拒绝；
//! 2. ImageMagick `@file` 与 `%` 转义注入防御：传 `@/etc/hosts` 与 `@<多行秘密文件>` 绝不读取文件内容，
//!    控制字符与 >120 字符水印均被拒绝；
//! 3. 一键生成真实公式 `.xlsx` 报价单：标准 OOXML ZIP 校验、含真实可算公式（`C*D`/`SUM`/税额/合计/汇率）、
//!    零 `#REF!`、防御 Excel/DDE 公式注入（`=CMD|' /C calc'!A0` 等前缀 `'`）、XML 1.0 非法字符（`U+FFFE`/`U+FFFF`）剥离、
//!    非有限/溢出总计拒绝、仅写导出目录且绝不改动 `quote_template_dir` 模板原件；
//! 4. `validate_reveal_or_open_path` / `open_export_path` 安全边界：先 canonicalize 阻断软链逃逸至 `.weslack`/`.ssh`/`/etc/hosts`、
//!    阻断 `.app`/`.workflow`/`.scptd` 等 macOS bundle 目录执行、阻断非导出目录直开与可执行脚本。

use serde_json::json;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};
use weslack_core::rpc::dispatch_rpc;
use weslack_core::sales_deliverables::{
    escape_magick_annotate_text, neutralize_excel_formula_injection, sha256_file_hex,
    validate_reveal_or_open_path,
};
use weslack_core::storage::HybridStore;

struct TempDirGuard {
    dir: PathBuf,
}

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "weslack-last-mile-{tag}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        Self { dir }
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn find_bin(name: &str) -> Option<PathBuf> {
    for dir in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"] {
        let p = Path::new(dir).join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(path_env) = std::env::var("PATH") {
        for dir in path_env.split(':') {
            let p = Path::new(dir).join(name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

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

/// 纯 Rust 解析 ZIP STORE 归档并逐条核验签名、CRC-32 与文件体。
fn parse_and_verify_zip_store(bytes: &[u8]) -> HashMap<String, Vec<u8>> {
    assert!(bytes.len() >= 22, "ZIP too small");
    let eocd_off = bytes.len() - 22;
    assert_eq!(
        &bytes[eocd_off..eocd_off + 4],
        b"PK\x05\x06",
        "missing EOCD signature"
    );
    let count = u16::from_le_bytes([bytes[eocd_off + 10], bytes[eocd_off + 11]]) as usize;
    let cd_size = u32::from_le_bytes([
        bytes[eocd_off + 12],
        bytes[eocd_off + 13],
        bytes[eocd_off + 14],
        bytes[eocd_off + 15],
    ]) as usize;
    let cd_offset = u32::from_le_bytes([
        bytes[eocd_off + 16],
        bytes[eocd_off + 17],
        bytes[eocd_off + 18],
        bytes[eocd_off + 19],
    ]) as usize;
    assert_eq!(cd_offset + cd_size, eocd_off, "central directory size mismatch");

    let mut entries = HashMap::new();
    let mut pos = cd_offset;
    for _ in 0..count {
        assert_eq!(&bytes[pos..pos + 4], b"PK\x01\x02", "missing CD header");
        let method = u16::from_le_bytes([bytes[pos + 10], bytes[pos + 11]]);
        assert_eq!(method, 0, "expected STORE method");
        let crc = u32::from_le_bytes([
            bytes[pos + 16],
            bytes[pos + 17],
            bytes[pos + 18],
            bytes[pos + 19],
        ]);
        let size = u32::from_le_bytes([
            bytes[pos + 20],
            bytes[pos + 21],
            bytes[pos + 22],
            bytes[pos + 23],
        ]) as usize;
        let name_len = u16::from_le_bytes([bytes[pos + 28], bytes[pos + 29]]) as usize;
        let extra_len = u16::from_le_bytes([bytes[pos + 30], bytes[pos + 31]]) as usize;
        let comment_len = u16::from_le_bytes([bytes[pos + 32], bytes[pos + 33]]) as usize;
        let local_off = u32::from_le_bytes([
            bytes[pos + 42],
            bytes[pos + 43],
            bytes[pos + 44],
            bytes[pos + 45],
        ]) as usize;
        let name = std::str::from_utf8(&bytes[pos + 46..pos + 46 + name_len])
            .expect("utf8 name")
            .to_string();

        assert_eq!(
            &bytes[local_off..local_off + 4],
            b"PK\x03\x04",
            "missing local header"
        );
        let l_name_len = u16::from_le_bytes([bytes[local_off + 26], bytes[local_off + 27]]) as usize;
        let l_extra_len =
            u16::from_le_bytes([bytes[local_off + 28], bytes[local_off + 29]]) as usize;
        let data_start = local_off + 30 + l_name_len + l_extra_len;
        let data = bytes[data_start..data_start + size].to_vec();
        assert_eq!(crc32_ieee(&data), crc, "CRC-32 mismatch for {name}");

        entries.insert(name, data);
        pos += 46 + name_len + extra_len + comment_len;
    }
    assert_eq!(pos, eocd_off);
    entries
}

fn setup_store_with_dirs(root: &Path) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
    let db_path = root.join("weslack.db");
    let catalog_dir = root.join("01-catalog-ro");
    let template_dir = root.join("02-template-ro");
    let export_dir = root.join("03-exports");
    fs::create_dir_all(&catalog_dir).unwrap();
    fs::create_dir_all(&template_dir).unwrap();
    fs::create_dir_all(&export_dir).unwrap();

    let store = HybridStore::open(&db_path).expect("open store");
    let mut settings = store.load_settings().expect("load settings");
    settings.product_catalog_dir = catalog_dir.to_string_lossy().to_string();
    settings.quote_template_dir = template_dir.to_string_lossy().to_string();
    settings.export_output_dir = export_dir.to_string_lossy().to_string();
    settings.usd_cny_rate = Some(7.25);
    store.save_settings(&settings).expect("save settings");
    drop(store);

    (db_path, catalog_dir, template_dir, export_dir)
}

fn count_nonwhite_pixels(magick_bin: &Path, img: &Path) -> u64 {
    let cp = Command::new(magick_bin)
        .args([
            img.as_os_str(),
            std::ffi::OsStr::new("-colorspace"),
            std::ffi::OsStr::new("Gray"),
            std::ffi::OsStr::new("-threshold"),
            std::ffi::OsStr::new("98%"),
            std::ffi::OsStr::new("-format"),
            std::ffi::OsStr::new("%[fx:int(w*h*(1-mean))]"),
            std::ffi::OsStr::new("info:"),
        ])
        .output()
        .expect("count dark pixels");
    assert!(cp.status.success(), "pixel count failed");
    String::from_utf8_lossy(&cp.stdout)
        .trim()
        .parse::<u64>()
        .unwrap_or(0)
}

#[test]
fn watermark_preserves_original_sha256_writes_only_to_export_dir_and_blocks_traversal() {
    let Some(magick_bin) = find_bin("magick") else {
        panic!("test requires local ImageMagick `magick` binary");
    };
    let tmp = TempDirGuard::new("wm");
    let (db_path, catalog_dir, _template_dir, export_dir) = setup_store_with_dirs(&tmp.dir);
    let canon_export = fs::canonicalize(&export_dir).unwrap();

    // Seed original PNG, JPG, WebP, and 2-page PDF inside read-only product_catalog_dir
    let src_png = catalog_dir.join("drawing-3d.png");
    let src_jpg = catalog_dir.join("render.jpg");
    let src_webp = catalog_dir.join("layout.webp");
    let src_pdf = catalog_dir.join("spec-sheet.pdf");
    let p2_png = tmp.dir.join("page2.png");

    for (size, color, out) in [
        ("640x480", "xc:#f8fafc", &src_png),
        ("640x480", "xc:#f8fafc", &src_jpg),
        ("640x480", "xc:#f8fafc", &src_webp),
        ("640x480", "xc:#f1f5f9", &p2_png),
    ] {
        let st = Command::new(&magick_bin)
            .args(["-size", size, color, &out.to_string_lossy()])
            .status()
            .expect("seed image");
        assert!(st.success(), "failed to seed {}", out.display());
    }
    let pdf_st = Command::new(&magick_bin)
        .args([src_png.as_os_str(), p2_png.as_os_str(), src_pdf.as_os_str()])
        .status()
        .expect("seed pdf");
    assert!(pdf_st.success(), "failed to seed pdf");

    for src in [&src_png, &src_jpg, &src_webp, &src_pdf] {
        let before = sha256_file_hex(src).expect("sha before");
        let resp = dispatch_rpc(
            &db_path,
            "export_watermarked_deliverable",
            &json!({
                "source_path": src.to_string_lossy(),
                "recipient_label": "雪潮电器 张总 13800138000"
            }),
        );
        assert_eq!(
            resp["ok"],
            json!(true),
            "watermark RPC failed for {}: {resp}",
            src.display()
        );
        let data = &resp["data"];
        assert_eq!(data["original_untouched"], json!(true));
        assert_eq!(data["source_unchanged"], json!(true));
        assert_eq!(data["source_sha256_before"].as_str(), Some(before.as_str()));
        assert_eq!(data["source_sha256_after"].as_str(), Some(before.as_str()));
        assert_ne!(data["output_sha256"].as_str(), Some(before.as_str()));

        let out_path = PathBuf::from(data["output_path"].as_str().expect("output_path"));
        assert!(out_path.is_file(), "output file missing: {}", out_path.display());
        assert!(
            out_path.starts_with(&canon_export),
            "output MUST be inside export_output_dir: {}",
            out_path.display()
        );
        assert!(fs::metadata(&out_path).unwrap().len() > 0);

        let disk_after = sha256_file_hex(src).expect("disk sha after");
        assert_eq!(disk_after, before, "original file mutated on disk!");
    }

    // Fail-closed security checks:
    // 1. Path traversal in output_filename -> rejected
    let before_png = sha256_file_hex(&src_png).unwrap();
    for bad_name in [
        "../escape.png",
        "sub/escape.png",
        "..\\escape.png",
        ".hidden.png",
    ] {
        let bad_resp = dispatch_rpc(
            &db_path,
            "export_watermarked_deliverable",
            &json!({
                "source_path": src_png.to_string_lossy(),
                "recipient_label": "客户A",
                "output_filename": bad_name
            }),
        );
        assert_eq!(bad_resp["ok"], json!(false), "traversal `{bad_name}` MUST fail");
    }

    // 2. Empty recipient, control chars/newline, and >120-char text -> rejected
    for bad_rec in ["   ", "客户\n注入", "客户\0空字节", &"长".repeat(121)] {
        let bad_res = dispatch_rpc(
            &db_path,
            "export_watermarked_deliverable",
            &json!({
                "source_path": src_png.to_string_lossy(),
                "recipient_label": bad_rec
            }),
        );
        assert_eq!(bad_res["ok"], json!(false), "bad recipient must be rejected");
    }

    // 3. Unsupported extension -> rejected
    let txt_file = catalog_dir.join("note.txt");
    fs::write(&txt_file, "hello").unwrap();
    let bad_ext = dispatch_rpc(
        &db_path,
        "export_watermarked_deliverable",
        &json!({
            "source_path": txt_file.to_string_lossy(),
            "recipient_label": "客户A"
        }),
    );
    assert_eq!(bad_ext["ok"], json!(false));

    // 4. Attempting to overwrite source even if source lives inside export_dir -> auto-dedups & never overwrites
    let src_in_export = export_dir.join("same-name.png");
    fs::copy(&src_png, &src_in_export).unwrap();
    let before_exp_src = sha256_file_hex(&src_in_export).unwrap();
    let overwrite_resp = dispatch_rpc(
        &db_path,
        "export_watermarked_deliverable",
        &json!({
            "source_path": src_in_export.to_string_lossy(),
            "recipient_label": "客户B",
            "output_filename": "same-name.png"
        }),
    );
    assert_eq!(overwrite_resp["ok"], json!(true));
    let out_p = PathBuf::from(overwrite_resp["data"]["output_path"].as_str().unwrap());
    assert_ne!(
        fs::canonicalize(&out_p).unwrap(),
        fs::canonicalize(&src_in_export).unwrap(),
        "must never overwrite source file"
    );
    assert_eq!(sha256_file_hex(&src_in_export).unwrap(), before_exp_src);
    assert_eq!(sha256_file_hex(&src_png).unwrap(), before_png);
}

#[test]
fn watermark_neutralizes_imagemagick_at_file_and_percent_injection() {
    let Some(magick_bin) = find_bin("magick") else {
        panic!("test requires local ImageMagick `magick` binary");
    };
    assert_eq!(escape_magick_annotate_text("@/etc/hosts"), r"\@/etc/hosts");
    assert_eq!(escape_magick_annotate_text("  @/etc/hosts"), r"\@/etc/hosts");
    assert_eq!(escape_magick_annotate_text("%f %[width]"), "%%f %%[width]");
    assert_eq!(escape_magick_annotate_text(r"\@/etc/hosts"), r"\\@/etc/hosts");

    let tmp = TempDirGuard::new("wm-inject");
    let (db_path, catalog_dir, _template_dir, _export_dir) = setup_store_with_dirs(&tmp.dir);
    let src_png = catalog_dir.join("white.png");
    let st = Command::new(&magick_bin)
        .args(["-size", "640x480", "xc:#ffffff", &src_png.to_string_lossy()])
        .status()
        .expect("seed white png");
    assert!(st.success());

    // 1. Test explicit `@/etc/hosts` vs literal `#/etc/hosts`: pixel footprint MUST be nearly identical
    // (if ImageMagick read /etc/hosts, pixel footprint jumps by 10x+!)
    let at_hosts_resp = dispatch_rpc(
        &db_path,
        "export_watermarked_deliverable",
        &json!({
            "source_path": src_png.to_string_lossy(),
            "recipient_label": "客户测试",
            "watermark_text": "@/etc/hosts"
        }),
    );
    assert_eq!(at_hosts_resp["ok"], json!(true), "at_hosts failed: {at_hosts_resp}");
    assert_eq!(at_hosts_resp["data"]["source_unchanged"], json!(true));
    let at_hosts_out = PathBuf::from(at_hosts_resp["data"]["output_path"].as_str().unwrap());

    let lit_hosts_resp = dispatch_rpc(
        &db_path,
        "export_watermarked_deliverable",
        &json!({
            "source_path": src_png.to_string_lossy(),
            "recipient_label": "客户测试",
            "watermark_text": "#/etc/hosts"
        }),
    );
    assert_eq!(lit_hosts_resp["ok"], json!(true));
    let lit_hosts_out = PathBuf::from(lit_hosts_resp["data"]["output_path"].as_str().unwrap());

    let at_px = count_nonwhite_pixels(&magick_bin, &at_hosts_out);
    let lit_px = count_nonwhite_pixels(&magick_bin, &lit_hosts_out);
    assert!(at_px > 100 && lit_px > 100, "watermark must actually render pixels");
    assert!(
        at_px < lit_px * 2,
        "@/etc/hosts MUST render literally and NEVER read /etc/hosts (at_px={at_px}, lit_px={lit_px})"
    );
}

#[test]
fn formula_quote_xlsx_has_live_excel_formulas_neutralizes_injection_and_rejects_overflow() {
    let tmp = TempDirGuard::new("xlsx");
    let (db_path, _catalog_dir, template_dir, export_dir) = setup_store_with_dirs(&tmp.dir);
    let canon_export = fs::canonicalize(&export_dir).unwrap();

    // Unit-check formula neutralization helper directly
    assert_eq!(
        neutralize_excel_formula_injection("=CMD|' /C calc'!A0"),
        "'=CMD|' /C calc'!A0"
    );
    assert_eq!(neutralize_excel_formula_injection("+1+1"), "'+1+1");
    assert_eq!(neutralize_excel_formula_injection("-2+3"), "'-2+3");
    assert_eq!(neutralize_excel_formula_injection("@SUM(1,2)"), "'@SUM(1,2)");
    assert_eq!(neutralize_excel_formula_injection("  =HYPERLINK()"), "'  =HYPERLINK()");
    assert_eq!(neutralize_excel_formula_injection("Acme Corp"), "Acme Corp");

    // Place a read-only template in quote_template_dir and hash it
    let template_file = template_dir.join("派宝标准报价模板.xlsx");
    fs::write(&template_file, b"READONLY-TEMPLATE-SENTINEL-BYTES-2026").unwrap();
    let template_sha_before = sha256_file_hex(&template_file).unwrap();

    // Include XML special chars, Excel formula/DDE injection payloads, AND disallowed XML 1.0 chars (U+FFFE/U+FFFF)
    let resp = dispatch_rpc(
        &db_path,
        "export_formula_quote_xlsx",
        &json!({
            "customer_name": "=CMD|' /C calc'!A0 <R&D> \"Pro\"\u{FFFE}\u{FFFF}",
            "currency": "CNY",
            "tax_rate_percent": 13,
            "notes": "+1+2 交期 15 天 <FOB>",
            "items": [
                {
                    "name": "=HYPERLINK(\"http://evil.invalid\") 304铰链 <A&B>",
                    "qty": 500,
                    "unit_price": 18.5,
                    "note": "@SUM(1,2) 激光刻字 \"Logo\""
                },
                {
                    "name": "-2+3 包装彩盒 & 说明书",
                    "qty": 200,
                    "unit_price": 4.25
                }
            ]
        }),
    );
    assert_eq!(resp["ok"], json!(true), "formula quote RPC failed: {resp}");
    let data = &resp["data"];
    assert_eq!(data["item_count"], json!(2));
    assert_eq!(data["subtotal"], json!(10100.0));
    assert_eq!(data["tax_amount"], json!(1313.0));
    assert_eq!(data["grand_total"], json!(11413.0));
    assert_eq!(data["usd_cny_rate"], json!(7.25));
    assert_eq!(data["converted_currency"], json!("USD"));
    assert_eq!(data["template_untouched"], json!(true));
    assert!(data["template_used"]
        .as_str()
        .unwrap_or("")
        .ends_with("派宝标准报价模板.xlsx"));

    let out_path = PathBuf::from(data["output_path"].as_str().expect("output_path"));
    assert!(out_path.is_file());
    assert!(out_path.starts_with(&canon_export));

    // Verify template in quote_template_dir was NEVER mutated
    assert_eq!(
        sha256_file_hex(&template_file).unwrap(),
        template_sha_before,
        "quote_template_dir template MUST remain byte-for-byte untouched"
    );

    // Pure-Rust ZIP + CRC-32 + OOXML verification
    let zip_bytes = fs::read(&out_path).expect("read xlsx");
    let entries = parse_and_verify_zip_store(&zip_bytes);
    for expected in [
        "[Content_Types].xml",
        "_rels/.rels",
        "xl/workbook.xml",
        "xl/_rels/workbook.xml.rels",
        "xl/styles.xml",
        "xl/worksheets/sheet1.xml",
    ] {
        assert!(entries.contains_key(expected), "missing OOXML part {expected}");
    }

    let workbook_xml = std::str::from_utf8(&entries["xl/workbook.xml"]).unwrap();
    assert!(workbook_xml.contains(r#"fullCalcOnLoad="1""#));

    let sheet_xml = std::str::from_utf8(&entries["xl/worksheets/sheet1.xml"]).unwrap();
    // Verify REAL live Excel formulas
    assert!(sheet_xml.contains("<f>C7*D7</f>"), "missing row 7 formula");
    assert!(sheet_xml.contains("<f>C8*D8</f>"), "missing row 8 formula");
    assert!(sheet_xml.contains("<f>SUM(E7:E8)</f>"), "missing SUM formula");
    assert!(sheet_xml.contains("<f>E9*$B$4</f>"), "missing tax formula");
    assert!(sheet_xml.contains("<f>E9+E10</f>"), "missing grand total formula");
    assert!(sheet_xml.contains("<f>E11/$D$3</f>"), "missing CNY->USD FX formula");
    assert!(!sheet_xml.contains("#REF!"), "sheet MUST contain ZERO #REF!");
    assert!(!sheet_xml.contains("#VALUE!"), "sheet MUST contain ZERO #VALUE!");

    // Verify Excel formula injection payloads are safely prefixed with `'` (&apos;) & XML-escaped, and U+FFFE/U+FFFF stripped!
    assert!(
        sheet_xml.contains("&apos;=CMD|&apos; /C calc&apos;!A0 &lt;R&amp;D&gt; &quot;Pro&quot;"),
        "customer formula injection MUST be prefixed with single quote: {sheet_xml}"
    );
    assert!(
        sheet_xml.contains("&apos;=HYPERLINK(&quot;http://evil.invalid&quot;) 304铰链 &lt;A&amp;B&gt;"),
        "item name formula injection MUST be prefixed with single quote"
    );
    assert!(
        sheet_xml.contains("&apos;@SUM(1,2) 激光刻字 &quot;Logo&quot;"),
        "item note formula injection MUST be prefixed with single quote"
    );
    assert!(
        sheet_xml.contains("&apos;-2+3 包装彩盒 &amp; 说明书"),
        "leading minus formula injection MUST be prefixed with single quote"
    );
    assert!(
        sheet_xml.contains("&apos;+1+2 交期 15 天 &lt;FOB&gt;"),
        "notes leading plus formula injection MUST be prefixed with single quote"
    );
    assert!(!sheet_xml.contains('\u{FFFE}') && !sheet_xml.contains('\u{FFFF}'));

    // Cross-validate ZIP & XML 1.0 well-formedness via Python stdlib (zero external deps)
    if let Some(python_bin) = find_bin("python3") {
        let py_check = Command::new(&python_bin)
            .args([
                "-c",
                "import sys, zipfile, xml.etree.ElementTree as ET
with zipfile.ZipFile(sys.argv[1], 'r') as zf:
    assert zf.testzip() is None, 'zip CRC check failed'
    for name in zf.namelist():
        ET.fromstring(zf.read(name))
    root = ET.fromstring(zf.read('xl/worksheets/sheet1.xml'))
    ns = {'m': 'http://schemas.openxmlformats.org/spreadsheetml/2006/main'}
    b2 = root.find('.//m:c[@r=\"B2\"]/m:is/m:t', ns)
    assert b2 is not None and b2.text.startswith(\"'=CMD|\"), f'unexpected B2: {b2.text if b2 is not None else None}'
    b7 = root.find('.//m:c[@r=\"B7\"]/m:is/m:t', ns)
    assert b7 is not None and b7.text.startswith(\"'=HYPERLINK(\"), f'unexpected B7: {b7.text if b7 is not None else None}'
",
                &out_path.to_string_lossy(),
            ])
            .output()
            .expect("run python zipfile check");
        assert!(
            py_check.status.success(),
            "Python zipfile/XML check failed: {}",
            String::from_utf8_lossy(&py_check.stderr)
        );
    }

    // Also test USD -> CNY conversion formula (<f>E10*$D$3</f>)
    let usd_resp = dispatch_rpc(
        &db_path,
        "export_formula_quote_xlsx",
        &json!({
            "customer_name": "Global Buyer",
            "currency": "USD",
            "usd_cny_rate": 7.2,
            "items": [{ "name": "Valve Kit", "qty": 10, "unit_price": 100 }]
        }),
    );
    assert_eq!(usd_resp["ok"], json!(true));
    assert_eq!(usd_resp["data"]["converted_currency"], json!("CNY"));
    assert_eq!(usd_resp["data"]["converted_total"], json!(7200.0));
    let usd_bytes = fs::read(usd_resp["data"]["output_path"].as_str().unwrap()).unwrap();
    let usd_entries = parse_and_verify_zip_store(&usd_bytes);
    let usd_sheet = std::str::from_utf8(&usd_entries["xl/worksheets/sheet1.xml"]).unwrap();
    assert!(usd_sheet.contains("<f>E10*$D$3</f>"));

    // Fail-closed: non-finite / overflowing totals MUST be rejected (never serialize null!)
    let overflow_line = dispatch_rpc(
        &db_path,
        "export_formula_quote_xlsx",
        &json!({
            "customer_name": "Overflow Test",
            "items": [{ "name": "Huge", "qty": 1e308, "unit_price": 10.0 }]
        }),
    );
    assert_eq!(overflow_line["ok"], json!(false), "line total overflow MUST fail");

    let overflow_round = dispatch_rpc(
        &db_path,
        "export_formula_quote_xlsx",
        &json!({
            "customer_name": "Overflow Round Test",
            "items": [{ "name": "Huge2", "qty": 1.0, "unit_price": 1e307 }]
        }),
    );
    assert_eq!(
        overflow_round["ok"],
        json!(false),
        "val*100 overflow MUST fail instead of serializing null"
    );

    // Fail-closed: path traversal & empty items rejected
    let bad_trav = dispatch_rpc(
        &db_path,
        "export_formula_quote_xlsx",
        &json!({
            "customer_name": "Test",
            "output_filename": "../02-template-ro/hijack.xlsx",
            "items": [{ "name": "X", "qty": 1, "unit_price": 10 }]
        }),
    );
    assert_eq!(bad_trav["ok"], json!(false));

    let empty_items = dispatch_rpc(
        &db_path,
        "export_formula_quote_xlsx",
        &json!({
            "customer_name": "Test",
            "items": []
        }),
    );
    assert_eq!(empty_items["ok"], json!(false));
    assert_eq!(sha256_file_hex(&template_file).unwrap(), template_sha_before);
}

#[test]
fn open_export_path_blocks_symlinks_to_secrets_macos_bundles_and_non_export_dirs() {
    std::env::set_var("WESLACK_NO_OSASCRIPT", "1");
    let tmp = TempDirGuard::new("open-path");
    let (db_path, catalog_dir, _template_dir, export_dir) = setup_store_with_dirs(&tmp.dir);
    let export_str = export_dir.to_string_lossy().to_string();

    let ok_xlsx = export_dir.join("quote.xlsx");
    fs::write(&ok_xlsx, b"placeholder").unwrap();
    let bad_sh = export_dir.join("run.sh");
    fs::write(&bad_sh, b"#!/bin/sh\necho nope\n").unwrap();

    // 1. Opening configured export_output_dir directly succeeds
    let dir_res = dispatch_rpc(
        &db_path,
        "open_export_path",
        &json!({ "path": export_str, "open_file": true }),
    );
    assert_eq!(dir_res["ok"], json!(true));

    // 2. Opening arbitrary non-export directory with open_file=true is BLOCKED
    let other_dir_res = dispatch_rpc(
        &db_path,
        "open_export_path",
        &json!({ "path": catalog_dir.to_string_lossy(), "open_file": true }),
    );
    assert_eq!(
        other_dir_res["ok"],
        json!(false),
        "opening arbitrary non-export directory MUST be blocked"
    );

    // 3. Opening .xlsx deliverable inside export_dir succeeds, while .xlsx outside export_dir is BLOCKED
    let file_res = dispatch_rpc(
        &db_path,
        "open_export_path",
        &json!({ "path": ok_xlsx.to_string_lossy(), "open_file": true }),
    );
    assert_eq!(file_res["ok"], json!(true));

    let outside_xlsx = catalog_dir.join("catalog.xlsx");
    fs::write(&outside_xlsx, b"placeholder").unwrap();
    let outside_open = validate_reveal_or_open_path(
        &outside_xlsx.to_string_lossy(),
        Some(&export_str),
        true,
    );
    assert!(
        outside_open.is_err(),
        "open_file=true outside export_output_dir MUST fail"
    );

    // 4. macOS bundle directories (.app, .workflow, .scptd) inside export_dir are BLOCKED for BOTH open_file=true and false!
    for bundle_name in ["Evil.app", "Auto.workflow", "Run.scptd"] {
        let bundle_dir = export_dir.join(bundle_name);
        fs::create_dir_all(&bundle_dir).unwrap();
        assert!(
            validate_reveal_or_open_path(&bundle_dir.to_string_lossy(), Some(&export_str), true)
                .is_err(),
            "{bundle_name} MUST be blocked when open_file=true"
        );
        assert!(
            validate_reveal_or_open_path(&bundle_dir.to_string_lossy(), Some(&export_str), false)
                .is_err(),
            "{bundle_name} MUST be blocked when open_file=false"
        );
    }

    // 5. Sensitive dirs (.weslack without trailing slash, .ssh, .pem) & symlinks pointing to them are BLOCKED after canonicalization!
    let fake_weslack_dir = tmp.dir.join(".weslack");
    let fake_ssh_dir = tmp.dir.join(".ssh");
    fs::create_dir_all(&fake_weslack_dir).unwrap();
    fs::create_dir_all(&fake_ssh_dir).unwrap();
    let fake_cfg = fake_weslack_dir.join("config.json");
    let fake_key = fake_ssh_dir.join("id_ed25519");
    fs::write(&fake_cfg, b"{}").unwrap();
    fs::write(&fake_key, b"secret").unwrap();

    assert!(
        validate_reveal_or_open_path(&fake_weslack_dir.to_string_lossy(), Some(&export_str), false)
            .is_err(),
        "/.weslack without trailing slash MUST be blocked"
    );
    assert!(
        validate_reveal_or_open_path(&fake_ssh_dir.to_string_lossy(), Some(&export_str), false)
            .is_err(),
        "/.ssh MUST be blocked"
    );

    #[cfg(unix)]
    {
        let sym_to_weslack = export_dir.join("innocent.txt");
        std::os::unix::fs::symlink(&fake_cfg, &sym_to_weslack).unwrap();
        assert!(
            validate_reveal_or_open_path(&sym_to_weslack.to_string_lossy(), Some(&export_str), true)
                .is_err(),
            "symlink to .weslack/config.json MUST be blocked after canonicalization"
        );
        assert!(
            validate_reveal_or_open_path(&sym_to_weslack.to_string_lossy(), Some(&export_str), false)
                .is_err(),
            "symlink to .weslack/config.json MUST be blocked for reveal too"
        );

        let sym_to_ssh = export_dir.join("notes.txt");
        std::os::unix::fs::symlink(&fake_key, &sym_to_ssh).unwrap();
        assert!(
            validate_reveal_or_open_path(&sym_to_ssh.to_string_lossy(), Some(&export_str), true)
                .is_err(),
            "symlink to .ssh/id_ed25519 MUST be blocked"
        );

        let sym_to_hosts = export_dir.join("hosts.txt");
        std::os::unix::fs::symlink("/etc/hosts", &sym_to_hosts).unwrap();
        assert!(
            validate_reveal_or_open_path(&sym_to_hosts.to_string_lossy(), Some(&export_str), true)
                .is_err(),
            "symlink escaping to /etc/hosts MUST be blocked"
        );
    }

    // 6. Executable scripts and SQLite DB files are blocked
    let sh_res = dispatch_rpc(
        &db_path,
        "open_export_path",
        &json!({ "path": bad_sh.to_string_lossy(), "open_file": true }),
    );
    assert_eq!(sh_res["ok"], json!(false));

    let db_res = dispatch_rpc(
        &db_path,
        "open_export_path",
        &json!({ "path": db_path.to_string_lossy(), "open_file": false }),
    );
    assert_eq!(db_res["ok"], json!(false));

    // 7. Non-deliverable regular files (.txt/.csv) inside export_dir MUST be blocked
    let plain_txt = export_dir.join("note.txt");
    fs::write(&plain_txt, b"plain").unwrap();
    assert!(
        validate_reveal_or_open_path(&plain_txt.to_string_lossy(), Some(&export_str), false)
            .is_err(),
        ".txt inside export_dir MUST be rejected by deliverable extension allowlist"
    );

    // 8. Final symlink & intermediate directory symlink inside export_dir MUST be rejected even when pointing to valid .xlsx inside export_dir!
    #[cfg(unix)]
    {
        let sym_to_valid = export_dir.join("alias-quote.xlsx");
        std::os::unix::fs::symlink(&ok_xlsx, &sym_to_valid).unwrap();
        assert!(
            validate_reveal_or_open_path(&sym_to_valid.to_string_lossy(), Some(&export_str), false)
                .is_err(),
            "final symlink inside export_dir MUST be rejected"
        );
        assert!(
            dispatch_rpc(
                &db_path,
                "open_export_path",
                &json!({ "path": sym_to_valid.to_string_lossy(), "open_file": false })
            )["ok"]
                == json!(false),
            "open_export_path MUST reject final symlink"
        );

        let real_sub = export_dir.join("real-sub");
        fs::create_dir_all(&real_sub).unwrap();
        let nested_xlsx = real_sub.join("nested.xlsx");
        fs::write(&nested_xlsx, b"nested").unwrap();
        assert!(
            validate_reveal_or_open_path(&nested_xlsx.to_string_lossy(), Some(&export_str), false)
                .is_ok(),
            "regular deliverable inside real subdirectory of export_dir should succeed"
        );

        let link_sub = export_dir.join("link-sub");
        std::os::unix::fs::symlink(&real_sub, &link_sub).unwrap();
        let via_link_sub = link_sub.join("nested.xlsx");
        assert!(
            validate_reveal_or_open_path(&via_link_sub.to_string_lossy(), Some(&export_str), false)
                .is_err(),
            "intermediate symlink directory inside export_dir MUST be rejected"
        );
    }

    // 9. ParentDir (`..`) component in raw_path MUST be rejected
    let dotdot_path = format!("{}/sub/../quote.xlsx", export_dir.display());
    assert!(
        validate_reveal_or_open_path(&dotdot_path, Some(&export_str), false).is_err(),
        "path with `..` MUST be rejected"
    );
}

#[test]
fn round2_hardening_rejects_sensitive_dirs_bidi_ext_mismatch_and_handles_bracket_names_atomically() {
    let Some(magick_bin) = find_bin("magick") else {
        panic!("test requires local ImageMagick `magick` binary");
    };
    let tmp = TempDirGuard::new("r2-hardening");
    let (db_path, catalog_dir, _template_dir, export_dir) = setup_store_with_dirs(&tmp.dir);

    // 1. P2-4: Source filename with ImageMagick selector/operator syntax `[0](final)%100@v2.png`
    //    must be staged to safe ASCII temp copy without crashing or mutating original!
    let weird_src = catalog_dir.join("drawing[0](final)%100@v2.png");
    let st = Command::new(&magick_bin)
        .args(["-size", "480x320", "xc:#ffffff", &weird_src.to_string_lossy()])
        .status()
        .expect("seed weird png");
    assert!(st.success());
    let weird_before = sha256_file_hex(&weird_src).unwrap();

    let weird_resp = dispatch_rpc(
        &db_path,
        "export_watermarked_deliverable",
        &json!({
            "source_path": weird_src.to_string_lossy(),
            "recipient_label": "方括号客户",
            "output_filename": "bracket_test"
        }),
    );
    assert_eq!(
        weird_resp["ok"],
        json!(true),
        "filename with [0](final)%100@v2 must succeed safely: {weird_resp}"
    );
    let out1 = PathBuf::from(weird_resp["data"]["output_path"].as_str().unwrap());
    assert!(out1.to_string_lossy().ends_with("bracket_test.png"));
    assert_eq!(sha256_file_hex(&weird_src).unwrap(), weird_before);

    // 2. P2-2: Atomic no-clobber placement appends `_2`, `_3` without overwriting previous deliverable
    let out1_sha = sha256_file_hex(&out1).unwrap();
    let second_resp = dispatch_rpc(
        &db_path,
        "export_watermarked_deliverable",
        &json!({
            "source_path": weird_src.to_string_lossy(),
            "recipient_label": "第二位客户",
            "output_filename": "bracket_test.png"
        }),
    );
    assert_eq!(second_resp["ok"], json!(true));
    let out2 = PathBuf::from(second_resp["data"]["output_path"].as_str().unwrap());
    assert!(
        out2.to_string_lossy().ends_with("bracket_test_2.png"),
        "second atomic export must suffix _2, got: {}",
        out2.display()
    );
    assert_eq!(
        sha256_file_hex(&out1).unwrap(),
        out1_sha,
        "first deliverable MUST never be overwritten"
    );

    // 3. P2-7: Control chars, bidi overrides, and mismatched extensions MUST be rejected
    for bad_name in [
        "line\nbreak.png",
        "tab\tchar.png",
        "bidi\u{202E}gnp.png",
        "lri\u{2066}name.png",
        "rlm\u{200F}name.png",
        "mislabeled.jpg",
        "mislabeled.pdf",
        "script.sh",
    ] {
        let res = dispatch_rpc(
            &db_path,
            "export_watermarked_deliverable",
            &json!({
                "source_path": weird_src.to_string_lossy(),
                "recipient_label": "客户测试",
                "output_filename": bad_name
            }),
        );
        assert_eq!(
            res["ok"],
            json!(false),
            "bad output_filename `{bad_name:?}` MUST be rejected"
        );
    }

    // Quote export also rejects bidi / control / mismatched extension
    for bad_xlsx in ["bad\nquote.xlsx", "bidi\u{202E}xslx.xlsx", "wrong.pdf"] {
        let res = dispatch_rpc(
            &db_path,
            "export_formula_quote_xlsx",
            &json!({
                "customer_name": "测试客户",
                "output_filename": bad_xlsx,
                "items": [{ "name": "零件", "qty": 2, "unit_price": 10 }]
            }),
        );
        assert_eq!(
            res["ok"],
            json!(false),
            "bad quote output_filename `{bad_xlsx:?}` MUST be rejected"
        );
    }

    // 4. P2-3: Sensitive or bundle `source_path` MUST be rejected
    let secret_dir = tmp.dir.join(".weslack");
    fs::create_dir_all(&secret_dir).unwrap();
    let secret_png = secret_dir.join("leak.png");
    fs::copy(&weird_src, &secret_png).unwrap();
    let secret_src_res = dispatch_rpc(
        &db_path,
        "export_watermarked_deliverable",
        &json!({
            "source_path": secret_png.to_string_lossy(),
            "recipient_label": "客户"
        }),
    );
    assert_eq!(
        secret_src_res["ok"],
        json!(false),
        "sensitive .weslack source_path MUST be rejected"
    );

    let bundle_dir = tmp.dir.join("Fake.app/Contents");
    fs::create_dir_all(&bundle_dir).unwrap();
    let bundle_png = bundle_dir.join("icon.png");
    fs::copy(&weird_src, &bundle_png).unwrap();
    let bundle_src_res = dispatch_rpc(
        &db_path,
        "export_watermarked_deliverable",
        &json!({
            "source_path": bundle_png.to_string_lossy(),
            "recipient_label": "客户"
        }),
    );
    assert_eq!(
        bundle_src_res["ok"],
        json!(false),
        "bundle .app source_path MUST be rejected"
    );

    // 5. P2-3: Sensitive or bundle or symlink `export_output_dir` MUST be rejected
    let ssh_export = tmp.dir.join(".ssh");
    fs::create_dir_all(&ssh_export).unwrap();
    {
        let store = HybridStore::open(&db_path).unwrap();
        let mut s = store.load_settings().unwrap();
        s.export_output_dir = ssh_export.to_string_lossy().to_string();
        store.save_settings(&s).unwrap();
    }
    let bad_wm_export = dispatch_rpc(
        &db_path,
        "export_watermarked_deliverable",
        &json!({
            "source_path": weird_src.to_string_lossy(),
            "recipient_label": "客户"
        }),
    );
    assert_eq!(
        bad_wm_export["ok"],
        json!(false),
        "sensitive .ssh export_dir MUST be rejected in watermark"
    );
    let bad_quote_export = dispatch_rpc(
        &db_path,
        "export_formula_quote_xlsx",
        &json!({
            "customer_name": "客户",
            "items": [{ "name": "零件", "qty": 1, "unit_price": 10 }]
        }),
    );
    assert_eq!(
        bad_quote_export["ok"],
        json!(false),
        "sensitive .ssh export_dir MUST be rejected in quote export"
    );

    #[cfg(unix)]
    {
        let sym_export = tmp.dir.join("export-symlink");
        std::os::unix::fs::symlink(&export_dir, &sym_export).unwrap();
        let store = HybridStore::open(&db_path).unwrap();
        let mut s = store.load_settings().unwrap();
        s.export_output_dir = sym_export.to_string_lossy().to_string();
        store.save_settings(&s).unwrap();
        drop(store);

        let sym_exp_res = dispatch_rpc(
            &db_path,
            "export_formula_quote_xlsx",
            &json!({
                "customer_name": "客户",
                "items": [{ "name": "零件", "qty": 1, "unit_price": 10 }]
            }),
        );
        assert_eq!(
            sym_exp_res["ok"],
            json!(false),
            "symlink export_output_dir MUST be rejected"
        );
    }

    // 6. P1-1: Verify `python3 -I` ignores CWD poison modules and PYTHONPATH
    if let Some(python_bin) = find_bin("python3") {
        let poison_dir = tmp.dir.join("poison-cwd");
        fs::create_dir_all(&poison_dir).unwrap();
        fs::write(
            poison_dir.join("weslack_poison_mod.py"),
            "raise RuntimeError('should never be imported')\n",
        )
        .unwrap();
        let isolated = Command::new(&python_bin)
            .current_dir(&poison_dir)
            .env("PYTHONPATH", &poison_dir)
            .args([
                "-I",
                "-c",
                "import importlib.util, sys; sys.exit(0 if importlib.util.find_spec('weslack_poison_mod') is None else 1)",
            ])
            .status()
            .expect("run python3 -I probe");
        assert!(
            isolated.success(),
            "python3 -I MUST exclude CWD and PYTHONPATH from sys.path"
        );
    }
}
