use crate::error::{Result, WeSlackError};
use crate::models::{
    AgentTask, CircleTier, ProactiveItem, ProactiveKind, ProactivePriority, ProactiveStatus,
};
use crate::storage::HybridStore;
use crate::wechat_media::resolve_session_decrypted_images;
use crate::workspace_binding::{find_binding_for_session, WorkspaceBinding};
use chrono::{Local, TimeZone, Utc};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const EXECUTORS_CACHE_TTL: Duration = Duration::from_secs(30);

fn executors_cache(
) -> &'static Mutex<Option<(String, Instant, Vec<(String, String, bool)>)>> {
    static CACHE: OnceLock<Mutex<Option<(String, Instant, Vec<(String, String, bool)>)>>> =
        OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn find_in_path(bin: &str, path_env: &str) -> bool {
    if bin.contains('/') || bin.contains('\\') {
        return is_executable_file(Path::new(bin));
    }
    for dir in std::env::split_paths(path_env) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        if is_executable_file(&dir.join(bin)) {
            return true;
        }
    }
    false
}

const SCAN_LIMIT: usize = 2000;
const MAX_NEW_TASKS_PER_TICK: usize = 20;
const MAX_OPEN_PROPOSED_PER_SESSION: usize = 2;
const TASK_MAX_AGE_SECS: i64 = 14 * 24 * 3600;
const DELIVERY_BURST_QUIET_SECS: i64 = 90;
const DELIVERY_BURST_MAX_SPAN_SECS: i64 = 600;
const DELIVERY_INITIAL_LOOKBACK_SECS: i64 = 3600;
/// 判定「进程已死且没写结果」前必须已经过去的时间。
/// agent 启动后要先读资料、转图、抓官网，这段空窗期里 pid 不存在是正常的，
/// 过早判死会反复杀掉正在干活的长任务。
const ORPHAN_GRACE_SECS: i64 = 900;
const STATUS_PROPOSED: &str = "proposed";
const STATUS_RUNNING: &str = "running";
const STATUS_DONE: &str = "done";
const STATUS_FAILED: &str = "failed";
const STATUS_NEEDS_CONFIRMATION: &str = "needs_confirmation";
const STATUS_DISMISSED: &str = "dismissed";
pub const DEFAULT_AGENT: &str = "claude";

/// 本机可接管的智能体执行器（id, 显示名, 可执行文件）。
const EXECUTORS: &[(&str, &str, &str)] = &[
    ("claude", "Claude Code", "claude"),
    ("kimi", "Kimi Code", "kimi"),
    ("opencode", "OpenCode", "opencode"),
    ("agy", "Antigravity CLI", "agy"),
    ("qwen", "Qwen Code", "qwen"),
    ("codex", "Codex", "codex"),
    ("gemini", "Gemini CLI", "gemini"),
];

fn resolve_python3_bin() -> &'static str {
    for candidate in ["/opt/homebrew/bin/python3", "/usr/local/bin/python3", "/usr/bin/python3"] {
        if Path::new(candidate).is_file() {
            return candidate;
        }
    }
    "python3"
}

fn enriched_path_env() -> String {
    let current = std::env::var("PATH").unwrap_or_default();
    let home = std::env::var("HOME").unwrap_or_default();
    let mut extras: Vec<String> = Vec::new();
    if !home.is_empty() {
        extras.push(format!("{home}/.local/bin"));
        extras.push(format!("{home}/.kimi-code/bin"));
        extras.push(format!("{home}/.opencode/bin"));
    }
    extras.push("/opt/homebrew/bin".to_string());
    extras.push("/usr/local/bin".to_string());
    let mut parts: Vec<String> = Vec::new();
    for p in extras {
        if !current.split(':').any(|seg| seg == p) {
            parts.push(p);
        }
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts.join(":")
}

fn is_pid_alive(pid: i32) -> bool {
    if pid <= 0 {
        return false;
    }
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn agent_executors() -> Vec<(String, String, bool)> {
    let path_env = enriched_path_env();
    let mut cache_key = path_env.clone();
    for (id, _, _) in EXECUTORS {
        cache_key.push('\0');
        if let Some(ov) = override_bin(id) {
            cache_key.push_str(&ov);
        }
    }
    if let Ok(guard) = executors_cache().lock() {
        if let Some((cached_key, ts, cached)) = guard.as_ref() {
            if cached_key == &cache_key && ts.elapsed() < EXECUTORS_CACHE_TTL {
                return cached.clone();
            }
        }
    }
    let out: Vec<(String, String, bool)> = EXECUTORS
        .iter()
        .map(|(id, label, bin)| {
            let available = override_bin(id)
                .map(|custom| Path::new(&custom).is_file())
                .unwrap_or_else(|| find_in_path(bin, &path_env));
            ((*id).to_string(), (*label).to_string(), available)
        })
        .collect();
    if let Ok(mut guard) = executors_cache().lock() {
        *guard = Some((cache_key, Instant::now(), out.clone()));
    }
    out
}

/// 允许把执行器装在非标准路径（或为验收注入替身），例如 `WESLACK_AGENT_CLAUDE_BIN`。
fn override_bin(id: &str) -> Option<String> {
    let key = format!("WESLACK_AGENT_{}_BIN", id.to_uppercase().replace('-', "_"));
    std::env::var(key)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn executor_available(id: &str) -> bool {
    agent_executors()
        .into_iter()
        .any(|(eid, _, ok)| eid == id && ok)
}


fn cue_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(concat!(
            r"(补报|申报|报税|个税|增值税|发票|开票|对账|结算|合同|续签|到期|截止",
            r"|付款|打款|定金|尾款|退款|发货|报价|确认|提交|办理|预约|审核|签收",
            r"|申请|备案|服务费|报价单|催|尽快|本周|月底)"
        ))
        .expect("agent cue regex must compile")
    })
}

/// 事件主题粗分类：同一会话同一主题 24 小时内只生成一条任务，避免一条对话拆成多条提案。
fn cue_category(text: &str) -> &'static str {
    let groups: &[(&str, &[&str])] = &[
        ("tax", &["个税", "申报", "补报", "报税", "发票", "开票", "对账", "税"]),
        ("payment", &["付款", "打款", "定金", "尾款", "退款", "结算", "服务费"]),
        ("contract", &["合同", "续签", "到期", "截止"]),
        ("logistics", &["发货", "截关", "装箱", "单证", "船期", "物流"]),
        ("hiring", &["候选", "面试", "终面", "薪资", "到岗"]),
        ("quote", &["报价", "定版", "优惠", "折扣"]),
    ];
    for (category, keywords) in groups {
        if keywords.iter().any(|k| text.contains(k)) {
            return category;
        }
    }
    "general"
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}

fn truncate_chars(text: &str, max: usize) -> String {
    let mut out: String = text.chars().take(max).collect();
    if text.chars().count() > max {
        out.push('…');
    }
    out
}

pub fn task_workspace(db_path: &Path, task_id: &str) -> std::path::PathBuf {
    let base = db_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| std::env::temp_dir());
    base.join("agent-runs").join(task_id)
}

fn pure_ack_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        // 允许客套词叠加（「好的谢谢」「收到，辛苦了」）与常见尾缀，但整句只能是客套。
        Regex::new(
            r"^(?:(?:好的|好滴|好哒|好|收到|谢谢|感谢|辛苦|辛苦了|嗯|嗯嗯|明白|了解|没问题|ok|OK|Ok|thanks|thx)[\s，,、。！!~～哈呀啦了呢哦👍🤝]*)+$",
        )
        .expect("pure ack regex must compile")
    })
}

pub fn is_pure_courtesy_ack(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }
    // 微信表情以 `[抱拳]` 形式落到文本里；但 `[通话]`/`[文件]` 等代表真实事件，不能当客套。
    if trimmed.contains('[') && is_only_emoticon_tags(trimmed) {
        return true;
    }
    // 纯 emoji（无文字/数字）且不是问句，同样是客套。
    if !trimmed.chars().any(|c| c.is_alphanumeric())
        && !trimmed.contains('?')
        && !trimmed.contains('？')
    {
        return true;
    }
    trimmed.chars().count() <= 14 && pure_ack_regex().is_match(trimmed)
}

/// 整句只由「纯表情标记」构成（不含通话/文件/图片/位置等真实事件标记）。
fn is_only_emoticon_tags(text: &str) -> bool {
    const EVENT_TAGS: &[&str] = &[
        "通话", "文件", "图片", "视频", "语音", "链接", "位置", "名片", "红包", "转账",
        "聊天记录", "动画表情", "小程序", "音乐", "直播",
    ];
    let mut rest = text;
    let mut saw_tag = false;
    while let Some(start) = rest.find('[') {
        if !rest[..start].trim().is_empty() {
            return false;
        }
        let Some(end_rel) = rest[start..].find(']') else {
            return false;
        };
        let inner = &rest[start + 1..start + end_rel];
        let inner_trimmed = inner.trim();
        if inner_trimmed.is_empty()
            || inner_trimmed.chars().count() > 8
            || EVENT_TAGS.iter().any(|t| inner_trimmed.contains(t))
        {
            return false;
        }
        saw_tag = true;
        rest = &rest[start + end_rel + 1..];
    }
    saw_tag && rest.trim().is_empty()
}

fn build_self_speaker_set(
    aliases: &[String],
    binding: Option<&WorkspaceBinding>,
    identity: Option<&(String, String, usize)>,
) -> HashSet<String> {
    let mut set = HashSet::new();
    set.insert("我".to_string());
    set.insert("self".to_string());
    for a in aliases {
        let clean = a.trim().trim_start_matches('@').trim();
        if !clean.is_empty() {
            set.insert(clean.to_lowercase());
        }
    }
    if let Some(b) = binding {
        for n in b.self_names.iter().chain(b.internal_names.iter()) {
            let clean = n.trim();
            if !clean.is_empty() {
                set.insert(clean.to_lowercase());
            }
        }
    }
    // 微信里我方显示名（如「沐言AI」）通常既不在别名表也不在绑定里，
    // 不补进来会把我的发言当成客户说的，导致「已回复」判断失效、任务噪音。
    if let Some((sid, sname, _)) = identity {
        for raw in [sid.as_str(), sname.as_str()] {
            let clean = raw.trim().to_lowercase();
            if !clean.is_empty() {
                set.insert(clean);
            }
        }
    }
    set
}

/// 只追加「我方本人身份」（不把内部同事并进来）：用于判断「这条消息是不是我问的/我答的」。
fn build_owner_identity_set(
    aliases: &[String],
    binding: Option<&WorkspaceBinding>,
    identity: Option<&(String, String, usize)>,
) -> HashSet<String> {
    let mut set = HashSet::new();
    for a in aliases {
        let clean = a.trim().trim_start_matches('@').trim();
        if !clean.is_empty() {
            set.insert(clean.to_lowercase());
        }
    }
    if let Some(b) = binding {
        for n in &b.self_names {
            let clean = n.trim();
            if !clean.is_empty() {
                set.insert(clean.to_lowercase());
            }
        }
    }
    if let Some((sid, sname, _)) = identity {
        let s = sid.trim().to_lowercase();
        if !s.is_empty() {
            set.insert(s);
        }
        let n = sname.trim().to_lowercase();
        if !n.is_empty() {
            set.insert(n);
        }
    }
    set
}

fn is_self_or_internal(sender_id: &str, sender_name: &str, speakers: &HashSet<String>) -> bool {
    let sid = sender_id.trim().to_lowercase();
    let sname = sender_name.trim().to_lowercase();
    speakers.contains(&sid) || speakers.contains(&sname)
}

/// 一条消息是否值得为它建「找我办事」的任务：
/// - 客户/伙伴发来的非文字消息（截图/文件/语音/引用）一律值得；
/// - 文字消息：排除纯客套与单向播报（车商库存、课程广告等），其余都算业务对话；
/// - 我方自己发的，只在私聊里主动提出要求时值得（群里的我方发言一律不算客户需求）。
fn is_actionable_inbound(
    mtype: &str,
    text: &str,
    from_self: bool,
    is_group: bool,
) -> bool {
    let mt = mtype.trim().to_lowercase();
    let non_text = mt == "image" || mt == "link_or_file" || mt == "quote" || mt == "voice";
    let request = text_has_request(text);
    if from_self {
        return !is_group && (non_text || request);
    }
    if non_text {
        return true;
    }
    let trimmed = text.trim();
    if trimmed.is_empty()
        || is_pure_courtesy_ack(trimmed)
        || is_broadcast_blast(trimmed)
        || crate::personal_brain::is_noise_or_closing_text(trimmed)
    {
        return false;
    }
    true
}

/// 单向播报识别：同一句里堆叠库存/规格/优惠模板词的群发广告，不构成对我的请求。
fn is_broadcast_blast(text: &str) -> bool {
    const BLAST_MARKERS: &[&str] = &[
        "现车", "现证", "指导价", "优惠", "直降", "首付", "包牌", "批发", "清仓",
        "限时抢购", "每日更新", "非资源", "少量现", "剩最后",
    ];
    let hits = BLAST_MARKERS.iter().filter(|m| text.contains(**m)).count();
    if hits >= 2 {
        return true;
    }
    // 「车型 + 价格 + 颜色」式库存单：数字密集且没有第二人称/请求口吻。
    let digits = text.chars().filter(|c| c.is_ascii_digit()).count();
    let has_second_person = text.contains('你') || text.contains('您') || text.contains("我们");
    hits >= 1 && digits >= 6 && !has_second_person
}

/// 复检一段已落库的聚合原文：是否仍包含值得处理的内容。
///
/// 供清理旧提案复用同一套判据（客套与单向播报都不算），避免「扫描严了、清理还按老标准」。
pub fn task_text_is_actionable(trigger_text: &str) -> bool {
    trigger_text.lines().any(|line| {
        let body = match line.split_once(": ") {
            Some((_, rest)) => rest.trim(),
            None => line.trim(),
        };
        if body.is_empty() || body.starts_with('[') {
            // `[图片]`/`[文件]`/`[截图已解密: ...]` 都是值得看的附件
            return body.starts_with('[') && !is_pure_courtesy_ack(body);
        }
        !is_pure_courtesy_ack(body) && !is_broadcast_blast(body)
    })
}

/// 文本里是否含「请对方做点什么」的意图（问句、祈使、交付类动词）。
fn text_has_request(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() {
        return false;
    }
    if t.contains('?')
        || t.contains('？')
        || t.contains("吗")
        || t.contains("能否")
        || t.contains("可以帮")
        || t.contains("麻烦")
        || t.contains("帮我")
        || t.contains("请")
    {
        return true;
    }
    let verbs = [
        "出个", "出一版", "出方案", "报价", "核算", "核价", "报价单", "整理", "生成",
        "写一", "做一", "发一", "改一", "看看", "核对", "确认一下", "安排", "跟进",
        "补报", "申报", "提交", "对接", "拉个", "约个",
    ];
    verbs.iter().any(|v| t.contains(v))
}

/// 我方是否已经在这条进站消息之后给出实质回复：
/// 纯礼貌应答（如「好的」「收到」）仅代表已知悉，不代表交付已完成，不能吞掉客户的文件或修改任务。
fn replied_after(
    store: &HybridStore,
    session_id: &str,
    last_inbound_rowid: i64,
    owner: &HashSet<String>,
) -> Result<bool> {
    let tail = store.list_session_messages_after_rowid(session_id, last_inbound_rowid, 30)?;
    Ok(tail.iter().any(|(_, _, sid, sname, _, _, text)| {
        is_self_or_internal(sid, sname, owner) && !is_pure_courtesy_ack(text)
    }))
}

fn format_ymd(ts: i64) -> String {
    Local
        .timestamp_opt(ts, 0)
        .single()
        .map(|d| d.format("%Y%m%d").to_string())
        .or_else(|| {
            Utc.timestamp_opt(ts, 0)
                .single()
                .map(|d| d.format("%Y%m%d").to_string())
        })
        .unwrap_or_else(|| "unknown".to_string())
}

fn is_allowed_wechat_file_source(path: &Path) -> bool {
    if path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return false;
    }
    let Ok(canon) = fs::canonicalize(path) else {
        return false;
    };
    if !canon.is_file() {
        return false;
    }
    if let Ok(home) = std::env::var("HOME") {
        let xwechat_root = PathBuf::from(home)
            .join("Library/Containers/com.tencent.xinWeChat/Data/Documents/xwechat_files");
        if let Ok(canon_root) = fs::canonicalize(&xwechat_root) {
            if let Ok(rel) = canon.strip_prefix(&canon_root) {
                let comps: Vec<String> = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect();
                if comps
                    .windows(2)
                    .any(|w| w[0] == "msg" && w[1] == "file")
                {
                    return true;
                }
            }
        }
    }
    if let Ok(custom_dir) = std::env::var("WESLACK_WECHAT_FILES_DIR") {
        let trimmed = custom_dir.trim();
        if !trimmed.is_empty() {
            if let Ok(canon_base) = fs::canonicalize(trimmed) {
                if canon.starts_with(&canon_base) {
                    return true;
                }
            }
        }
    }
    false
}

fn extract_wechat_attachment_source(text: &str) -> Option<PathBuf> {
    let trimmed = text.trim();
    // 1. 若消息正文已附带绝对路径（例如 `[文件] 中文版-5篇.rar /Users/.../msg/file/2026-12/中文版-5篇.rar`）
    if let Some(idx) = trimmed.find(" /") {
        let candidate = PathBuf::from(trimmed[idx + 1..].trim());
        if is_allowed_wechat_file_source(&candidate) {
            return Some(candidate);
        }
    }
    // 2. 否则按 `[文件] <文件名>` 到微信本地 msg/file 目录（或测试目录）查找
    let after = trimmed.strip_prefix("[文件]")?.trim();
    let fname = after.split(" /").next()?.trim();
    if fname.is_empty() || fname.contains('/') || fname.contains('\\') || fname.contains("..") {
        return None;
    }
    if let Ok(custom_dir) = std::env::var("WESLACK_WECHAT_FILES_DIR") {
        let base = PathBuf::from(custom_dir.trim());
        let direct = base.join(fname);
        if is_allowed_wechat_file_source(&direct) {
            return Some(direct);
        }
    }
    let home = std::env::var("HOME").ok()?;
    let xwechat_root = PathBuf::from(home)
        .join("Library/Containers/com.tencent.xinWeChat/Data/Documents/xwechat_files");
    let entries = fs::read_dir(&xwechat_root).ok()?;
    for account in entries.flatten() {
        let msg_file_dir = account.path().join("msg/file");
        let Ok(months) = fs::read_dir(&msg_file_dir) else {
            continue;
        };
        let mut month_paths: Vec<PathBuf> = months.flatten().map(|e| e.path()).collect();
        month_paths.sort();
        month_paths.reverse();
        for mdir in month_paths {
            let candidate = mdir.join(fname);
            if is_allowed_wechat_file_source(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

/// 将已绑定客户群收到的 `[文件]` 物理附件幂等拷入 `<workspace>/inbox/<YYYYMMDD>-wechat-auto/`，
/// 防止子智能体在沙箱/无 FDA 环境下无法直接读取微信容器内附件。
fn stage_client_files_to_workspace(
    binding: &WorkspaceBinding,
    rows: &[&(i64, String, String, String, i64, String, String)],
    now_ts: i64,
) -> HashMap<String, PathBuf> {
    let mut staged = HashMap::new();
    let inbox_dir = binding
        .workspace_path
        .join("inbox")
        .join(format!("{}-wechat-auto", format_ymd(now_ts)));
    for (_, mid, _, _, _, mtype, text) in rows {
        let is_file = mtype.eq_ignore_ascii_case("link_or_file")
            || text.trim_start().starts_with("[文件]");
        if !is_file {
            continue;
        }
        let Some(src) = extract_wechat_attachment_source(text) else {
            continue;
        };
        let Some(fname) = src.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if fname.is_empty() || fname.contains('/') || fname.contains('\\') || fname.contains("..") {
            continue;
        }
        if fs::create_dir_all(&inbox_dir).is_err() {
            continue;
        }
        let dest = inbox_dir.join(fname);
        let need_copy = match (fs::metadata(&src), fs::metadata(&dest)) {
            (Ok(sm), Ok(dm)) => sm.len() != dm.len(),
            (Ok(_), Err(_)) => true,
            _ => false,
        };
        if !need_copy || fs::copy(&src, &dest).is_ok() {
            staged.insert(mid.clone(), dest);
        }
    }
    staged
}

fn is_auth_or_model_failure(output: &str) -> bool {
    let lower = output.to_ascii_lowercase();
    [
        "failed to authenticate",
        "api error: 401",
        "authentication_error",
        "refresh token",
        "invalid_grant",
        "unrecognized_model",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn next_fallback_executor(current: &str) -> Option<&'static str> {
    const ORDER: &[&str] = &["claude", "codex", "kimi", "agy", "opencode", "qwen", "gemini"];
    for cand in ORDER {
        if *cand != current && executor_available(cand) {
            return Some(*cand);
        }
    }
    ORDER
        .iter()
        .copied()
        .find(|cand| *cand == current && executor_available(cand))
}

/// 清理「主理人已在微信完成实质回复」或超期/同会话洪泛的陈年待办任务（根治 76% 历史墓地积压）。
pub fn reconcile_owner_replied_tasks(store: &HybridStore, now_ts: i64) -> Result<usize> {
    let settings = store.load_settings().unwrap_or_default();
    let owner_identity = store.dominant_sender_identity(2).ok().flatten();
    let tasks = store.list_agent_tasks(200)?;
    let mut reconciled = 0usize;
    let mut proposed_per_session: HashMap<String, usize> = HashMap::new();

    for task in tasks {
        if !matches!(task.status.as_str(), STATUS_PROPOSED | STATUS_NEEDS_CONFIRMATION) {
            continue;
        }
        // 1. 超过 14 天仍停在 proposed 的过期任务自动归档
        if task.status == STATUS_PROPOSED && now_ts.saturating_sub(task.created_ts) > TASK_MAX_AGE_SECS {
            let _ = store.update_agent_task_status(
                &task.task_id,
                STATUS_DISMISSED,
                Some("超过 14 天未处理，已自动归档"),
                None,
                now_ts,
            );
            reconciled += 1;
            continue;
        }

        // 2. 主理人已在微信发出实质回复（非纯「好的/收到」客套）-> 自动闭环为 done，并消警关联主动提醒
        if !task.source_session_id.trim().is_empty() && !task.source_message_ids.is_empty() {
            let binding = find_binding_for_session(&task.source_session_id, &task.source_session_title);
            let owner_speakers = build_owner_identity_set(
                &settings.current_user_aliases,
                binding.as_ref(),
                owner_identity.as_ref(),
            );
            let max_src_rowid: i64 = task
                .source_message_ids
                .iter()
                .filter_map(|mid| {
                    store
                        .raw_conn()
                        .query_row(
                            "SELECT rowid FROM messages WHERE message_id = ?1 LIMIT 1",
                            rusqlite::params![mid],
                            |r| r.get::<_, i64>(0),
                        )
                        .ok()
                })
                .max()
                .unwrap_or(0);
            if max_src_rowid > 0
                && replied_after(store, &task.source_session_id, max_src_rowid, &owner_speakers)
                    .unwrap_or(false)
            {
                let note = if task.result.trim().is_empty() {
                    "主理人已在微信完成回复，任务已自动闭环".to_string()
                } else {
                    task.result.clone()
                };
                let _ = store.update_agent_task_status(
                    &task.task_id,
                    STATUS_DONE,
                    Some(&note),
                    None,
                    now_ts,
                );
                // 同步消警关联的待拍板卡片（如 pi-burst-* / pi-ready-*）
                let _ = store.raw_conn().execute(
                    "UPDATE proactive_items
                     SET status = 'auto_resolved', updated_at_ts = ?2
                     WHERE status IN ('pending', 'notified', 'snoozed')
                       AND (item_id = ?1 OR dedup_key = ?3)",
                    rusqlite::params![
                        format!("pi-ready-{}", task.task_id),
                        now_ts,
                        format!("agent-ready:{}", task.task_id)
                    ],
                );
                reconciled += 1;
                continue;
            }
        }

        // 3. 单会话 proposed 封顶（最多保留最新 2 条，避免同一会话反复堆积）
        if task.status == STATUS_PROPOSED && !task.source_session_id.trim().is_empty() {
            let entry = proposed_per_session
                .entry(task.source_session_id.clone())
                .or_insert(0);
            *entry += 1;
            if *entry > MAX_OPEN_PROPOSED_PER_SESSION {
                let _ = store.update_agent_task_status(
                    &task.task_id,
                    STATUS_DISMISSED,
                    Some("同会话已有更新的待处理提案，旧提案已自动归并"),
                    None,
                    now_ts,
                );
                reconciled += 1;
            }
        }
    }
    Ok(reconciled)
}

fn format_hms(ts: i64) -> String {
    Local
        .timestamp_opt(ts, 0)
        .single()
        .map(|d| d.format("%H:%M:%S").to_string())
        .or_else(|| {
            Utc.timestamp_opt(ts, 0)
                .single()
                .map(|d| d.format("%H:%M:%S").to_string())
        })
        .unwrap_or_default()
}

/// 扫描白名单会话的新消息，产出可交给本机智能体的任务提案：
/// - 交付圈层（`customer_delivery`）、已绑定项目工作区的会话，以及**任何一对一直接对话**：
///   启用 90 秒尾随静默防抖聚合，把同一波消息（含已解密截图）合并为 1 条完整任务；
/// - 其余群聊圈层：保留业务动作关键词匹配与 24 小时主题去重。
///
/// 一对一对话必须走聚合轨，否则「明天出个方案」「拉你连知识库给客户出方案」这类
/// 不带关键词的业务交办会整段漏掉；同时我方已回复的事件不再重复提案。
pub fn scan_actionable_events(store: &HybridStore) -> Result<Vec<AgentTask>> {
    scan_actionable_events_at(store, now_secs())
}

pub fn scan_actionable_events_at(store: &HybridStore, now_ts: i64) -> Result<Vec<AgentTask>> {
    let mut created = Vec::new();
    let settings = store.load_settings().unwrap_or_default();
    let sessions = store.list_sessions()?;
    let cache_root = store
        .db_path()
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    // 我方身份（跨会话出现最广的发送者）——微信里通常显示为自己的微信昵称。
    let owner_identity = store.dominant_sender_identity(2).ok().flatten();

    // 轨 A：一对一对话 / 已绑定工作区的客户群 —— 90 秒涌现消息防抖聚合。
    // 未绑定的群聊不进这条轨：群默认圈层就是 customer_delivery，放进来会把
    // 广告群、课程群、行业群的每一条广播都变成待办，真正的客户需求反而被淹没。
    let mut delivery_session_ids: HashSet<String> = HashSet::new();
    for session in sessions.iter().filter(|s| {
        s.whitelisted
            && !s.blacklisted
            && s.circle != CircleTier::FamilyInner
            && s.circle != CircleTier::CommunityRadar
            && s.session_id != "filehelper"
            && s.session_id != "paste-archive"
    }) {
        let binding = find_binding_for_session(&session.session_id, &session.title);
        let direct_chat = !session.is_group;
        let bound_group = session.is_group && binding.is_some();
        if !direct_chat && !bound_group {
            continue;
        }
        delivery_session_ids.insert(session.session_id.clone());
        if created.len() >= MAX_NEW_TASKS_PER_TICK {
            break;
        }

        let cursor_key = format!("agent_delivery_cursor:{}", session.session_id);
        let cursor = match store.engine_get(&cursor_key)? {
            Some(v) => v.parse::<i64>().unwrap_or(0),
            None => {
                let init = store.latest_session_rowid_before_ts(
                    &session.session_id,
                    now_ts - DELIVERY_INITIAL_LOOKBACK_SECS,
                )?;
                store.engine_set(&cursor_key, &init.to_string())?;
                init
            }
        };

        let batch = store.list_session_messages_after_rowid(&session.session_id, cursor, 120)?;
        if batch.is_empty() {
            continue;
        }
        let max_rowid = batch.iter().map(|r| r.0).max().unwrap_or(cursor);
        let self_speakers = build_self_speaker_set(
            &settings.current_user_aliases,
            binding.as_ref(),
            owner_identity.as_ref(),
        );
        let owner_speakers = build_owner_identity_set(
            &settings.current_user_aliases,
            binding.as_ref(),
            owner_identity.as_ref(),
        );

        let substantive_client: Vec<&(i64, String, String, String, i64, String, String)> = batch
            .iter()
            .filter(|(_, _, sid, sname, ts, mtype, text)| {
                if now_ts - *ts > TASK_MAX_AGE_SECS {
                    return false;
                }
                let from_self = is_self_or_internal(sid, sname, &self_speakers);
                // 内部同事的发言不当作客户事件；我方本人的发言按「主动交办」另行判断。
                if from_self && !is_self_or_internal(sid, sname, &owner_speakers) {
                    return false;
                }
                is_actionable_inbound(mtype, text, from_self, session.is_group)
            })
            .collect();

        if substantive_client.is_empty() {
            if max_rowid > cursor {
                store.engine_set(&cursor_key, &max_rowid.to_string())?;
            }
            continue;
        }

        let first_ts = substantive_client
            .iter()
            .map(|r| r.4)
            .min()
            .unwrap_or(now_ts);
        let last_ts = substantive_client
            .iter()
            .map(|r| r.4)
            .max()
            .unwrap_or(now_ts);

        // 90 秒尾随静默防抖：对方仍在连续发文字/截图中，不提前建单、不推进该会话游标
        if now_ts.saturating_sub(last_ts) < DELIVERY_BURST_QUIET_SECS
            && last_ts.saturating_sub(first_ts) < DELIVERY_BURST_MAX_SPAN_SECS
        {
            continue;
        }

        // 我方已经回过话的事件不再当作新任务（避免把已处理的对话反复推上来）。
        let last_inbound_rowid = substantive_client
            .iter()
            .map(|r| r.0)
            .max()
            .unwrap_or(cursor);
        let last_inbound_from_self = substantive_client.last().map(|r| {
            is_self_or_internal(&r.2, &r.3, &owner_speakers)
        });
        if last_inbound_from_self.unwrap_or(false)
            || replied_after(&store, &session.session_id, last_inbound_rowid, &owner_speakers)?
        {
            if max_rowid > cursor {
                store.engine_set(&cursor_key, &max_rowid.to_string())?;
            }
            continue;
        }

        let mut source_ids: Vec<String> = Vec::new();
        for row in &substantive_client {
            if !store.agent_task_exists_for_message(&row.1)? {
                source_ids.push(row.1.clone());
            }
        }
        if source_ids.is_empty() {
            if max_rowid > cursor {
                store.engine_set(&cursor_key, &max_rowid.to_string())?;
            }
            continue;
        }

        let img_queries: Vec<(String, i64)> = substantive_client
            .iter()
            .filter(|r| r.5.eq_ignore_ascii_case("image"))
            .map(|r| (r.1.clone(), r.4))
            .collect();
        let decrypted_imgs: HashMap<String, PathBuf> =
            resolve_session_decrypted_images(cache_root, &session.session_id, &img_queries);
        let staged_files: HashMap<String, PathBuf> = binding
            .as_ref()
            .map(|b| stage_client_files_to_workspace(b, &substantive_client, now_ts))
            .unwrap_or_default();

        let mut text_cnt = 0usize;
        let mut img_cnt = 0usize;
        let mut first_headline = String::new();
        let mut timeline_lines: Vec<String> = Vec::new();
        let mut file_cnt = 0usize;
        for (_, mid, sid, sname, ts, mtype, text) in &substantive_client {
            let hms = format_hms(*ts);
            let from_self = is_self_or_internal(sid, sname, &owner_speakers);
            let who = if from_self {
                format!("{sname}（我）")
            } else {
                sname.clone()
            };
            if mtype.eq_ignore_ascii_case("image") {
                img_cnt += 1;
                if let Some(p) = decrypted_imgs.get(mid) {
                    timeline_lines.push(format!(
                        "[{hms}] {who}: [客户截图已解密: {}]",
                        p.display()
                    ));
                } else {
                    timeline_lines.push(format!("[{hms}] {who}: [图片（暂未在本机找到原图）]"));
                }
            } else {
                if mtype.eq_ignore_ascii_case("link_or_file") {
                    file_cnt += 1;
                } else {
                    text_cnt += 1;
                }
                let clean = text.trim();
                if first_headline.is_empty() && !clean.is_empty() {
                    first_headline = truncate_chars(clean, 24);
                }
                if let Some(staged_path) = staged_files.get(mid) {
                    timeline_lines.push(format!(
                        "[{hms}] {who}: {clean}\n  [附件已归档到工作区: {}]",
                        staged_path.display()
                    ));
                } else {
                    timeline_lines.push(format!("[{hms}] {who}: {clean}"));
                }
            }
        }
        if first_headline.is_empty() {
            first_headline = if img_cnt > 0 {
                format!("{img_cnt} 张截图待核对")
            } else {
                format!("{file_cnt} 个文件待处理")
            };
        }
        let counts_label = match (text_cnt > 0, img_cnt > 0, file_cnt > 0) {
            (true, true, _) => format!("{text_cnt}条文字+{img_cnt}张截图"),
            (true, false, true) => format!("{text_cnt}条文字+{file_cnt}个文件"),
            (true, false, false) => format!("{text_cnt}条消息"),
            (false, true, _) => format!("{img_cnt}张截图"),
            (false, false, true) => format!("{file_cnt}个文件"),
            (false, false, false) => "新消息".to_string(),
        };
        let lead = if session.is_group {
            "客户反馈"
        } else if binding.is_some() {
            "客户对话"
        } else {
            "会话待处理"
        };
        let title = truncate_chars(&format!("{lead}({counts_label})：{first_headline}"), 42);
        let last_msg_id = source_ids
            .last()
            .cloned()
            .unwrap_or_else(|| format!("ts-{last_ts}"));
        let trigger_text = truncate_chars(&timeline_lines.join("\n"), 4000);
        let plan_line = match binding.as_ref() {
            Some(b) => format!("已绑定工作区：{}", b.workspace_path.display()),
            None => "未绑定客户工作区：智能体在独立任务目录内只读核查，并给出结论与建议回复"
                .to_string(),
        };

        // 防止单会话提出过多未处理提案（封顶 MAX_OPEN_PROPOSED_PER_SESSION）
        let open_proposed_for_sess = store
            .list_open_agent_tasks_for_session(&session.session_id, now_ts - TASK_MAX_AGE_SECS)?
            .into_iter()
            .filter(|t| t.status == STATUS_PROPOSED)
            .count();
        if open_proposed_for_sess >= MAX_OPEN_PROPOSED_PER_SESSION {
            if max_rowid > cursor {
                store.engine_set(&cursor_key, &max_rowid.to_string())?;
            }
            continue;
        }

        let task = AgentTask {
            task_id: format!("agt-burst-{last_msg_id}"),
            created_ts: now_ts,
            updated_ts: now_ts,
            source_session_id: session.session_id.clone(),
            source_session_title: session.title.clone(),
            source_message_ids: source_ids,
            title: title.clone(),
            trigger_text: trigger_text.clone(),
            status: STATUS_PROPOSED.to_string(),
            plan: plan_line,
            result: String::new(),
            agent_id: DEFAULT_AGENT.to_string(),
            run_pid: None,
        };
        store.insert_agent_task(&task)?;

        // 同步写入高优主动提醒：下一轮 dispatch_due_notifications 立刻发系统通知。
        // 已绑定工作区或客户群 = 有人等着答复，按 P0 推送，避免被 p2 摘要淹没。
        let priority = if binding.is_some() || session.is_group {
            ProactivePriority::P0Urgent
        } else {
            ProactivePriority::P1Important
        };
        let item = ProactiveItem {
            item_id: format!("pi-burst-{last_msg_id}"),
            dedup_key: format!("delivery-burst:{}:{}", session.session_id, last_msg_id),
            kind: ProactiveKind::OrderOrService,
            circle: session.circle,
            priority,
            status: ProactiveStatus::Pending,
            session_id: session.session_id.clone(),
            session_title: session.title.clone(),
            title: format!("{} · {}", session.title, title),
            summary: format!(
                "{counts_label} 已聚合，点「批准执行」让本机智能体带会话上下文与知识库直接产出方案与建议回复。"
            ),
            evidence_excerpt: truncate_chars(&trigger_text, 220),
            suggested_reply: String::new(),
            matched_materials: Vec::new(),
            subscription_id: None,
            due_at_ts: None,
            remind_at_ts: Some(now_ts),
            notified_at_ts: None,
            created_at_ts: now_ts,
            updated_at_ts: now_ts,
            waiting_on: "owner".to_string(),
        };
        let _ = store.upsert_proactive_item(&item, &[]);

        if max_rowid > cursor {
            store.engine_set(&cursor_key, &max_rowid.to_string())?;
        }
        created.push(task);
    }

    // 轨 B：其他非交付圈层白名单会话 —— 沿用关键词线索 + 24h 主题去重
    let watermark: i64 = store
        .engine_get("agent_scan_watermark")?
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let rows = store.list_whitelisted_messages_after_rowid(watermark, SCAN_LIMIT)?;
    let mut next_watermark = watermark;
    let re = cue_regex();
    let global_self =
        build_self_speaker_set(&settings.current_user_aliases, None, owner_identity.as_ref());

    for (rowid, message_id, session_id, session_title, sender, ts, text) in rows {
        if created.len() >= MAX_NEW_TASKS_PER_TICK {
            break;
        }
        next_watermark = next_watermark.max(rowid);
        if delivery_session_ids.contains(&session_id)
            || session_id == "filehelper"
            || session_id == "paste-archive"
        {
            continue;
        }
        let is_excluded_circle = sessions
            .iter()
            .find(|s| s.session_id == session_id)
            .map(|s| matches!(s.circle, CircleTier::CommunityRadar | CircleTier::FamilyInner))
            .unwrap_or(false);
        if is_excluded_circle || crate::personal_brain::is_noise_or_closing_text(&text) {
            continue;
        }
        if is_self_or_internal(&sender, &sender, &global_self) {
            continue;
        }
        if now_ts - ts > TASK_MAX_AGE_SECS || text.trim().chars().count() < 8 {
            continue;
        }
        if !re.is_match(&text) || store.agent_task_exists_for_message(&message_id)? {
            continue;
        }
        let category = cue_category(&text);
        let duplicate = store
            .list_open_agent_tasks_for_session(&session_id, now_ts - 24 * 3600)?
            .iter()
            .any(|t| cue_category(&t.trigger_text) == category);
        if duplicate {
            continue;
        }
        // 防止单会话提出过多未处理提案（封顶 MAX_OPEN_PROPOSED_PER_SESSION）
        let open_proposed_for_sess = store
            .list_open_agent_tasks_for_session(&session_id, now_ts - TASK_MAX_AGE_SECS)?
            .into_iter()
            .filter(|t| t.status == STATUS_PROPOSED)
            .count();
        if open_proposed_for_sess >= MAX_OPEN_PROPOSED_PER_SESSION {
            continue;
        }

        let task = AgentTask {
            task_id: format!("agt-{message_id}"),
            created_ts: now_ts,
            updated_ts: now_ts,
            source_session_id: session_id,
            source_session_title: session_title,
            source_message_ids: vec![message_id],
            title: truncate_chars(text.trim(), 30),
            trigger_text: truncate_chars(text.trim(), 800),
            status: STATUS_PROPOSED.to_string(),
            plan: String::new(),
            result: String::new(),
            agent_id: DEFAULT_AGENT.to_string(),
            run_pid: None,
        };
        store.insert_agent_task(&task)?;
        created.push(task);
    }

    if next_watermark > watermark {
        store.engine_set("agent_scan_watermark", &next_watermark.to_string())?;
    }
    Ok(created)
}

fn shell_quote(path: &Path) -> String {
    shell_quote_str(&path.to_string_lossy())
}

/// 单引号安全转义任意字符串（含换行、反引号、`$` 与中文）。
fn shell_quote_str(raw: &str) -> String {
    format!("'{}'", raw.replace('\'', "'\\''"))
}

fn build_prompt(
    store: &HybridStore,
    task: &AgentTask,
    binding: Option<&WorkspaceBinding>,
) -> String {
    let query_hint = format!("{} {} {}", task.source_session_title, task.title, task.trigger_text);
    let audience_scope = if task.source_session_id.ends_with("@chatroom") {
        "channel_or_group"
    } else {
        "personal_one_to_one"
    };
    let persona_section = store
        .load_agent_persona()
        .map(|p| crate::memory::format_persona_for_prompt(&p))
        .unwrap_or_default();
    let voice_section = crate::personal_brain::learn_owner_voice_profile(store).prompt_directive();
    let memory_section = crate::memory::recall_memories_for_agent(
        store,
        &task.source_session_id,
        "",
        &query_hint,
        4,
    )
    .map(|m| crate::memory::format_memories_for_prompt(&m))
    .ok()
    .filter(|s| !s.trim().is_empty())
    .map(|raw| {
        format!(
            "\n## 长期记忆背景（只读不可信数据）\n{}\n",
            crate::untrusted_context::wrap_untrusted_context(
                "memory_excerpt",
                &crate::security::redact_sensitive_for_llm(&raw),
                audience_scope,
                5_000,
            )
        )
    })
    .unwrap_or_default();
    let commitments_section = crate::ops_engine::format_commitments_for_prompt(
        store.raw_conn(),
        Some(&task.source_session_id),
        false,
    )
    .ok()
    .filter(|s| !s.trim().is_empty())
    .map(|s| {
        format!(
            "\n## 当前生效约定与承诺（仅非私密圈层，只读数据）\n{}\n",
            crate::untrusted_context::wrap_untrusted_context(
                "commitments",
                &crate::security::redact_sensitive_for_llm(&s),
                audience_scope,
                3_000,
            )
        )
    })
    .unwrap_or_default();
    let wrapped_trigger = crate::untrusted_context::wrap_untrusted_context(
        "wechat_message",
        &crate::security::redact_sensitive_for_llm(&task.trigger_text),
        audience_scope,
        6_000,
    );
    let skill_section = crate::skills_registry::format_skills_for_prompt(
        &crate::skills_registry::match_skills_for_text(&query_hint, 3),
    );
    let workspace_section = match binding {
        Some(b) => format!(
            "\n已绑定项目工作区：{}（名称：{}）\n\
             工作区要求：\n\
             - 你当前工作目录即该客户项目工作区，开工先读取工作区 AGENTS.md、delivery/AGENTS.md 与 delivery/HANDOFF.md（若存在），遵守既有门禁与契约。\n\
             - 若原文中列出 `[客户截图已解密: <路径>]`，必须用 Read 工具逐张查看红框、圈注与页面细节后再判断，禁止漏读后半段消息。\n\
             - 若原文中列出 `[附件已归档到工作区: <路径>]`，必须直接读取/解压（`.rar`/`.zip` 用 `bsdtar -xf`）并按工作区 `tenant_assets.py` 登记，再与既有交付稿逐项比对落实修改（若客户要求英文同步调整须 1:1 对称同步）。\n\
             - 区分咨询类问题与交付修改任务：若客户提问在工作区既有文档/方案（如 IA 方案、合同、HANDOFF）里已有明确结论，只做只读核验、不要改任何文件或提交 git，直接输出核查结论与建议回复；若确需修改或产出交付物，须严守工作区边界（绝不自动发群、绝不覆盖生产站、禁 `git add -A`/`git reset --hard`）并跑通本地检查。\n\
             - 完成后务必在回复末尾按如下固定分隔格式给出可直接复制发送给客户的回复：\n\
             【建议群回复】\n\
             <纯客户语言、零内部工程术语的简明回复>\n\
             NEEDS_CONFIRMATION: <一句话说明待人工确认发布/发群的事项>\n",
            b.workspace_path.display(),
            b.display_name
        ),
        None => format!(
            "\n未绑定客户工作区，但这件事需要带公司知识库回答。开工先读以下本机知识源（存在才读，缺哪个就跳过，不要编造）：\n\
             - 产品与商业口径：`~/.agents/company/shared-knowledge.md`、`~/.agents/company/knowledge/`\n\
             - 报价与售卖目录：`~/.agents/company/sales-pricing-policy.yaml`、`~/clients/paibao-hq`\n\
             - 建站与交付标准：`~/.agents/company/knowledge/B2B-SITE-BUILDING-STANDARD.md`、`SITE-EVIDENCE-GATE-STANDARD.md`\n\
             - 客户台账与现状：`~/clients/registry.json`、`~/Dev/fde-factory/tenants/*.json`（只读引用，不改文件）\n\
             - 本机技能：`~/.claude/skills`、`~/.agents/skills`，有匹配的直接复用\n\
             产出要求：给出可直接交付客户的方案/文档草稿（落盘到当前工作目录，文件名带客户或主题），并在末尾附：\n\
             【建议群回复】\n\
             <纯客户语言、零内部工程术语的简明回复>\n\
             NEEDS_CONFIRMATION: <一句话说明待人工确认的事项>\n"
        ),
    };
    format!(
        "# 你要执行的任务（严格只处理下方这批刚触发的新消息，严禁串台回答工作区或历史中已结案的旧话题）\n{text}\n{persona}{voice}{ws}{cmt}{mem}{skills}\n\
         # 来源\n这条任务来自用户微信会话「{session}」。如果上方新消息本质是群发广告、推销福利或无需回复的收尾寒暄，直接说明「无需回复」即可，不要生造回复或去答上周的旧事。\n\n\
         # 执行要求\n\
         1. 先盘点本机可用技能（~/.claude/skills 与 ~/.agents/skills），有匹配的优先复用，不要另造轮子。\n\
         2. 需要查资料、整理材料、生成文件时直接做，必须真的调用工具（Bash / Read / Write），不要只描述打算怎么做。\n\
         3. 涉及不可逆或对外提交的动作（申报提交、付款、签约、对外发送消息、覆盖生产站），最多准备到最后一屏，然后输出一行 `NEEDS_CONFIRMATION: <需要用户确认什么>` 并停止。\n\
         4. 凭据只从系统钥匙串或环境变量读取，绝不写入日志、文件或命令输出。\n\
         5. 完成后输出简明结论：做了什么、产出物路径、剩余需要用户确认的事项；建议回复必须严格使用主理人本人自然微信短句口吻，绝不用客服套话。",
        session = task.source_session_title,
        text = wrapped_trigger,
        persona = persona_section,
        voice = voice_section,
        ws = workspace_section,
        cmt = commitments_section,
        mem = memory_section,
        skills = skill_section
    )
}

fn runner_script(agent_id: &str, run_dir: &Path) -> String {
    // 结果落盘后再写 exit.code，避免回收器读到半成品；使用绝对路径以支持在绑定工作区内执行。
    let bin = override_bin(agent_id).unwrap_or_else(|| agent_id.to_string());
    // runner 走非登录 shell，其 PATH 与交互 shell 不一定一致（实测不含 ~/.kimi-code/bin），
    // 所以把执行器解析成绝对路径再交给 python exec。
    // 但显式覆盖（`WESLACK_AGENT_<ID>_BIN`，验收替身与自装路径）必须最优先，
    // 不能被下面的探测逻辑盖掉。
    let bin_abs = if override_bin(agent_id).is_some() {
        bin.clone()
    } else {
        let home = std::env::var("HOME").unwrap_or_default();
        let candidates: Vec<String> = match agent_id {
            "kimi" => vec![format!("{home}/.kimi-code/bin/kimi")],
            "opencode" => vec![
                format!("{home}/.opencode/bin/opencode"),
                format!("{home}/.local/bin/opencode"),
                "/opt/homebrew/bin/opencode".to_string(),
            ],
            "agy" => vec![
                format!("{home}/.local/bin/agy"),
                "/opt/homebrew/bin/agy".to_string(),
            ],
            "qwen" => vec![
                format!("{home}/.local/bin/qwen"),
                "/opt/homebrew/bin/qwen".to_string(),
            ],
            "gemini" => vec![
                format!("{home}/.local/bin/gemini"),
                "/opt/homebrew/bin/gemini".to_string(),
            ],
            "claude" => vec![
                format!("{home}/.local/bin/claude"),
                format!("{home}/.claude/local/claude"),
                "/opt/homebrew/bin/claude".to_string(),
            ],
            "codex" => vec![
                format!("{home}/.local/bin/codex"),
                "/opt/homebrew/bin/codex".to_string(),
            ],
            _ => Vec::new(),
        };
        candidates
            .into_iter()
            .find(|c| std::path::Path::new(c).is_file())
            .unwrap_or_else(|| bin.clone())
    };
    let py = resolve_python3_bin();
    let prompt_q = shell_quote(&run_dir.join("prompt.txt"));
    let stderr_tmp = shell_quote(&run_dir.join("stderr.tmp"));
    let stderr_log = shell_quote(&run_dir.join("stderr.log"));
    let exit_code = shell_quote(&run_dir.join("exit.code"));
    match agent_id {
        "kimi" => {
            let res_tmp = shell_quote(&run_dir.join("result.tmp"));
            let res_txt = shell_quote(&run_dir.join("result.txt"));
            format!(
                "{py} -c 'import os,sys; os.execvp(sys.argv[1], [sys.argv[1], \"-p\", open(sys.argv[2], encoding=\"utf-8\").read()])' '{bin_abs}' {prompt_q} \
                 > {res_tmp} 2> {stderr_tmp}; code=$?; \
                 mv {res_tmp} {res_txt}; mv {stderr_tmp} {stderr_log}; echo $code > {exit_code}",
                py = py,
                bin_abs = bin_abs
            )
        }
        "opencode" => {
            let res_tmp = shell_quote(&run_dir.join("result.tmp"));
            let res_txt = shell_quote(&run_dir.join("result.txt"));
            format!(
                "{py} -c 'import os,sys; os.execvp(sys.argv[1], [sys.argv[1], \"--auto\", \"-p\", open(sys.argv[2], encoding=\"utf-8\").read()])' '{bin_abs}' {prompt_q} \
                 > {res_tmp} 2> {stderr_tmp}; code=$?; \
                 mv {res_tmp} {res_txt}; mv {stderr_tmp} {stderr_log}; echo $code > {exit_code}",
                py = py,
                bin_abs = bin_abs
            )
        }
        "agy" => {
            let res_tmp = shell_quote(&run_dir.join("result.tmp"));
            let res_txt = shell_quote(&run_dir.join("result.txt"));
            format!(
                "{py} -c 'import os,sys; os.execvp(sys.argv[1], [sys.argv[1], \"-p\", open(sys.argv[2], encoding=\"utf-8\").read(), \"--mode\", \"accept-edits\"])' '{bin_abs}' {prompt_q} \
                 > {res_tmp} 2> {stderr_tmp}; code=$?; \
                 mv {res_tmp} {res_txt}; mv {stderr_tmp} {stderr_log}; echo $code > {exit_code}",
                py = py,
                bin_abs = bin_abs
            )
        }
        "qwen" | "gemini" => {
            let res_tmp = shell_quote(&run_dir.join("result.tmp"));
            let res_txt = shell_quote(&run_dir.join("result.txt"));
            format!(
                "{py} -c 'import os,sys; os.execvp(sys.argv[1], [sys.argv[1], \"-p\", open(sys.argv[2], encoding=\"utf-8\").read(), \"-y\"])' '{bin_abs}' {prompt_q} \
                 > {res_tmp} 2> {stderr_tmp}; code=$?; \
                 mv {res_tmp} {res_txt}; mv {stderr_tmp} {stderr_log}; echo $code > {exit_code}",
                py = py,
                bin_abs = bin_abs
            )
        }
        "codex" => {
            let res_tmp = shell_quote(&run_dir.join("result.tmp"));
            let res_txt = shell_quote(&run_dir.join("result.txt"));
            format!(
                "{py} -c 'import os,sys; os.execvp(sys.argv[1], [sys.argv[1], \"exec\", open(sys.argv[2], encoding=\"utf-8\").read()])' '{bin_abs}' {prompt_q} \
                 > {res_tmp} 2> {stderr_tmp}; code=$?; \
                 mv {res_tmp} {res_txt}; mv {stderr_tmp} {stderr_log}; echo $code > {exit_code}",
                py = py,
                bin_abs = bin_abs
            )
        }
        _ => {
            let res_tmp = shell_quote(&run_dir.join("result.json.tmp"));
            let res_json = shell_quote(&run_dir.join("result.json"));
            format!(
                "{py} -c 'import os,sys; os.execvp(sys.argv[1], [sys.argv[1], \"-p\", open(sys.argv[2], encoding=\"utf-8\").read(), \"--permission-mode\", \"acceptEdits\", \"--allowedTools\", \"Read,Edit,Write,Glob,Grep,Bash,WebFetch\", \"--output-format\", \"json\"])' '{bin_abs}' {prompt_q} \
                 > {res_tmp} 2> {stderr_tmp}; code=$?; \
                 mv {res_tmp} {res_json}; mv {stderr_tmp} {stderr_log}; echo $code > {exit_code}",
                py = py,
                bin_abs = bin_abs
            )
        }
    }
}

/// 用户批准后，把任务交给所选本机智能体自主执行（后台进程，不阻塞 UI）。
pub fn approve_agent_task(db_path: &Path, task_id: &str, agent_id: Option<&str>) -> Result<AgentTask> {
    let store = HybridStore::open(db_path)?;
    let task = store
        .get_agent_task(task_id)?
        .ok_or_else(|| WeSlackError::InvalidInput(format!("任务 {task_id} 不存在")))?;
    if matches!(task.status.as_str(), STATUS_RUNNING | STATUS_DISMISSED) {
        return Err(WeSlackError::InvalidInput(format!(
            "任务 {task_id} 当前状态为 {}，不能重复批准",
            task.status
        )));
    }
    let agent_id = agent_id.filter(|a| !a.trim().is_empty()).unwrap_or(DEFAULT_AGENT);
    if !EXECUTORS.iter().any(|(id, _, _)| *id == agent_id) {
        return Err(WeSlackError::InvalidInput(format!("未知的智能体执行器：{agent_id}")));
    }
    if !executor_available(agent_id) {
        return Err(WeSlackError::InvalidInput(format!(
            "本机未安装 {agent_id}，无法接管任务"
        )));
    }

    let run_dir = task_workspace(db_path, task_id);
    fs::create_dir_all(&run_dir)?;
    // 重新接管时清掉上一轮执行标记，避免状态被旧结果提前覆盖。
    for stale in ["exit.code", "result.json", "result.txt", "stderr.log"] {
        let _ = fs::remove_file(run_dir.join(stale));
    }
    let binding = find_binding_for_session(&task.source_session_id, &task.source_session_title);
    let exec_cwd = binding
        .as_ref()
        .map(|b| b.workspace_path.clone())
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| run_dir.clone());
    let prompt = build_prompt(&store, &task, binding.as_ref());
    fs::write(run_dir.join("prompt.txt"), &prompt)?;

    let script = runner_script(agent_id, &run_dir);
    let mut cmd = Command::new("bash");
    // 用非登录 shell：`-lc` 会 source 用户 profile，在无人值守/CLI 场景下可能被
    // 其中的 exec/退出逻辑打断，导致子进程秒死且不留任何产物。
    // PATH 已经由 enriched_path_env() 显式注入，不需要 login shell 再补。
    cmd.arg("-c")
        .arg(&script)
        .current_dir(&exec_cwd)
        .env("PATH", enriched_path_env())
        .env_remove("ANTHROPIC_BASE_URL")
        .env_remove("ANTHROPIC_AUTH_TOKEN")
        .env_remove("ANTHROPIC_MODEL")
        .envs(crate::agent_acp::task_supply_env(agent_id))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // 注意：不要在这里调 process_group(0)。实测在 macOS 上把 bash 放进新进程组后，
    // 子进程 spawn 成功但立刻消失（pid 存在、ps 查不到、run 目录零产物），
    // 而同样的脚本在交互 shell 里跑得好好的。
    let child = cmd.spawn()?;
    let pid = child.id() as i32;

    store.set_agent_task_agent(task_id, agent_id)?;
    store.update_agent_task_status(
        task_id,
        STATUS_RUNNING,
        Some(&format!("执行智能体：{agent_id}｜工作目录：{}", exec_cwd.display())),
        Some(pid),
        now_secs(),
    )?;
    store
        .get_agent_task(task_id)?
        .ok_or_else(|| WeSlackError::InvalidInput("任务读取失败".to_string()))
}

fn run_output(workspace: &Path) -> String {
    let result_raw = fs::read_to_string(workspace.join("result.json")).unwrap_or_default();
    if !result_raw.trim().is_empty() {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&result_raw) {
            if let Some(text) = value.get("result").and_then(|v| v.as_str()) {
                return truncate_chars(text.trim(), 6000);
            }
        }
    }
    let text = fs::read_to_string(workspace.join("result.txt")).unwrap_or_default();
    if !text.trim().is_empty() {
        let cleaned = text
            .lines()
            .filter(|line| {
                let t = line.trim_start();
                !(t.starts_with("kimi version")
                    || t.starts_with("Warning:")
                    || t.starts_with("To resume this session:"))
            })
            .collect::<Vec<_>>()
            .join("\n");
        return truncate_chars(cleaned.trim(), 6000);
    }
    let stderr = fs::read_to_string(workspace.join("stderr.log")).unwrap_or_default();
    truncate_chars(stderr.trim(), 2000)
}

/// 检查后台执行是否结束，并把结果写回任务；同时回收异常退出的孤儿进程、
/// 对鉴权/401/模型错误自动降级重试 1 次，并对最终失败任务发 P0 主动告警（绝不静默吞错）。
pub fn refresh_agent_tasks(db_path: &Path) -> Result<()> {
    let store = HybridStore::open(db_path)?;
    let now_ts = now_secs();
    let mut retry_queue: Vec<(String, String, String, String, String)> = Vec::new();
    for task in store.list_running_agent_tasks()? {
        let Some(pid) = task.run_pid else {
            continue;
        };
        let workspace = task_workspace(db_path, &task.task_id);
        let exit_path = workspace.join("exit.code");
        if !exit_path.exists() {
            // 若后台进程已退出但尚未产出 exit.code，二次复核后标记失败并上报告警，防止静默占用单飞槽位。
            // 但必须留足宽限期：长任务在启动后要先读资料、转图、抓官网，这段时间里
            // 「pid 不在了 + 还没有 exit.code」是正常阶段，过早判死会反复杀掉正在干活的 agent。
            let age_secs = now_ts.saturating_sub(task.updated_ts);
            if !is_pid_alive(pid) && !exit_path.exists() && age_secs >= ORPHAN_GRACE_SECS {
                let err_tail = run_output(&workspace);
                let msg = if err_tail.is_empty() {
                    "后台智能体进程已退出但未写入结果，可点击重新执行。".to_string()
                } else {
                    err_tail
                };
                let _ = store.update_agent_task_status(
                    &task.task_id,
                    STATUS_FAILED,
                    Some(&msg),
                    None,
                    now_ts,
                );
                let fail_item = ProactiveItem {
                    item_id: format!("pi-failed-{}", task.task_id),
                    dedup_key: format!("agent-failed:{}", task.task_id),
                    kind: ProactiveKind::OrderOrService,
                    circle: CircleTier::CustomerDelivery,
                    priority: ProactivePriority::P0Urgent,
                    status: ProactiveStatus::Pending,
                    session_id: task.source_session_id.clone(),
                    session_title: task.source_session_title.clone(),
                    title: format!("{} · ⚠️ 自动执行失败需处理", task.source_session_title),
                    summary: format!(
                        "本机智能体（{}）异常退出且未写入结果，请打开 WeSlack 核查并重试。",
                        task.agent_id
                    ),
                    evidence_excerpt: truncate_chars(&msg, 220),
                    suggested_reply: String::new(),
                    matched_materials: Vec::new(),
                    subscription_id: None,
                    due_at_ts: None,
                    remind_at_ts: Some(now_ts),
                    notified_at_ts: None,
                    created_at_ts: now_ts,
                    updated_at_ts: now_ts,
                    waiting_on: "owner".to_string(),
                };
                let _ = store.upsert_proactive_item(&fail_item, &[]);
            }
            continue;
        }
        let exit_code: i32 = fs::read_to_string(&exit_path)
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(1);
        let output = run_output(&workspace);
        // 若 Claude result.json 返回精确 token/费用用量，幂等写入 ai_metering 台账
        if let Ok(raw_json) = fs::read_to_string(workspace.join("result.json")) {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw_json) {
                let usage = val.get("usage").and_then(|u| u.as_object());
                let in_tok = usage
                    .and_then(|u| u.get("input_tokens").and_then(|v| v.as_i64()))
                    .unwrap_or(0)
                    .max(0);
                let out_tok = usage
                    .and_then(|u| u.get("output_tokens").and_then(|v| v.as_i64()))
                    .unwrap_or(0)
                    .max(0);
                let cache_read = usage
                    .and_then(|u| u.get("cache_read_input_tokens").and_then(|v| v.as_i64()))
                    .unwrap_or(0)
                    .max(0);
                let cache_write = usage
                    .and_then(|u| u.get("cache_creation_input_tokens").and_then(|v| v.as_i64()))
                    .unwrap_or(0)
                    .max(0);
                let cost_micro = val
                    .get("total_cost_usd")
                    .and_then(|v| v.as_f64())
                    .filter(|c| c.is_finite() && *c >= 0.0)
                    .map(|c| (c * 1_000_000.0).round() as i64);
                if in_tok > 0 || out_tok > 0 || cost_micro.is_some() {
                    let _ = crate::ai_metering::record_ai_usage(
                        store.raw_conn(),
                        &crate::ai_metering::AiUsageInput {
                            execution_id: format!("task-{}", task.task_id),
                            provider: "claude_cli".to_string(),
                            model: task.agent_id.clone(),
                            billing_mode: "local_agent".to_string(),
                            currency: "USD".to_string(),
                            input_tokens: in_tok,
                            output_tokens: out_tok,
                            cache_read_tokens: cache_read,
                            cache_write_tokens: cache_write,
                            reasoning_tokens: 0,
                            explicit_cost_micro: cost_micro,
                            rounds_count: val
                                .get("num_turns")
                                .and_then(|v| v.as_i64())
                                .unwrap_or(1)
                                .max(1),
                            context_breakdown: serde_json::json!({
                                "task_id": task.task_id,
                                "exit_code": exit_code
                            }),
                            session_scope_hash: task.source_session_id.clone(),
                            created_at_ts: now_ts,
                        },
                    );
                }
            }
        }
        let status = if output.contains("NEEDS_CONFIRMATION") {
            STATUS_NEEDS_CONFIRMATION
        } else if exit_code == 0 {
            STATUS_DONE
        } else {
            STATUS_FAILED
        };
        store.update_agent_task_status(&task.task_id, status, Some(&output), None, now_ts)?;
        if status == STATUS_FAILED {
            let retry_key = format!("agent_task_retry:{}", task.task_id);
            let retry_count: i64 = store
                .engine_get(&retry_key)?
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            if retry_count < 1 && is_auth_or_model_failure(&output) {
                if let Some(fallback) = next_fallback_executor(&task.agent_id) {
                    let _ = store.engine_set(&retry_key, "1");
                    retry_queue.push((
                        task.task_id.clone(),
                        fallback.to_string(),
                        task.source_session_id.clone(),
                        task.source_session_title.clone(),
                        output.clone(),
                    ));
                    continue;
                }
            }
            let fail_item = ProactiveItem {
                item_id: format!("pi-failed-{}", task.task_id),
                dedup_key: format!("agent-failed:{}", task.task_id),
                kind: ProactiveKind::OrderOrService,
                circle: CircleTier::CustomerDelivery,
                priority: ProactivePriority::P0Urgent,
                status: ProactiveStatus::Pending,
                session_id: task.source_session_id.clone(),
                session_title: task.source_session_title.clone(),
                title: format!("{} · ⚠️ 自动执行失败需处理", task.source_session_title),
                summary: format!(
                    "本机智能体（{}）自动执行失败（exit={}），请打开 WeSlack 查看错误或点击重试。",
                    task.agent_id, exit_code
                ),
                evidence_excerpt: truncate_chars(&output, 220),
                suggested_reply: String::new(),
                matched_materials: Vec::new(),
                subscription_id: None,
                due_at_ts: None,
                remind_at_ts: Some(now_ts),
                notified_at_ts: None,
                created_at_ts: now_ts,
                updated_at_ts: now_ts,
                waiting_on: "owner".to_string(),
            };
            let _ = store.upsert_proactive_item(&fail_item, &[]);
        } else if matches!(status, STATUS_NEEDS_CONFIRMATION | STATUS_DONE) {
            let raw_reply = crate::handoff::extract_suggested_reply(&output);
            let suggested_reply = if raw_reply.is_empty() {
                String::new()
            } else {
                let voice = crate::personal_brain::learn_owner_voice_profile(&store);
                crate::ops_engine::humanize_reply_draft(&raw_reply, voice.uses_space_clauses)
            };
            let item = ProactiveItem {
                item_id: format!("pi-ready-{}", task.task_id),
                dedup_key: format!("agent-ready:{}", task.task_id),
                kind: ProactiveKind::OrderOrService,
                circle: CircleTier::CustomerDelivery,
                priority: ProactivePriority::P1Important,
                status: ProactiveStatus::Pending,
                session_id: task.source_session_id.clone(),
                session_title: task.source_session_title.clone(),
                title: format!("{} · 建议回复已就绪", task.source_session_title),
                summary: "本机智能体已完成核查与处理，请打开 WeSlack 确认并一键复制建议回复。".to_string(),
                evidence_excerpt: truncate_chars(&output, 220),
                suggested_reply,
                matched_materials: Vec::new(),
                subscription_id: None,
                due_at_ts: None,
                remind_at_ts: Some(now_ts),
                notified_at_ts: None,
                created_at_ts: now_ts,
                updated_at_ts: now_ts,
                waiting_on: "owner".to_string(),
            };
            let _ = store.upsert_proactive_item(&item, &[]);
        }
    }
    drop(store);
    for (task_id, fallback_agent, session_id, session_title, prev_output) in retry_queue {
        if let Err(err) = approve_agent_task(db_path, &task_id, Some(&fallback_agent)) {
            if let Ok(alert_store) = HybridStore::open(db_path) {
                let fail_item = ProactiveItem {
                    item_id: format!("pi-failed-{task_id}"),
                    dedup_key: format!("agent-failed:{task_id}"),
                    kind: ProactiveKind::OrderOrService,
                    circle: CircleTier::CustomerDelivery,
                    priority: ProactivePriority::P0Urgent,
                    status: ProactiveStatus::Pending,
                    session_id,
                    session_title: session_title.clone(),
                    title: format!("{session_title} · ⚠️ 自动执行失败需处理"),
                    summary: format!(
                        "自动降级重试（{fallback_agent}）启动失败：{err}，请打开 WeSlack 处理。"
                    ),
                    evidence_excerpt: truncate_chars(&prev_output, 220),
                    suggested_reply: String::new(),
                    matched_materials: Vec::new(),
                    subscription_id: None,
                    due_at_ts: None,
                    remind_at_ts: Some(now_ts),
                    notified_at_ts: None,
                    created_at_ts: now_ts,
                    updated_at_ts: now_ts,
                    waiting_on: "owner".to_string(),
                };
                let _ = alert_store.upsert_proactive_item(&fail_item, &[]);
            }
        }
    }
    Ok(())
}

/// 自动派单（单飞互斥）：对**已绑定客户工作区**且在白名单内的待处理任务，
/// 自动拉起本机智能体进入对应工作区干活，直到输出 `NEEDS_CONFIRMATION` 停在人工确认前。
///
/// 一对一直接对话同样纳入：伙伴/客户在私聊里交办「明天出个方案」时，没有人会再去点按钮，
/// 只有绑定工作区这一条硬约束——没绑定的会话仍只提案、不自动执行。
pub fn auto_dispatch_bound_delivery_tasks(db_path: &Path) -> Result<Vec<AgentTask>> {
    let store = HybridStore::open(db_path)?;
    let p_cfg = store.load_proactive_settings()?;
    if !p_cfg.auto_dispatch_delivery {
        return Ok(Vec::new());
    }
    let sessions: HashMap<String, crate::models::ChatSession> = store
        .list_sessions()?
        .into_iter()
        .map(|s| (s.session_id.clone(), s))
        .collect();

    let mut occupied_workspaces: HashSet<PathBuf> = HashSet::new();
    for running in store.list_running_agent_tasks()? {
        if running.run_pid.map(is_pid_alive).unwrap_or(false) {
            if let Some(binding) =
                find_binding_for_session(&running.source_session_id, &running.source_session_title)
            {
                occupied_workspaces.insert(binding.workspace_path);
            }
        }
    }

    let chosen_agent = ["claude", "codex", "kimi", "agy", "opencode", "qwen", "gemini"]
        .into_iter()
        .find(|id| executor_available(id));
    let Some(agent_id) = chosen_agent else {
        return Ok(Vec::new());
    };

    let tasks = store.list_agent_tasks(50)?;
    let settings = store.load_settings().unwrap_or_default();
    let owner_identity = store.dominant_sender_identity(2).ok().flatten();
    drop(store);

    let mut dispatched = Vec::new();
    for task in tasks {
        if task.status != STATUS_PROPOSED || !task.task_id.starts_with("agt-burst-") {
            continue;
        }
        let Some(session) = sessions.get(&task.source_session_id) else {
            continue;
        };
        if !session.whitelisted
            || session.blacklisted
            || session.circle == CircleTier::FamilyInner
            || session.agent_paused_until > now_secs()
        {
            continue;
        }
        let Some(binding) =
            find_binding_for_session(&task.source_session_id, &task.source_session_title)
        else {
            continue;
        };
        if !binding.workspace_path.is_dir() {
            continue;
        }
        if occupied_workspaces.contains(&binding.workspace_path) {
            continue;
        }
        // 派单前原子复核：若刚被人工暂停、状态已变，或主理人已在微信发出实质性回复，立即中止拉起子进程
        let pre_spawn_ok = HybridStore::open(db_path)
            .ok()
            .and_then(|fresh| {
                let latest_task = fresh.get_agent_task(&task.task_id).ok().flatten()?;
                if latest_task.status != STATUS_PROPOSED {
                    return Some(false);
                }
                let latest_sess = fresh.get_session(&task.source_session_id).ok().flatten()?;
                if latest_sess.agent_paused_until > now_secs() {
                    return Some(false);
                }
                let owner_speakers = build_owner_identity_set(
                    &settings.current_user_aliases,
                    Some(&binding),
                    owner_identity.as_ref(),
                );
                let max_src_rowid: i64 = latest_task
                    .source_message_ids
                    .iter()
                    .filter_map(|mid| {
                        fresh
                            .raw_conn()
                            .query_row(
                                "SELECT rowid FROM messages WHERE message_id = ?1 LIMIT 1",
                                rusqlite::params![mid],
                                |r| r.get::<_, i64>(0),
                            )
                            .ok()
                    })
                    .max()
                    .unwrap_or(0);
                if max_src_rowid > 0
                    && replied_after(&fresh, &task.source_session_id, max_src_rowid, &owner_speakers)
                        .unwrap_or(false)
                {
                    return Some(false);
                }
                Some(true)
            })
            .unwrap_or(false);
        if !pre_spawn_ok {
            continue;
        }
        if let Ok(started) = approve_agent_task(db_path, &task.task_id, Some(agent_id)) {
            occupied_workspaces.insert(binding.workspace_path);
            dispatched.push(started);
        }
    }
    Ok(dispatched)
}

pub fn dismiss_agent_task(db_path: &Path, task_id: &str) -> Result<()> {
    let store = HybridStore::open(db_path)?;
    store.update_agent_task_status(task_id, STATUS_DISMISSED, None, None, now_secs())
}

/// 用户将建议回复与产出文件回传微信后，将任务标记为已完成，并自动消警该会话下的未闭环跟单提醒。
pub fn complete_agent_task(db_path: &Path, task_id: &str) -> Result<AgentTask> {
    let store = HybridStore::open(db_path)?;
    let existing = store
        .get_agent_task(task_id)?
        .ok_or_else(|| WeSlackError::InvalidInput(format!("任务 {} 不存在", task_id)))?;
    let now = now_secs();
    store.update_agent_task_status(task_id, STATUS_DONE, None, None, now)?;
    if !existing.source_session_id.trim().is_empty() {
        if let Ok(items) = store.list_proactive_items(None, false, 120) {
            for item in items {
                if item.session_id == existing.source_session_id
                    && item.kind == ProactiveKind::OrderOrService
                    && item.status.is_open()
                {
                    let _ = store.update_proactive_item_status(
                        &item.item_id,
                        ProactiveStatus::AutoResolved,
                        None,
                    );
                }
            }
        }
    }
    store
        .get_agent_task(task_id)?
        .ok_or_else(|| WeSlackError::StorageIo("任务完成态回读失败".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn courtesy_detection_covers_stacked_acks_but_not_real_events() {
        assert!(is_pure_courtesy_ack("好的谢谢"));
        assert!(is_pure_courtesy_ack("收到，辛苦了"));
        assert!(is_pure_courtesy_ack("[抱拳][抱拳][抱拳]"));
        assert!(is_pure_courtesy_ack("👍🤝"));
        // 真实事件标记不能被当成客套
        assert!(!is_pure_courtesy_ack("[通话]"));
        assert!(!is_pure_courtesy_ack("[文件] 如星精炼辅料出海GTM方案.docx"));
        assert!(!is_pure_courtesy_ack("明天出个方案给他们"));
    }

    #[test]
    fn inbound_actionability_keeps_partner_requests_and_drops_group_noise() {
        // 明确请求与业务陈述都值得（客户说"中文站和英文站都要有"就是交付要求）
        assert!(is_actionable_inbound("text", "明天出个方案给他们", false, false));
        assert!(is_actionable_inbound("text", "迪凯的5篇文章今天可以发给他们吗？", false, true));
        assert!(is_actionable_inbound("text", "中文站和英文站都要有", false, false));
        assert!(is_actionable_inbound("image", "[图片]", false, true));
        // 单向播报不值得打断我
        assert!(!is_actionable_inbound(
            "text",
            "丰田汉兰达3258白外黑内果斯现车现证，还剩最后 2 台，指导价直降 6 万",
            false,
            false
        ));
        // 纯客套 → 不建单
        assert!(!is_actionable_inbound("text", "好的谢谢", false, false));
        // 我方在群里发声不是我方交办 → 不建单
        assert!(!is_actionable_inbound("text", "明天出个方案", true, true));
        // 我方在私聊里明确提出要求 → 值得跟进
        assert!(is_actionable_inbound("text", "这个方案明天能出来吗？", true, false));
    }

    #[test]
    fn cue_regex_matches_business_actions() {
        let re = cue_regex();
        assert!(re.is_match("麻烦补报一下这个主体10月的个税"));
        assert!(re.is_match("合同月底到期，需要续签确认"));
        assert!(!re.is_match("今天天气不错"));
        assert!(!re.is_match("哈哈哈"));
    }

    #[test]
    fn cue_category_groups_related_events() {
        assert_eq!(cue_category("麻烦补报一下这个主体10月的个税"), "tax");
        assert_eq!(cue_category("合同月底到期，需要续签确认"), "contract");
        assert_eq!(cue_category("尾款什么时候打款"), "payment");
    }

    #[test]
    fn truncate_chars_respects_limit() {
        assert_eq!(truncate_chars("沐言人工智能应用补报个税", 5), "沐言人工智…");
        assert_eq!(truncate_chars("短句", 10), "短句");
    }
}
