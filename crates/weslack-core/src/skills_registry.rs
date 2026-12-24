//! 本机智能体技能生态只读发现与意图匹配。
//! 扫描标准本机技能目录（`~/.weslack/skills`、`~/.agents/skills`、`~/.claude/skills` 或 `WESLACK_SKILLS_DIRS`），
//! 解析 `SKILL.md` 顶部 YAML 元数据，供分身主控台展示并在派单/对话时精准挂载匹配技能。

use crate::models::AgentSkillSummary;
use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const SKILLS_CACHE_TTL: Duration = Duration::from_secs(60);

fn skills_cache() -> &'static Mutex<Option<(String, Instant, Vec<AgentSkillSummary>)>> {
    static CACHE: OnceLock<Mutex<Option<(String, Instant, Vec<AgentSkillSummary>)>>> =
        OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

pub fn invalidate_skills_cache() {
    if let Ok(mut guard) = skills_cache().lock() {
        *guard = None;
    }
}

fn skill_search_roots() -> Vec<PathBuf> {
    if let Ok(raw) = std::env::var("WESLACK_SKILLS_DIRS") {
        let dirs: Vec<PathBuf> = raw
            .split(':')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .collect();
        if !dirs.is_empty() {
            return dirs;
        }
    }
    let home = std::env::var("HOME").unwrap_or_default();
    if home.is_empty() {
        return Vec::new();
    }
    let base = PathBuf::from(home);
    [
        base.join(".weslack/skills"),
        base.join(".agents/skills"),
        base.join(".claude/skills"),
    ]
    .into_iter()
    .filter(|p| p.is_dir())
    .collect()
}

fn read_prefix(path: &Path, max_bytes: usize) -> Option<String> {
    let mut file = fs::File::open(path).ok()?;
    let mut buf = vec![0u8; max_bytes];
    let n = file.read(&mut buf).ok()?;
    buf.truncate(n);
    Some(String::from_utf8_lossy(&buf).to_string())
}

fn parse_frontmatter(raw: &str) -> (Option<String>, Option<String>) {
    let mut name: Option<String> = None;
    let mut desc: Option<String> = None;
    let mut lines = raw.lines();
    let first = lines.next().map(str::trim).unwrap_or("");
    if first == "---" {
        for line in lines {
            let trimmed = line.trim();
            if trimmed == "---" {
                break;
            }
            if let Some(rest) = trimmed.strip_prefix("name:") {
                let v = rest.trim().trim_matches(|c| c == '"' || c == '\'');
                if !v.is_empty() {
                    name = Some(v.to_string());
                }
            } else if let Some(rest) = trimmed.strip_prefix("description:") {
                let v = rest.trim().trim_matches(|c| c == '"' || c == '\'');
                if !v.is_empty() {
                    desc = Some(v.to_string());
                }
            }
        }
    }
    if desc.is_none() {
        // 回退取首个非空正文行作为简介
        for line in raw.lines() {
            let t = line.trim();
            if !t.is_empty() && !t.starts_with("---") && !t.starts_with('#') {
                desc = Some(t.chars().take(120).collect());
                break;
            }
        }
    }
    (name, desc)
}

fn classify_skill_category(name: &str, desc: &str) -> String {
    let hay = format!("{} {}", name, desc).to_lowercase();
    if [
        "tax", "财税", "报税", "发票", "记账", "账套", "finance", "accounting", "opc-vault",
    ]
    .iter()
    .any(|k| hay.contains(k))
    {
        return "财税与账套".to_string();
    }
    if [
        "contract", "合同", "法务", "docx", "gdocs", "pdf", "文档", "协议",
    ]
    .iter()
    .any(|k| hay.contains(k))
    {
        return "合同与文档".to_string();
    }
    if [
        "calendar", "日程", "会议", "录音", "recording", "reminder", "schedule", "lark",
    ]
    .iter()
    .any(|k| hay.contains(k))
    {
        return "日程与会议".to_string();
    }
    if [
        "site", "seo", "geo", "emdash", "cloudflare", "wrangler", "design", "logo", "frontend",
        "建站", "独立站", "交付", "客户",
    ]
    .iter()
    .any(|k| hay.contains(k))
    {
        return "交付与建站".to_string();
    }
    if [
        "browser", "research", "调研", "检索", "竞对", "monid", "scrape", "audit",
    ]
    .iter()
    .any(|k| hay.contains(k))
    {
        return "调研与浏览器".to_string();
    }
    "通用技能".to_string()
}

/// 只读发现本机已安装的技能摘要（按名称去重，上限 60 条，60s TTL 缓存）。
pub fn discover_local_skills() -> Vec<AgentSkillSummary> {
    let env_key = std::env::var("WESLACK_SKILLS_DIRS").unwrap_or_default();
    if let Ok(guard) = skills_cache().lock() {
        if let Some((cached_key, ts, cached)) = guard.as_ref() {
            if cached_key == &env_key && ts.elapsed() < SKILLS_CACHE_TTL {
                return cached.clone();
            }
        }
    }
    let out = discover_local_skills_uncached();
    if let Ok(mut guard) = skills_cache().lock() {
        *guard = Some((env_key, Instant::now(), out.clone()));
    }
    out
}

fn discover_local_skills_uncached() -> Vec<AgentSkillSummary> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();

    for root in skill_search_roots() {
        let Ok(entries) = fs::read_dir(&root) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for entry_path in paths {
            if out.len() >= 60 {
                break;
            }
            if !entry_path.is_dir() {
                continue;
            }
            let skill_md = entry_path.join("SKILL.md");
            if !skill_md.is_file() {
                continue;
            }
            let dir_name = entry_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if dir_name.is_empty() || dir_name.starts_with('.') {
                continue;
            }
            let raw = read_prefix(&skill_md, 4096).unwrap_or_default();
            let (fm_name, fm_desc) = parse_frontmatter(&raw);
            let name = fm_name.unwrap_or_else(|| dir_name.clone());
            let key = name.to_lowercase();
            if !seen.insert(key) {
                continue;
            }
            let description = fm_desc
                .unwrap_or_else(|| format!("本机技能 {}", name))
                .chars()
                .take(140)
                .collect::<String>();
            let category = classify_skill_category(&name, &description);
            out.push(AgentSkillSummary {
                skill_id: dir_name,
                name,
                category,
                description,
                skill_md_path: skill_md.to_string_lossy().to_string(),
            });
        }
    }
    out
}

/// 按任务/对话文本匹配最相关的本机技能（供智能体提示词精准注入 `SKILL.md` 路径）。
pub fn match_skills_for_text(query: &str, limit: usize) -> Vec<AgentSkillSummary> {
    let skills = discover_local_skills();
    let q = query.trim().to_lowercase();
    if q.is_empty() || skills.is_empty() {
        return Vec::new();
    }
    let tokens: Vec<&str> = q
        .split(|c: char| c.is_whitespace() || matches!(c, '，' | '。' | ',' | '.' | '、' | ':' | '：' | '/' | '-'))
        .filter(|t| t.chars().count() >= 2)
        .collect();

    let domain_hints: &[(&[&str], &str)] = &[
        (&["报税", "申报", "税", "发票", "账套", "财务"], "财税与账套"),
        (&["合同", "协议", "法务", "docx", "word", "pdf", "审阅"], "合同与文档"),
        (&["日程", "会议", "录音", "纪要", "提醒", "腾房"], "日程与会议"),
        (&["官网", "独立站", "seo", "geo", "建站", "页面", "域名", "设计", "交付"], "交付与建站"),
        (&["竞对", "调研", "浏览器", "网页", "搜索", "抓取"], "调研与浏览器"),
    ];
    let mut matched_categories: HashSet<&str> = HashSet::new();
    for (keys, cat) in domain_hints {
        if keys.iter().any(|k| q.contains(k)) {
            matched_categories.insert(cat);
        }
    }

    let mut scored: Vec<(i32, AgentSkillSummary)> = Vec::new();
    for s in skills {
        let mut score = 0i32;
        let hay = format!("{} {} {}", s.name, s.category, s.description).to_lowercase();
        if matched_categories.contains(s.category.as_str()) {
            score += 30;
        }
        if q.contains(&s.name.to_lowercase()) || q.contains(&s.skill_id.to_lowercase()) {
            score += 80;
        }
        for tok in &tokens {
            if hay.contains(tok) {
                score += 12;
            }
        }
        if score >= 24 {
            scored.push((score, s));
        }
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
    scored
        .into_iter()
        .take(limit.clamp(1, 5))
        .map(|(_, s)| s)
        .collect()
}

pub fn format_skills_for_prompt(skills: &[AgentSkillSummary]) -> String {
    if skills.is_empty() {
        return String::new();
    }
    let mut out = String::from("\n## 已匹配的本机技能（优先读取对应 SKILL.md 复用）\n");
    for s in skills {
        out.push_str(&format!(
            "- [{}] {}：{}（说明文件：{}）\n",
            s.category, s.name, s.description, s.skill_md_path
        ));
    }
    out
}
