//! Track 4 · Last-Mile Novice-Visible Loop 集成测试：
//! 1. 原件只读加水印（PNG/JPG/WebP/PDF）：输出仅落入独立导出目录、原件 SHA-256 逐字节不变、路径穿越/只读目录/覆写原件 100% 拒绝；
//! 2. 一键生成真实公式 `.xlsx` 报价单：标准 OOXML ZIP 校验、含真实可算公式（`C*D` / `SUM` / 税额 / 合计 / 汇率）、零 `#REF!`、
//!    XML 特殊字符严格转义、仅写导出目录且绝不改动 `quote_template_dir` 模板原件；
//! 3. `open_export_path` 安全边界校验（阻断凭据/数据库/可执行脚本，放行导出目录与安全交付物）。

use serde_json::json;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};
use weslack_core::rpc::dispatch_rpc;
use weslack_core::sales_deliverables::sha256_file_hex;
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
    // Locate EOCD at end (no comment)
    let eocd_off = bytes.len() - 22;
    assert_eq!(&bytes[eocd_off..eocd_off + 4], b"PK\x05\x06", "missing EOCD signature");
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

        // Check local header
        assert_eq!(&bytes[local_off..local_off + 4], b"PK\x03\x04", "missing local header");
        let l_name_len = u16::from_le_bytes([bytes[local_off + 26], bytes[local_off + 27]]) as usize;
        let l_extra_len = u16::from_le_bytes([bytes[local_off + 28], bytes[local_off + 29]]) as usize;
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
        assert_eq!(resp["ok"], json!(true), "watermark RPC failed for {}: {resp}", src.display());
        let data = &resp["data"];
        assert_eq!(data["original_untouched"], json!(true));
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

        // Independently verify source file SHA-256 on disk did not change by 1 byte
        let disk_after = sha256_file_hex(src).expect("disk sha after");
        assert_eq!(disk_after, before, "original file mutated on disk!");
    }

    // Fail-closed security checks:
    // 1. Path traversal in output_filename -> rejected
    let before_png = sha256_file_hex(&src_png).unwrap();
    for bad_name in ["../escape.png", "sub/escape.png", "..\\escape.png", ".hidden.png"] {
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

    // 2. Empty recipient -> rejected
    let empty_rec = dispatch_rpc(
        &db_path,
        "export_watermarked_deliverable",
        &json!({
            "source_path": src_png.to_string_lossy(),
            "recipient_label": "   "
        }),
    );
    assert_eq!(empty_rec["ok"], json!(false));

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

    // 4. Attempting to overwrite source even if source lives inside export_dir -> rejected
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
    // allocate_unique_export_path auto-bumps to same-name-1.png and NEVER overwrites same-name.png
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
fn formula_quote_xlsx_has_live_excel_formulas_zero_ref_escaped_xml_and_untouched_template() {
    let tmp = TempDirGuard::new("xlsx");
    let (db_path, _catalog_dir, template_dir, export_dir) = setup_store_with_dirs(&tmp.dir);
    let canon_export = fs::canonicalize(&export_dir).unwrap();

    // Place a read-only template in quote_template_dir and hash it
    let template_file = template_dir.join("派宝标准报价模板.xlsx");
    fs::write(&template_file, b"READONLY-TEMPLATE-SENTINEL-BYTES-2026").unwrap();
    let template_sha_before = sha256_file_hex(&template_file).unwrap();

    let resp = dispatch_rpc(
        &db_path,
        "export_formula_quote_xlsx",
        &json!({
            "customer_name": "Acme <R&D> & \"Pro\" '2026'",
            "currency": "CNY",
            "tax_rate_percent": 13,
            "notes": "交期 15 天 & 含包装 <FOB>",
            "items": [
                {
                    "name": "304 不锈钢铰链 <A&B>",
                    "qty": 500,
                    "unit_price": 18.5,
                    "note": "激光刻字 \"Logo\""
                },
                {
                    "name": "包装彩盒 & 说明书",
                    "qty": 200,
                    "unit_price": 4.25
                }
            ]
        }),
    );
    assert_eq!(resp["ok"], json!(true), "formula quote RPC failed: {resp}");
    let data = &resp["data"];
    assert_eq!(data["item_count"], json!(2));
    assert_eq!(data["subtotal"], json!(10100.0)); // 500*18.5 + 200*4.25 = 9250 + 850 = 10100
    assert_eq!(data["tax_amount"], json!(1313.0)); // 10100 * 0.13 = 1313
    assert_eq!(data["grand_total"], json!(11413.0)); // 10100 + 1313 = 11413
    assert_eq!(data["usd_cny_rate"], json!(7.25)); // auto-pulled from settings!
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

    // Verify strict XML escaping of customer & item names
    assert!(sheet_xml.contains("Acme &lt;R&amp;D&gt; &amp; &quot;Pro&quot; &apos;2026&apos;"));
    assert!(sheet_xml.contains("304 不锈钢铰链 &lt;A&amp;B&gt;"));

    // Cross-validate ZIP & XML well-formedness via Python stdlib (zero external deps)
    if let Some(python_bin) = find_bin("python3") {
        let py_check = Command::new(&python_bin)
            .args([
                "-c",
                "import sys, zipfile, xml.etree.ElementTree as ET
with zipfile.ZipFile(sys.argv[1], 'r') as zf:
    assert zf.testzip() is None, 'zip CRC check failed'
    for name in zf.namelist():
        ET.fromstring(zf.read(name))
    sheet = zf.read('xl/worksheets/sheet1.xml').decode('utf-8')
    assert '<f>C7*D7</f>' in sheet and '<f>SUM(E7:E8)</f>' in sheet and '#REF!' not in sheet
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

    // Fail-closed: path traversal & invalid inputs rejected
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
fn open_export_path_blocks_secrets_and_executables_but_allows_exports() {
    std::env::set_var("WESLACK_NO_OSASCRIPT", "1");
    let tmp = TempDirGuard::new("open-path");
    let (db_path, _catalog_dir, _template_dir, export_dir) = setup_store_with_dirs(&tmp.dir);

    let ok_xlsx = export_dir.join("quote.xlsx");
    fs::write(&ok_xlsx, b"placeholder").unwrap();
    let bad_sh = export_dir.join("run.sh");
    fs::write(&bad_sh, b"#!/bin/sh\necho nope\n").unwrap();

    // Opening export dir succeeds
    let dir_res = dispatch_rpc(
        &db_path,
        "open_export_path",
        &json!({ "path": export_dir.to_string_lossy(), "open_file": true }),
    );
    assert_eq!(dir_res["ok"], json!(true));

    // Opening .xlsx deliverable succeeds
    let file_res = dispatch_rpc(
        &db_path,
        "open_export_path",
        &json!({ "path": ok_xlsx.to_string_lossy(), "open_file": true }),
    );
    assert_eq!(file_res["ok"], json!(true));

    // Opening .sh script directly is blocked
    let sh_res = dispatch_rpc(
        &db_path,
        "open_export_path",
        &json!({ "path": bad_sh.to_string_lossy(), "open_file": true }),
    );
    assert_eq!(sh_res["ok"], json!(false));

    // Opening sqlite db is blocked
    let db_res = dispatch_rpc(
        &db_path,
        "open_export_path",
        &json!({ "path": db_path.to_string_lossy(), "open_file": false }),
    );
    assert_eq!(db_res["ok"], json!(false));
}
