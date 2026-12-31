//! 面向零基础小白的「最后一公里」本地交付工具（Track 4）：
//! 1. 原件只读加水印（PNG / JPG / JPEG / WebP / PDF）：严格只读原件，输出仅落入独立导出目录，
//!    并无条件校验原件 SHA-256 前后逐字节一致（fail-closed）；
//! 2. 一键生成带真实公式的 Excel 报价单（.xlsx）：纯 Rust 零外部依赖生成标准 OOXML 压缩包，
//!    含真实可算公式（`=C*D`、`=SUM(...)`、税额、总计、汇率折算），零 `#REF!`，只读参考模板目录绝不改动原件；
//! 3. 安全打开/访达定位导出文件或导出目录（全部外部进程严格使用显式 argv，零 `sh -c`、零模拟按键）。

use crate::agent_acp::{resolve_canonical_safe_path, validate_workspace_write_path};
use crate::error::{Result, WeSlackError};
use crate::storage::HybridStore;
use chrono::Local;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

const SUPPORTED_IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "webp"];
const SUPPORTED_WATERMARK_EXTS: &[&str] = &["png", "jpg", "jpeg", "webp", "pdf"];
const SAFE_OPEN_FILE_EXTS: &[&str] = &[
    "xlsx", "xls", "csv", "pdf", "png", "jpg", "jpeg", "webp", "docx", "doc", "txt", "md", "ics",
];
const ALLOWED_CURRENCIES: &[&str] = &["CNY", "USD", "EUR", "HKD", "GBP", "JPY"];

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

/// 逐块计算文件 SHA-256（十六进制小写），用于原件只读逐字节无损证明。
pub fn sha256_file_hex(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path)
        .map_err(|e| WeSlackError::StorageIo(format!("读取文件失败（{}）：{e}", path.display())))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file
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

fn load_export_policy(store: &HybridStore) -> Result<(Vec<PathBuf>, PathBuf, Option<PathBuf>, Option<f64>)> {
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
            "尚未配置独立导出目录，请先在「设置 → 价格表、报价模板与每日用量守护」中选择导出目录。".to_string(),
        ));
    }
    let export_dir = resolve_canonical_safe_path(Path::new(raw_export), &fallback_base);
    Ok((readonly_dirs, export_dir, template_dir, settings.usd_cny_rate))
}

fn sanitize_filename_segment(raw: &str, max_chars: usize, fallback: &str) -> String {
    let mut out = String::new();
    let mut prev_sep = false;
    for ch in raw.trim().chars() {
        if out.chars().count() >= max_chars {
            break;
        }
        let forbidden = ch.is_control()
            || matches!(
                ch,
                '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0'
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
    let trimmed = out.trim_matches(|c| c == '_' || c == '.' || c == '-').to_string();
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed
    }
}

fn validate_single_filename(raw: &str, required_ext: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(WeSlackError::InvalidInput("输出文件名不能为空".to_string()));
    }
    if trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.contains('\0')
        || trimmed.starts_with('.')
    {
        return Err(WeSlackError::InvalidInput(
            "输出文件名不允许包含路径分隔符或上级目录穿越符号（..），所有生成文件仅保存在导出目录内。".to_string(),
        ));
    }
    let expected_suffix = format!(".{required_ext}");
    let normalized = if trimmed.to_ascii_lowercase().ends_with(&expected_suffix) {
        trimmed.to_string()
    } else {
        format!("{trimmed}{expected_suffix}")
    };
    Ok(normalized)
}

fn allocate_unique_export_path(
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
            format!("{stem}-{attempt}.{ext}")
        };
        let candidate = export_dir.join(&name);
        let validated = validate_workspace_write_path(&candidate, readonly_dirs, export_dir)
            .map_err(WeSlackError::InvalidInput)?;
        if !validated.exists() {
            return Ok(validated);
        }
    }
    Err(WeSlackError::StorageIo(
        "导出目录内同名文件过多，请更换文件名后重试。".to_string(),
    ))
}

fn find_executable(name: &str) -> Option<PathBuf> {
    let extra_dirs = [
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/usr/bin",
        "/bin",
    ];
    if let Ok(path_env) = std::env::var("PATH") {
        for dir in path_env.split(':') {
            if dir.is_empty() {
                continue;
            }
            let cand = Path::new(dir).join(name);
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

fn magick_identify_size(magick_bin: &Path, image_path: &Path) -> Result<(u32, u32)> {
    let first_frame = format!("{}[0]", image_path.to_string_lossy());
    let output = Command::new(magick_bin)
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
) -> Result<String> {
    let (w, h) = magick_identify_size(magick_bin, src)?;
    let hero_pt = compute_hero_font_size(w, h, text);
    let flank_pt = ((hero_pt as f64) * 0.58).round().max(12.0) as u32;
    let halo_alpha = (opacity * 0.45).min(1.0);
    let flank_alpha = opacity * 0.55;
    let ang = format!("{angle:.2}x{angle:.2}");
    let dy = ((h as f64 * 0.17) as u32).max(hero_pt + 12);
    let dx = (w as f64 * 0.06) as u32;

    let size_arg = format!("{w}x{h}");
    let font_arg = font_path.to_string_lossy().to_string();
    let src_arg = src.to_string_lossy().to_string();
    let out_arg = tmp_out.to_string_lossy().to_string();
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
            text,
            "-fill",
            &ink_fill,
            "-annotate",
            &hero_ann,
            text,
            "-pointsize",
            &flank_pt_s,
            "-fill",
            &flank_fill,
            "-annotate",
            &flank_top_ann,
            text,
            "-annotate",
            &flank_bot_ann,
            text,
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
        .args([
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
) -> Result<String> {
    let output = Command::new(python_bin)
        .args([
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
    fn create(prefix: &str) -> Result<Self> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "weslack-{prefix}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir)
            .map_err(|e| WeSlackError::StorageIo(format!("创建临时工作目录失败：{e}")))?;
        Ok(Self(dir))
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
) -> Result<(String, usize)> {
    if let (Some(pdftoppm_bin), Some(magick_bin)) =
        (find_executable("pdftoppm"), find_executable("magick"))
    {
        let work = TempWorkDir::create("wm-pdf")?;
        let prefix = work.0.join("page");
        let render = Command::new(&pdftoppm_bin)
            .args([
                "-png",
                "-r",
                "150",
                &src.to_string_lossy(),
                &prefix.to_string_lossy(),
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

        let mut pages: Vec<PathBuf> = fs::read_dir(&work.0)
            .map_err(|e| WeSlackError::StorageIo(format!("扫描渲染页失败：{e}")))?
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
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

        let mut wm_pages: Vec<PathBuf> = Vec::with_capacity(pages.len());
        for (i, page_png) in pages.iter().enumerate() {
            let wm_png = work.0.join(format!("wm-{:04}.png", i + 1));
            watermark_image_with_magick(
                &magick_bin,
                page_png,
                &wm_png,
                text,
                opacity,
                angle,
                font_path,
            )?;
            wm_pages.push(wm_png);
        }

        let mut combine_args: Vec<String> = wm_pages
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        combine_args.push(tmp_out.to_string_lossy().to_string());
        let combine = Command::new(&magick_bin)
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
                .args([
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
        "当前电脑缺少 PDF 水印绘图组件，请先选择 PNG/JPG 图片或联系管理员补齐本地 PDF 渲染组件。".to_string(),
    ))
}

/// 原件只读加水印（PNG / JPG / JPEG / WebP / PDF）：
/// - 严格校验输出路径仅在 `export_output_dir` 内、绝不触碰原件或只读目录；
/// - 强制校验原件 SHA-256 前后逐字节完全一致且输出确实发生变化（fail-closed）。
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

    let recipient = req
        .recipient_label
        .replace(['\r', '\n'], " ")
        .trim()
        .to_string();
    if recipient.is_empty() {
        return Err(WeSlackError::InvalidInput(
            "请填写发给哪位客户（客户姓名或手机号），以便印在水印里。".to_string(),
        ));
    }

    let watermark_text = req
        .watermark_text
        .as_deref()
        .map(|s| s.replace(['\r', '\n'], " ").trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("仅供 {recipient} 查阅 · 严禁外传"));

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
    let resolved_src = resolve_canonical_safe_path(Path::new(raw_src), &fallback_base);
    if !resolved_src.exists() || !resolved_src.is_file() {
        return Err(WeSlackError::InvalidInput(format!(
            "找不到指定的原件文件，请重新选择：{}",
            raw_src
        )));
    }
    let ext = resolved_src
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
            "无法创建导出目录（{}）：{e}",
            export_dir.display()
        ))
    })?;
    let canon_export_dir = fs::canonicalize(&export_dir).unwrap_or(export_dir);

    let desired_name = if let Some(explicit) = req.output_filename.as_deref() {
        validate_single_filename(explicit, &ext)?
    } else {
        let stem = resolved_src
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("file");
        let safe_stem = sanitize_filename_segment(stem, 40, "file");
        let safe_recipient = sanitize_filename_segment(&recipient, 24, "customer");
        let stamp = Local::now().format("%Y%m%d_%H%M%S");
        format!("{safe_stem}_水印_{safe_recipient}_{stamp}.{ext}")
    };

    let dst_path = allocate_unique_export_path(&canon_export_dir, &desired_name, &readonly_dirs)?;
    if dst_path == resolved_src {
        return Err(WeSlackError::InvalidInput(
            "拒绝覆写原件文件：带水印副本必须另存为新文件。".to_string(),
        ));
    }

    let source_sha256_before = sha256_file_hex(&resolved_src)?;
    let font_path = find_system_font()?;

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_name = format!(".weslack-wm-tmp-{}-{nanos}.{ext}", std::process::id());
    let tmp_out = validate_workspace_write_path(
        &canon_export_dir.join(&tmp_name),
        &readonly_dirs,
        &canon_export_dir,
    )
    .map_err(WeSlackError::InvalidInput)?;

    let render_res: Result<(String, Option<usize>)> = if SUPPORTED_IMAGE_EXTS.contains(&ext.as_str())
    {
        if let Some(magick_bin) = find_executable("magick") {
            watermark_image_with_magick(
                &magick_bin,
                &resolved_src,
                &tmp_out,
                &watermark_text,
                opacity,
                angle,
                &font_path,
            )
            .map(|b| (b, None))
        } else if let Some(py) = find_executable("python3").filter(|p| python_has_module(p, "PIL"))
        {
            watermark_image_with_pil(
                &py,
                &resolved_src,
                &tmp_out,
                &watermark_text,
                opacity,
                angle,
                &font_path,
            )
            .map(|b| (b, None))
        } else {
            Err(WeSlackError::StorageIo(
                "当前电脑未安装本地图片水印组件，暂时无法生成带水印副本。".to_string(),
            ))
        }
    } else {
        watermark_pdf_deliverable(
            &resolved_src,
            &tmp_out,
            &watermark_text,
            opacity,
            angle,
            &font_path,
        )
        .map(|(b, p)| (b, Some(p)))
    };

    let (backend, pages) = match render_res {
        Ok(meta) => meta,
        Err(err) => {
            let _ = fs::remove_file(&tmp_out);
            return Err(err);
        }
    };

    let out_len = fs::metadata(&tmp_out).map(|m| m.len()).unwrap_or(0);
    if out_len == 0 {
        let _ = fs::remove_file(&tmp_out);
        return Err(WeSlackError::StorageIo(
            "生成的水印副本为空文件，已自动中止并清理临时文件。".to_string(),
        ));
    }

    if let Err(e) = fs::rename(&tmp_out, &dst_path) {
        let _ = fs::remove_file(&tmp_out);
        return Err(WeSlackError::StorageIo(format!(
            "保存带水印副本失败：{e}"
        )));
    }

    let source_sha256_after = sha256_file_hex(&resolved_src)?;
    if source_sha256_after != source_sha256_before {
        return Err(WeSlackError::StorageIo(
            "检测到原件完整性校验不一致，已中止交付，请立即核查原件。".to_string(),
        ));
    }

    let output_sha256 = sha256_file_hex(&dst_path)?;
    if output_sha256 == source_sha256_before {
        let _ = fs::remove_file(&dst_path);
        return Err(WeSlackError::StorageIo(
            "导出副本与原件完全相同，水印未生效，已自动中止。".to_string(),
        ));
    }

    let output_bytes = fs::metadata(&dst_path).map(|m| m.len()).unwrap_or(out_len);
    Ok(WatermarkDeliverableReceipt {
        ok: true,
        source_path: resolved_src.to_string_lossy().to_string(),
        output_path: dst_path.to_string_lossy().to_string(),
        export_dir: canon_export_dir.to_string_lossy().to_string(),
        format: ext,
        watermark_text,
        source_sha256_before,
        source_sha256_after,
        original_untouched: true,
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

/// 纯 Rust 标准 PKZIP 2.0（STORE 无压缩，UTF-8 文件名标志 `0x0800`）写入器：
/// ECMA-376 Open Packaging Conventions 原生支持，Excel / Apple Numbers / WPS / LibreOffice 直接零告警打开。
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
        buf.extend_from_slice(&20u16.to_le_bytes()); // version needed 2.0
        buf.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 filename flag
        buf.extend_from_slice(&0u16.to_le_bytes()); // method 0 = STORE
        buf.extend_from_slice(&dos_time.to_le_bytes());
        buf.extend_from_slice(&dos_date.to_le_bytes());
        buf.extend_from_slice(&crc.to_le_bytes());
        buf.extend_from_slice(&size.to_le_bytes());
        buf.extend_from_slice(&size.to_le_bytes());
        buf.extend_from_slice(&name_len.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes()); // extra len
        buf.extend_from_slice(name_bytes);
        buf.extend_from_slice(data);

        // Central Directory File Header
        central_dir.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central_dir.extend_from_slice(&20u16.to_le_bytes()); // version made by
        central_dir.extend_from_slice(&20u16.to_le_bytes()); // version needed
        central_dir.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 flag
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // STORE
        central_dir.extend_from_slice(&dos_time.to_le_bytes());
        central_dir.extend_from_slice(&dos_date.to_le_bytes());
        central_dir.extend_from_slice(&crc.to_le_bytes());
        central_dir.extend_from_slice(&size.to_le_bytes());
        central_dir.extend_from_slice(&size.to_le_bytes());
        central_dir.extend_from_slice(&name_len.to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // extra len
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // comment len
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // disk start
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        central_dir.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        central_dir.extend_from_slice(&local_offset.to_le_bytes());
        central_dir.extend_from_slice(name_bytes);
    }

    let cd_offset = buf.len() as u32;
    let cd_size = central_dir.len() as u32;
    let count = entries.len() as u16;
    buf.extend_from_slice(&central_dir);

    // End of Central Directory Record
    buf.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes()); // disk number
    buf.extend_from_slice(&0u16.to_le_bytes()); // cd start disk
    buf.extend_from_slice(&count.to_le_bytes());
    buf.extend_from_slice(&count.to_le_bytes());
    buf.extend_from_slice(&cd_size.to_le_bytes());
    buf.extend_from_slice(&cd_offset.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes()); // comment len
    buf
}

fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 8);
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out
}

fn xml_inline_str_cell(cell_ref: &str, style_idx: u32, text: &str) -> String {
    let escaped = xml_escape(text);
    let preserve = if escaped.starts_with(' ') || escaped.ends_with(' ') || escaped.contains('\n') {
        r#" xml:space="preserve""#
    } else {
        ""
    };
    format!(r#"<c r="{cell_ref}" s="{style_idx}" t="inlineStr"><is><t{preserve}>{escaped}</t></is></c>"#)
}

fn xml_number_cell(cell_ref: &str, style_idx: u32, val: f64) -> String {
    let clean = if val.is_finite() { val } else { 0.0 };
    format!(r#"<c r="{cell_ref}" s="{style_idx}"><v>{clean:.6}</v></c>"#)
}

fn xml_formula_cell(cell_ref: &str, style_idx: u32, formula: &str, cached_val: f64) -> String {
    let clean = if cached_val.is_finite() { cached_val } else { 0.0 };
    format!(
        r#"<c r="{cell_ref}" s="{style_idx}"><f>{}</f><v>{clean:.6}</v></c>"#,
        xml_escape(formula)
    )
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
/// - 严格零 `#REF!`、所有字符串严格 XML 转义、只写 `export_output_dir`；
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
    let fx_rate = req
        .usd_cny_rate
        .or(saved_fx)
        .filter(|v| v.is_finite() && *v > 0.0);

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
            "无法创建导出目录（{}）：{e}",
            export_dir.display()
        ))
    })?;
    let canon_export_dir = fs::canonicalize(&export_dir).unwrap_or(export_dir);

    let desired_name = if let Some(explicit) = req.output_filename.as_deref() {
        validate_single_filename(explicit, "xlsx")?
    } else {
        let safe_customer = sanitize_filename_segment(&customer_name, 30, "客户");
        let stamp = Local::now().format("%Y%m%d_%H%M%S");
        format!("报价单_{safe_customer}_{currency}_{stamp}.xlsx")
    };
    let dst_path = allocate_unique_export_path(&canon_export_dir, &desired_name, &readonly_dirs)?;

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
        xml_inline_str_cell("A1", 1, &title)
    ));
    // Row 2: Customer + Date
    rows_xml.push_str(&format!(
        r#"<row r="2">{}{}{}{}</row>"#,
        xml_inline_str_cell("A2", 2, "客户名称"),
        xml_inline_str_cell("B2", 3, &customer_name),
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
        xml_inline_str_cell("D4", 3, &source_note),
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
    let mut subtotal = 0.0_f64;
    let mut formula_count: usize = 0;

    for (idx, item) in clean_items.iter().enumerate() {
        let r = first_item_row + idx;
        let line_total = item.qty * item.unit_price;
        subtotal += line_total;
        formula_count += 1;
        rows_xml.push_str(&format!(
            r#"<row r="{r}">{}{}{}{}{}{}</row>"#,
            xml_number_cell(&format!("A{r}"), 4, (idx + 1) as f64),
            xml_inline_str_cell(&format!("B{r}"), 3, &item.name),
            xml_number_cell(&format!("C{r}"), 4, item.qty),
            xml_number_cell(&format!("D{r}"), 5, item.unit_price),
            xml_formula_cell(&format!("E{r}"), 5, &format!("C{r}*D{r}"), line_total),
            xml_inline_str_cell(&format!("F{r}"), 3, item.note.as_deref().unwrap_or("")),
        ));
    }

    let last_item_row = first_item_row + clean_items.len() - 1;
    let sub_row = last_item_row + 1;
    let tax_row = sub_row + 1;
    let grand_row = tax_row + 1;

    let tax_amount = subtotal * tax_decimal;
    let grand_total = subtotal + tax_amount;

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
    let mut converted_currency: Option<String> = None;
    let mut converted_total: Option<f64> = None;

    if let Some(rate) = fx_rate {
        if currency == "CNY" {
            let usd = grand_total / rate;
            formula_count += 1;
            rows_xml.push_str(&format!(
                r#"<row r="{next_row}">{}{}</row>"#,
                xml_inline_str_cell(&format!("D{next_row}"), 2, "折合美元 (USD)"),
                xml_formula_cell(&format!("E{next_row}"), 5, &format!("E{grand_row}/$D$3"), usd),
            ));
            converted_currency = Some("USD".to_string());
            converted_total = Some((usd * 100.0).round() / 100.0);
            next_row += 1;
        } else if currency == "USD" {
            let cny = grand_total * rate;
            formula_count += 1;
            rows_xml.push_str(&format!(
                r#"<row r="{next_row}">{}{}</row>"#,
                xml_inline_str_cell(&format!("D{next_row}"), 2, "折合人民币 (CNY)"),
                xml_formula_cell(&format!("E{next_row}"), 5, &format!("E{grand_row}*$D$3"), cny),
            ));
            converted_currency = Some("CNY".to_string());
            converted_total = Some((cny * 100.0).round() / 100.0);
            next_row += 1;
        }
    }

    if let Some(note_text) = req.notes.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        next_row += 1;
        rows_xml.push_str(&format!(
            r#"<row r="{next_row}">{}{}</row>"#,
            xml_inline_str_cell(&format!("A{next_row}"), 2, "条款说明"),
            xml_inline_str_cell(&format!("B{next_row}"), 3, note_text),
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
    let tmp_out = validate_workspace_write_path(
        &canon_export_dir.join(format!(".weslack-quote-tmp-{}-{nanos}.xlsx", std::process::id())),
        &readonly_dirs,
        &canon_export_dir,
    )
    .map_err(WeSlackError::InvalidInput)?;

    if let Err(e) = fs::write(&tmp_out, &zip_bytes) {
        let _ = fs::remove_file(&tmp_out);
        return Err(WeSlackError::StorageIo(format!("写入报价单文件失败：{e}")));
    }
    if let Err(e) = fs::rename(&tmp_out, &dst_path) {
        let _ = fs::remove_file(&tmp_out);
        return Err(WeSlackError::StorageIo(format!("保存报价单文件失败：{e}")));
    }

    let mut template_used: Option<String> = None;
    if let Some((tpl_path, sha_before, _)) = &template_probe {
        let sha_after = sha256_file_hex(tpl_path)?;
        if &sha_after != sha_before {
            return Err(WeSlackError::StorageIo(
                "检测到报价模板文件校验不一致，已中止交付。".to_string(),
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

fn is_sensitive_open_path(path: &Path) -> bool {
    let lower = path.to_string_lossy().to_ascii_lowercase();
    lower.contains("/.weslack/")
        || lower.contains("/.ssh/")
        || lower.contains("/.gnupg/")
        || lower.contains("/.aws/")
        || lower.ends_with(".db")
        || lower.ends_with(".db-wal")
        || lower.ends_with(".db-shm")
        || lower.ends_with("/config.json")
        || lower.ends_with("/.env")
}

/// 校验并规范化可供访达定位或安全打开的本地路径（严格限定在用户主目录/导出目录/临时目录内且排除敏感/可执行文件）。
pub fn validate_reveal_or_open_path(
    raw_path: &str,
    configured_export_dir: Option<&str>,
    open_file: bool,
) -> Result<PathBuf> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err(WeSlackError::InvalidInput("请指定要打开的本地文件或文件夹路径。".to_string()));
    }
    let fallback_base = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let resolved = resolve_canonical_safe_path(Path::new(trimmed), &fallback_base);
    if is_sensitive_open_path(&resolved) {
        return Err(WeSlackError::InvalidInput(
            "出于安全保护，不允许打开凭据或数据库文件。".to_string(),
        ));
    }

    let allowed_roots: Vec<PathBuf> = {
        let mut roots = Vec::new();
        if let Ok(home) = std::env::var("HOME") {
            if !home.trim().is_empty() {
                roots.push(resolve_canonical_safe_path(Path::new(home.trim()), &fallback_base));
            }
        }
        if let Some(exp) = configured_export_dir.filter(|s| !s.trim().is_empty()) {
            roots.push(resolve_canonical_safe_path(Path::new(exp.trim()), &fallback_base));
        }
        roots.push(resolve_canonical_safe_path(&std::env::temp_dir(), &fallback_base));
        roots
    };

    let within_allowed = allowed_roots
        .iter()
        .any(|root| resolved == *root || resolved.starts_with(root));
    if !within_allowed {
        return Err(WeSlackError::InvalidInput(
            "仅允许在访达中打开当前用户主目录或导出目录内的文件。".to_string(),
        ));
    }

    // 如果用户点击「打开导出目录」且目录尚未创建，自动在安全范围内创建
    if !resolved.exists() {
        let matches_export = configured_export_dir
            .filter(|s| !s.trim().is_empty())
            .map(|exp| resolve_canonical_safe_path(Path::new(exp.trim()), &fallback_base))
            .map(|exp_resolved| resolved == exp_resolved)
            .unwrap_or(false);
        if matches_export {
            fs::create_dir_all(&resolved)
                .map_err(|e| WeSlackError::StorageIo(format!("创建导出目录失败：{e}")))?;
        } else {
            return Err(WeSlackError::InvalidInput(format!(
                "找不到该文件或文件夹，可能已被移动：{}",
                resolved.display()
            )));
        }
    }

    let canon = fs::canonicalize(&resolved).unwrap_or(resolved);
    if open_file && canon.is_file() {
        let ext = canon
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if !SAFE_OPEN_FILE_EXTS.contains(&ext.as_str()) {
            return Err(WeSlackError::InvalidInput(
                "出于安全保护，仅支持直接打开表格、PDF 或图片类交付文件，其他类型请改用「在访达中显示」。".to_string(),
            ));
        }
    }

    Ok(canon)
}

/// RPC 版「在访达中显示 / 打开导出文件或目录」（兼容桌面与本地浏览器预览，测试环境 `WESLACK_NO_OSASCRIPT=1` 静默跳过弹窗）。
pub fn open_export_path(store: &HybridStore, raw_path: &str, open_file: bool) -> Result<Value> {
    let settings = store.load_settings().ok();
    let export_cfg = settings
        .as_ref()
        .map(|s| s.export_output_dir.as_str())
        .filter(|s| !s.trim().is_empty());
    let canon = validate_reveal_or_open_path(raw_path, export_cfg, open_file)?;

    let skip_native = std::env::var("WESLACK_NO_OSASCRIPT")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let mut native_opened = false;

    #[cfg(target_os = "macos")]
    if !skip_native {
        let status = if open_file || canon.is_dir() {
            Command::new("open").arg(&canon).status()
        } else {
            Command::new("open").args(["-R"]).arg(&canon).status()
        };
        if let Ok(st) = status {
            native_opened = st.success();
        }
    }

    Ok(json!({
        "ok": true,
        "path": canon.to_string_lossy().to_string(),
        "open_file": open_file,
        "native_opened": native_opened,
        "hint": if open_file && canon.is_file() {
            "已使用默认应用打开该文件"
        } else if canon.is_dir() {
            "已在访达中打开该文件夹"
        } else {
            "已在访达中选中该文件"
        }
    }))
}
