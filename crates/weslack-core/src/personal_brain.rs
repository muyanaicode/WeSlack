//! 个人分身语义与语感内核（Chief of Staff Personal Brain）：
//! 1. 统一主理人微信身份识别（不再出现「自己回自己」与已回复不消警）；
//! 2. 学习主理人历史真实微信语感（短句、空格断句、真人称谓，彻底废除客服黑话）；
//! 3. 真实关系圈重分类、伪人物记忆净化与实库大扫除；
//! 4. 优先经本机统一供给（Magpie / 本机智能体）做语义轻重分诊与泛个人事务预办；
//! 5. 微信「文件传输助手（filehelper）」随身遥控指令闭环。

use crate::connectors::{deliver_webhook_json, format_im_webhook_payload_for_url};
use crate::error::{Result, WeSlackError};
use crate::local_runtime::{call_tiered_json, TieredPrivacyScope};
use crate::models::{
    AgentChat, ChatSession, CircleTier, DailyPulseCard, DailyPulseReport, FilehelperCommandReceipt,
    MemoryEntityKind, OwnerVoiceProfile, PersonalHygieneReport, ProactiveItem, ProactiveKind,
    ProactivePriority, ProactiveStatus, CHIEF_OF_STAFF_CHAT_ID,
};
use crate::provider_config::load_provider_config;
use crate::security::redact_sensitive_for_llm;
use crate::session_focus::{ground_turn_focus_with_db, ConversationFocus};
use crate::storage::HybridStore;
use crate::workspace_binding::find_binding_for_session;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const VOICE_PROFILE_CACHE_TTL: Duration = Duration::from_secs(60);

type VoiceCacheKey = (Option<PathBuf>, u64, u64, i64, i64, u64, u64);

fn voice_profile_cache() -> &'static Mutex<HashMap<VoiceCacheKey, (Instant, OwnerVoiceProfile)>> {
    static CACHE: OnceLock<Mutex<HashMap<VoiceCacheKey, (Instant, OwnerVoiceProfile)>>> =
        OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn invalidate_owner_voice_cache() {
    if let Ok(mut guard) = voice_profile_cache().lock() {
        guard.clear();
    }
}

fn fnv1a_bytes(mut h: u64, bytes: &[u8]) -> u64 {
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

const HYGIENE_FLAG_KEY: &str = "pa_hygiene_v3_done";
const FILEHELPER_CURSOR_KEY: &str = "filehelper_cmd_cursor";
const FILEHELPER_SESSION_ID: &str = "filehelper";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersonalTriageDecision {
    pub needs_owner_attention: bool,
    pub headline: String,
    pub prep_summary: String,
    pub draft_reply: String,
    pub engine_source: String,
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}

fn truncate_chars(text: &str, max: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(max).collect();
    out.push('…');
    out
}

/// 统一解析主理人全部身份标识（sender_id / sender_name / 设定别名 / 主导发送者，小写集合）。
pub fn resolve_owner_identities(store: &HybridStore) -> HashSet<String> {
    let mut set = HashSet::new();
    for fixed in ["self", "me", "我", "本人"] {
        set.insert(fixed.to_string());
    }
    if let Ok(settings) = store.load_settings() {
        for alias in settings.current_user_aliases {
            let clean = alias.trim().trim_start_matches('@').trim().to_lowercase();
            if !clean.is_empty() && !matches!(clean.as_str(), "负责人" | "业务跟单") {
                set.insert(clean);
            }
        }
    }
    if let Ok(persona) = store.load_agent_persona() {
        let name = persona.owner_name.trim().to_lowercase();
        if !name.is_empty() && name != "我" && name != "主理人" {
            set.insert(name);
        }
    }
    if let Ok(Some((sid, sname, _))) = store.dominant_sender_identity(2) {
        for cand in [sid, sname] {
            let clean = cand.trim().to_lowercase();
            if !clean.is_empty()
                && !matches!(
                    clean.as_str(),
                    "群成员" | "视觉捕获成员" | "filehelper" | "文件传输助手" | "系统"
                )
            {
                set.insert(clean);
            }
        }
    }
    if store
        .engine_get("detected_owner_identities_v1")
        .ok()
        .flatten()
        .is_none()
    {
        crate::ops_engine::cache_detected_owner_identities(store.raw_conn(), &set);
    }
    set
}

pub fn is_owner_speaker(
    sender_id: &str,
    sender_name: &str,
    owners: &HashSet<String>,
) -> bool {
    let sid = sender_id.trim().to_lowercase();
    let sname = sender_name.trim().to_lowercase();
    if sid.is_empty() && sname.is_empty() {
        return false;
    }
    owners.contains(&sid) || owners.contains(&sname)
}

/// 检测文本开头/归属是否为主理人自己发出的（用于清洗历史 evidence_excerpt）。
pub fn excerpt_authored_by_owner(excerpt: &str, owners: &HashSet<String>) -> bool {
    let trimmed = excerpt.trim();
    if let Some((speaker, _)) = trimmed.split_once('：').or_else(|| trimmed.split_once(": ")) {
        let clean = speaker
            .trim()
            .trim_start_matches(|c: char| c == '[' || c.is_ascii_digit() || c == ':' || c == ']' || c == ' ')
            .trim()
            .trim_end_matches("（我）")
            .trim()
            .to_lowercase();
        if !clean.is_empty() && owners.contains(&clean) {
            return true;
        }
    }
    false
}

/// 从主理人真实历史聊天记录习得本人微信说话口吻（零云端依赖，100% 本地统计，60s TTL 缓存）。
pub fn learn_owner_voice_profile(store: &HybridStore) -> OwnerVoiceProfile {
    let (p, dev, ino, msg_count, max_rowid, wl_hash) = store.cache_fingerprint();
    let mut cfg_hash: u64 = 0xcbf29ce484222325;
    if let Ok(Some(raw)) = store.engine_get("app_settings") {
        cfg_hash = fnv1a_bytes(cfg_hash, raw.as_bytes());
    }
    cfg_hash = fnv1a_bytes(cfg_hash, b"|");
    if let Ok(Some(raw)) = store.engine_get("personal_agent_persona_v1") {
        cfg_hash = fnv1a_bytes(cfg_hash, raw.as_bytes());
    }
    let cache_key = (p, dev, ino, msg_count, max_rowid, wl_hash, cfg_hash);
    let can_cache = cache_key.0.is_some();
    if can_cache {
        if let Ok(guard) = voice_profile_cache().lock() {
            if let Some((ts, cached)) = guard.get(&cache_key) {
                if ts.elapsed() < VOICE_PROFILE_CACHE_TTL {
                    return cached.clone();
                }
            }
        }
    }
    let profile = learn_owner_voice_profile_uncached(store);
    if can_cache {
        if let Ok(mut guard) = voice_profile_cache().lock() {
            if guard.len() > 64 {
                guard.clear();
            }
            guard.insert(cache_key, (Instant::now(), profile.clone()));
        }
    }
    profile
}

fn learn_owner_voice_profile_uncached(store: &HybridStore) -> OwnerVoiceProfile {
    let owners = resolve_owner_identities(store);
    crate::ops_engine::cache_detected_owner_identities(store.raw_conn(), &owners);
    let detected_owner_name = store
        .dominant_sender_identity(2)
        .ok()
        .flatten()
        .map(|(_, sname, _)| sname)
        .filter(|s| !s.trim().is_empty() && s != "群成员")
        .or_else(|| {
            store
                .load_agent_persona()
                .ok()
                .map(|p| p.owner_name)
                .filter(|s| !s.trim().is_empty() && s != "我")
        })
        .unwrap_or_else(|| "我".to_string());

    let samples = store.list_recent_owner_messages(&owners, 30).unwrap_or_default();
    let sample_count = samples.len();
    let mut total_chars = 0usize;
    let mut space_clause_hits = 0usize;
    let mut multi_clause_total = 0usize;
    let mut chosen_samples = Vec::new();

    for raw in &samples {
        let chars = raw.chars().count();
        total_chars += chars;
        let has_inner_space = raw.contains(' ') && !raw.is_ascii();
        let has_cn_punct = raw.contains('，') || raw.contains('。');
        if chars >= 10 {
            multi_clause_total += 1;
            if has_inner_space && !has_cn_punct {
                space_clause_hits += 1;
            }
        }
        if chosen_samples.len() < 6 && chars >= 6 && chars <= 48 {
            chosen_samples.push(redact_sensitive_for_llm(raw));
        }
    }

    let avg_chars = if sample_count > 0 {
        total_chars / sample_count
    } else {
        16
    };
    let uses_space_clauses = multi_clause_total >= 3 && space_clause_hits * 10 >= multi_clause_total * 3;
    let style_summary = if sample_count == 0 {
        "简练直接真人微信口吻，绝不用客服套话".to_string()
    } else if uses_space_clauses {
        format!(
            "已从 {} 条历史消息习得：偏短句直接（均长 {} 字）、习惯用空格自然断句、绝不用官方客服套话",
            sample_count, avg_chars
        )
    } else {
        format!(
            "已从 {} 条历史消息习得：直奔重点（均长 {} 字）、自然口语化、绝不用官方客服套话",
            sample_count, avg_chars
        )
    };

    let mut aliases: Vec<String> = owners
        .into_iter()
        .filter(|a| !matches!(a.as_str(), "self" | "me" | "我" | "本人"))
        .collect();
    aliases.sort();

    OwnerVoiceProfile {
        detected_owner_name,
        owner_aliases: aliases,
        uses_space_clauses,
        avg_chars,
        sample_count,
        sample_utterances: chosen_samples,
        style_summary,
    }
}

impl OwnerVoiceProfile {
    pub fn prompt_directive(&self) -> String {
        let mut out = String::from("\n## 主理人真实微信口吻（严格按本人习惯拟复，严禁客服套话）\n");
        out.push_str(&format!("- 身份名称：{}\n", self.detected_owner_name));
        out.push_str(&format!("- 风格特征：{}\n", self.style_summary));
        out.push_str("- 硬性禁止：严禁输出「收到 XXX，已登记安排处理」「第一时间给您明确答复」等机械客服腔；1对1私聊不要叫对方完整微信花名。\n");
        if !self.sample_utterances.is_empty() {
            out.push_str("- 本人真实历史微信句式参考：\n");
            for s in &self.sample_utterances {
                out.push_str(&format!("  · {}\n", s));
            }
        }
        out
    }

    /// 离线确定性兜底真人短句拟复（严禁「收到 XXX，已登记安排处理」与千篇一律的 10 字空泛模板）。
    pub fn draft_natural_reply(
        &self,
        circle: CircleTier,
        kind: ProactiveKind,
        text_hint: &str,
        matched_title: Option<&str>,
    ) -> String {
        let sep = if self.uses_space_clauses { " " } else { "，" };
        let stripped = text_hint
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("")
            .split_once('：')
            .or_else(|| text_hint.trim().split_once(": "))
            .map(|(_, r)| r.trim())
            .unwrap_or_else(|| text_hint.trim());
        let topic = truncate_chars(stripped, 20);
        let has_topic = topic.chars().count() >= 4;
        let lower = stripped.to_lowercase();
        if circle == CircleTier::FamilyInner {
            return if has_topic {
                format!("收到啦{sep}「{topic}」我记着呢 忙完这点马上回你")
            } else {
                format!("收到啦{sep}我手头这点事收个尾马上回你")
            };
        }
        if kind == ProactiveKind::OpportunityRadar {
            return match matched_title {
                Some(mat) => format!("刚看到你在找这块{sep}我们正好做过类似项目 手头有份《{mat}》 需要的话私发你参考"),
                None if has_topic => format!("刚看到你提到「{topic}」{sep}我们这边正好做过同方向 方便可以交流下"),
                None => format!("刚看到你提到这块需求{sep}我们这边正好做过同方向 方便可以交流下"),
            };
        }
        if lower.contains("邮箱") {
            return format!("好{sep}我马上给你把公司邮箱开好发你");
        }
        if lower.contains("看房") || lower.contains("楼层") || lower.contains("房子") || lower.contains("地铁") {
            return format!("好{sep}下午时间没问题 你把具体楼层和位置发我下");
        }
        if lower.contains("语音") || lower.contains("[语音转文字]") {
            return format!("刚听完你语音{sep}我看下细节马上回你");
        }
        if lower.contains("报价") || lower.contains("单价") || lower.contains("预算") {
            return match matched_title {
                Some(mat) => format!("我刚核对了一下{sep}先把《{mat}》发你看 有要微调的随时说"),
                None if has_topic => format!("「{topic}」我核对下具体口径{sep}马上发你确认"),
                None => format!("好{sep}我核对下具体口径 马上发你确认"),
            };
        }
        if lower.contains("合同") || lower.contains("条款") || lower.contains("申报") || lower.contains("个税") || lower.contains("发票") {
            return if has_topic {
                format!("收到{sep}「{topic}」我核对完明细把确认要点发你")
            } else {
                format!("收到{sep}我核对完明细把确认要点发你")
            };
        }
        if lower.contains("时间") || lower.contains("几点") || lower.contains("开会") || lower.contains("约") {
            return if has_topic {
                format!("「{topic}」我看了下安排{sep}你把方便的时段发我")
            } else {
                format!("我看了下安排{sep}你把方便的时段发我")
            };
        }
        if lower.contains("文件") || lower.contains("资料") || lower.contains("方案") || lower.contains("表格") {
            return match matched_title {
                Some(mat) => format!("我先把《{mat}》发你{sep}看完有要调整的直接说"),
                None if has_topic => format!("「{topic}」我整理好发你{sep}看完有要微调的直接说"),
                None => format!("资料我整理好马上发你{sep}看完有要调整的说一声"),
            };
        }
        match (circle, kind) {
            (CircleTier::ProspectFollowup, ProactiveKind::FollowupNudge) => match matched_title {
                Some(mat) => format!("顺手整理了份《{mat}》发你参考{sep}方便的话约个十分钟对下细节"),
                None if has_topic => format!("上次聊的「{topic}」你们评估得怎么样了{sep}有需要补充的我随时发你"),
                None => format!("上次聊的方向你们内部评估得怎么样了{sep}有需要补充的我随时发你"),
            },
            (CircleTier::NetworkNurture, ProactiveKind::FriendNurture) => {
                format!("最近忙啥呢{sep}有空约杯咖啡聊聊近况")
            }
            _ => match matched_title {
                Some(mat) => format!("好{sep}我先把《{mat}》发你 看完有需要调整的说一声"),
                None if has_topic => format!("看到你说的「{topic}」{sep}我确认下细节马上给你准信"),
                None => format!("刚看到消息{sep}我确认下细节马上给你准信"),
            },
        }
    }
}

/// 严格校验是否为真实联系人姓名（拦截 Markdown 列表项、报价行、单个标点与占位名）。
pub fn is_plausible_person_name(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    let char_len = trimmed.chars().count();
    if char_len < 2 || char_len > 22 {
        return false;
    }
    let first = match trimmed.chars().next() {
        Some(c) => c,
        None => return false,
    };
    if matches!(
        first,
        '-' | '*' | '+' | '#' | '.' | '·' | '•' | '[' | ']' | '(' | ')' | '（' | '）' | '【' | '】' | '|' | '>' | '_' | '@'
    ) {
        return false;
    }
    if trimmed.chars().all(|c| !c.is_alphanumeric() && !('\u{4e00}'..='\u{9fff}').contains(&c)) {
        return false;
    }
    // 拦截有序列表项（如 `10. AI 智能展会`、`1、核心卖点`）
    if first.is_ascii_digit() {
        let rest = trimmed.trim_start_matches(|c: char| c.is_ascii_digit());
        if rest.starts_with('.') || rest.starts_with('、') || rest.starts_with(')') || rest.starts_with(' ') {
            return false;
        }
    }
    let lower = trimmed.to_lowercase();
    const FORBIDDEN_SUBSTRS: &[&str] = &[
        "合计", "目录价", "优惠后", "核心短板", "智能展会", "智能营销", "社媒统管", "客户洞察",
        "数字门户", "方案说明", "群成员", "文件传输助手", "filehelper", "粘贴深析", "视觉捕获",
        "报价单", "总计", "小计", "预算", "单价", "违约", "系统消息", "公众号", "微信团队",
        "http://", "https://", "ppr", "pvc", "pe ",
        "placeholder", "专线", "双清", "黄金回收", "开发票", "注册开户", "本家授权",
    ];
    if FORBIDDEN_SUBSTRS.iter().any(|bad| lower.contains(bad)) {
        return false;
    }
    true
}

/// 识别单向广告、课程播报、视频号转发与纯收尾客套（绝不应打扰主理人）。
pub fn is_noise_or_closing_text(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_lowercase();
    const AD_OR_BROADCAST_MARKERS: &[&str] = &[
        "老客户专属福利", "专属福利", "减资仅需", "特惠：", "限时抢购", "亏本甩卖",
        "现车", "现证", "指导价", "抵押车", "克隆票", "每日更新", "非资源", "批发", "清仓",
        "答疑开始了", "实时答疑结束了", "[视频号·", "三公里送货上门", "拼团", "砍价",
        "扫码领", "免费领", "转发朋友圈", "加好友发视频", "ddp专线", "专线优惠", "双清包税",
        "试驾车", "可开增票", "售前客服", "微信团队", "年末预缴", "小助手悦悦",
    ];
    if AD_OR_BROADCAST_MARKERS.iter().any(|m| lower.contains(&m.to_lowercase())) {
        return true;
    }

    // 剥离尾部表情标签 `[得意]` `[抱拳]` 后检查是否为纯收尾语
    let mut stripped = trimmed.to_string();
    while let (Some(l), Some(r)) = (stripped.find('['), stripped.find(']')) {
        if r > l && r - l <= 18 {
            let tag = &stripped[l + 1..r];
            let is_event = ["通话", "文件", "图片", "视频", "语音", "链接", "位置", "名片", "转账", "聊天记录"]
                .iter()
                .any(|e| tag.contains(e));
            if !is_event {
                stripped.replace_range(l..=r, "");
                continue;
            }
        }
        break;
    }
    let clean = stripped
        .trim()
        .trim_matches(|c: char| matches!(c, '。' | '！' | '!' | '~' | '～' | '.' | ',' | '，' | ' '));
    let clean_lower = clean.to_lowercase();
    const CLOSING_ACKS: &[&str] = &[
        "got it", "ok", "okay", "noted", "thanks", "thank you", "thx", "roger", "sure",
        "好的", "好滴", "好哒", "好", "那行", "行", "收到", "明白", "了解", "知道了",
        "谢谢", "感谢", "辛苦了", "辛苦", "没问题", "可以", "嗯", "嗯嗯", "哦", "哦哦",
        "哈哈", "哈哈哈", "赞", "666", "棒", "我看看", "我看下",
    ];
    if clean.is_empty() || CLOSING_ACKS.iter().any(|ack| clean_lower == *ack) {
        return true;
    }
    false
}

/// 综合会话标题、工作区绑定与近 30 天主理人活跃度重判真实关系圈层。
pub fn classify_session_relationship(
    session: &ChatSession,
    owner_msg_count: usize,
    distinct_senders: usize,
    has_workspace: bool,
) -> CircleTier {
    if session.circle == CircleTier::FamilyInner {
        return CircleTier::FamilyInner;
    }
    if session.session_id == FILEHELPER_SESSION_ID || session.title.contains("文件传输助手") {
        return CircleTier::NetworkNurture;
    }
    if has_workspace {
        return CircleTier::CustomerDelivery;
    }
    if !session.is_group {
        if session.circle == CircleTier::ProspectFollowup {
            return CircleTier::ProspectFollowup;
        }
        return CircleTier::NetworkNurture;
    }
    let lower = session.title.to_lowercase();
    const COMMUNITY_TITLE_HINTS: &[&str] = &[
        "开源", "社区", "社群", "交流", "答疑", "课程", "学习", "俱乐部", "福利", "水果",
        "团购", "汽车", "出口", "联盟", "协会", "行业", "资源", "同城", "生活笔记",
        "训练营", "讲座", "直播", "粉丝", "读者", "懂事会", "校友", "打卡", "vip2", "vip3",
        "会员", "招聘", "求职", "加薪", "兼职", "爱好者", "咚粉", "买菜", "车主", "车友",
        "拼团", "羊毛", "跳蚤", "闲置",
    ];
    if COMMUNITY_TITLE_HINTS.iter().any(|h| lower.contains(h)) {
        return CircleTier::CommunityRadar;
    }
    const ACTIVE_DELIVERY_HINTS: &[&str] = &[
        "交付", "geo", "项目", "跟单", "客户", "售后", "服务", "有限", "科技", "互联",
        "光电", "模具", "外贸", "寻访", "招聘", "制造", "商超", "税务", "财税",
    ];
    if ACTIVE_DELIVERY_HINTS.iter().any(|h| lower.contains(h)) {
        return CircleTier::CustomerDelivery;
    }
    if owner_msg_count == 0 && distinct_senders >= 3 {
        return CircleTier::CommunityRadar;
    }
    session.circle
}

/// 一次性实库自我身份对齐 + 关系圈重分类 + 假待办/伪记忆/噪声频道大扫除。
pub fn sanitize_personal_agent_database(
    store: &mut HybridStore,
    now_ts: i64,
) -> Result<PersonalHygieneReport> {
    let owners = resolve_owner_identities(store);
    crate::ops_engine::cache_detected_owner_identities(store.raw_conn(), &owners);
    let voice = learn_owner_voice_profile(store);
    let sessions = store.list_sessions()?;
    let since_30d = now_ts - 30 * 24 * 3600;

    let mut report = PersonalHygieneReport {
        detected_owner_name: voice.detected_owner_name.clone(),
        ..PersonalHygieneReport::default()
    };

    // 1. 事前原子快照（跳过 :memory: 临时库；失败记告警不阻断净化）
    let mut snapshot_note = String::new();
    if store.db_path() != Path::new(":memory:") && !store.db_path().as_os_str().is_empty() {
        match crate::ops_engine::create_atomic_snapshot(
            store.raw_conn(),
            store.db_path(),
            "hygiene",
        ) {
            Ok(info) => {
                snapshot_note = info.filename;
            }
            Err(err) => {
                eprintln!("[hygiene] pre-hygiene snapshot skipped: {err}");
            }
        }
    }

    let mut community_sids = HashSet::new();
    for sess in &sessions {
        if sess.session_id == "paste-archive" {
            continue;
        }
        let has_ws = find_binding_for_session(&sess.session_id, &sess.title).is_some();
        let (owner_cnt, sender_cnt) = store
            .session_activity_stats(&sess.session_id, &owners, since_30d)
            .unwrap_or((0, 0));
        let desired = classify_session_relationship(sess, owner_cnt, sender_cnt, has_ws);
        if desired == CircleTier::CommunityRadar {
            community_sids.insert(sess.session_id.clone());
        }
        if desired != sess.circle && sess.circle != CircleTier::FamilyInner {
            let _ = store.set_session_circle(&sess.session_id, desired, None);
            report.reclassified_sessions += 1;
        }
    }

    // 1. 清理假主动待办（主理人自己说的话、无订阅社群噪声、主理人已回复会话、旧客服套话模板、过期积压、冗余好友保温、300+重复/过期定时提醒与旧晨报）
    let open_items = store.list_proactive_items(None, false, 5000)?;
    let mut latest_owner_cache: std::collections::HashMap<String, Option<i64>> =
        std::collections::HashMap::new();
    let mut kept_friend_nurtures = 0usize;
    let mut kept_daily_briefs = 0usize;
    let mut kept_manual_reminders = 0usize;
    let mut seen_manual_reminders: HashSet<(String, String)> = HashSet::new();
    let today_key = chrono::TimeZone::timestamp_opt(&chrono::Local, now_ts, 0)
        .single()
        .map(|dt| dt.format("%Y-%m-%d").to_string())
        .unwrap_or_default();
    for item in &open_items {
        let is_manual_reminder = item.kind == ProactiveKind::ScheduledReminder
            && (item.session_id == "manual-reminders"
                || item.dedup_key.starts_with("manual-reminder")
                || item.session_id.is_empty()
                || item.title.trim().starts_with("定时提醒"));
        if is_manual_reminder {
            let target_ts = item.due_at_ts.or(item.remind_at_ts).unwrap_or(item.created_at_ts);
            let notified_and_past_due = item.status == ProactiveStatus::Notified
                && target_ts < now_ts.saturating_sub(15 * 60);
            let past_due_over_2h = target_ts < now_ts.saturating_sub(2 * 3600);
            let norm_title = normalize_reminder_pattern(&item.title);
            let norm_summary = normalize_reminder_pattern(&item.summary);
            let dedup_pattern = if norm_title.chars().count() >= 4 {
                norm_title
            } else if !norm_summary.is_empty() {
                norm_summary
            } else {
                norm_title
            };
            let dedup_tuple = (item.session_id.clone(), dedup_pattern);
            if notified_and_past_due
                || past_due_over_2h
                || kept_manual_reminders >= 5
                || !seen_manual_reminders.insert(dedup_tuple)
            {
                if store
                    .update_proactive_item_status(&item.item_id, ProactiveStatus::AutoResolved, None)
                    .is_ok()
                {
                    report.resolved_proactive_items += 1;
                }
                continue;
            }
            kept_manual_reminders += 1;
            if !item.suggested_reply.trim().is_empty()
                && is_generic_boilerplate_reply(&item.suggested_reply)
            {
                let _ = store.raw_conn().execute(
                    "UPDATE proactive_items SET suggested_reply = '' WHERE item_id = ?1",
                    rusqlite::params![item.item_id],
                );
            }
            continue;
        }
        if item.kind == ProactiveKind::DailyBrief
            || item.dedup_key.starts_with("daily-brief:")
            || item.session_id == "daily-brief"
        {
            let item_day = chrono::TimeZone::timestamp_opt(&chrono::Local, item.created_at_ts, 0)
                .single()
                .map(|dt| dt.format("%Y-%m-%d").to_string())
                .unwrap_or_default();
            if kept_daily_briefs >= 1 || (!today_key.is_empty() && item_day != today_key) {
                if store
                    .update_proactive_item_status(&item.item_id, ProactiveStatus::AutoResolved, None)
                    .is_ok()
                {
                    report.resolved_proactive_items += 1;
                }
                continue;
            }
            kept_daily_briefs += 1;
            continue;
        }
        // 已通知且超期 2 小时以上或总计超期 24 小时以上的旧定时提醒自动归档（保留刚触发的新鲜提醒）
        if item.kind == ProactiveKind::ScheduledReminder {
            let target_ts = item.due_at_ts.or(item.remind_at_ts).unwrap_or(item.created_at_ts);
            if (item.status == ProactiveStatus::Notified
                && target_ts < now_ts.saturating_sub(2 * 3600))
                || target_ts < now_ts.saturating_sub(24 * 3600)
            {
                if store
                    .update_proactive_item_status(&item.item_id, ProactiveStatus::AutoResolved, None)
                    .is_ok()
                {
                    report.resolved_proactive_items += 1;
                }
                continue;
            }
        }
        let self_authored = excerpt_authored_by_owner(&item.evidence_excerpt, &owners)
            || (item.title.contains(&voice.detected_owner_name)
                && item.suggested_reply.contains(&format!("收到 {}", voice.detected_owner_name)))
            || item.suggested_reply.contains(&format!("收到 {}", voice.detected_owner_name));
        let community_noise =
            community_sids.contains(&item.session_id) && item.subscription_id.is_none();
        let title_suffix = item
            .title
            .split_once(")：")
            .map(|(_, r)| r)
            .unwrap_or(&item.title);
        let legacy_bot_spam = item.suggested_reply.contains("已登记安排处理")
            || item.suggested_reply.contains("核对完细节后第一时间")
            || is_noise_or_closing_text(&item.evidence_excerpt)
            || is_noise_or_closing_text(title_suffix)
            || is_noise_or_closing_text(&item.session_title)
            || item.session_id == FILEHELPER_SESSION_ID;
        let excess_friend_nurture = if item.kind == ProactiveKind::FriendNurture {
            if kept_friend_nurtures >= 2 {
                true
            } else {
                kept_friend_nurtures += 1;
                false
            }
        } else {
            false
        };
        let owner_replied = if !item.session_id.is_empty() && item.kind != ProactiveKind::ScheduledReminder {
            let latest_ts = *latest_owner_cache
                .entry(item.session_id.clone())
                .or_insert_with(|| {
                    let t1 = store
                        .latest_owner_reply_ts(&item.session_id, &owners)
                        .ok()
                        .flatten();
                    let t2 = store
                        .latest_non_ack_owner_reply_ts(&item.session_id)
                        .ok()
                        .filter(|&v| v > 0);
                    match (t1, t2) {
                        (Some(a), Some(b)) => Some(a.max(b)),
                        (Some(a), None) => Some(a),
                        (None, Some(b)) => Some(b),
                        (None, None) => None,
                    }
                });
            latest_ts.map(|ts| ts > item.created_at_ts + 5).unwrap_or(false)
        } else {
            false
        };
        let stale_routine = item.circle != CircleTier::FamilyInner
            && !item.dedup_key.starts_with("company-run:")
            && !item.dedup_key.starts_with("cloud-approval:")
            && !item.dedup_key.starts_with("decision-ledger:")
            && item.due_at_ts.map(|d| d < now_ts - 86400).unwrap_or(true)
            && now_ts.saturating_sub(item.created_at_ts) > 3 * 86400;

        if self_authored
            || community_noise
            || legacy_bot_spam
            || excess_friend_nurture
            || owner_replied
            || stale_routine
        {
            let next_status = if owner_replied || self_authored {
                ProactiveStatus::AutoResolved
            } else {
                ProactiveStatus::Dismissed
            };
            if store
                .update_proactive_item_status(&item.item_id, next_status, None)
                .is_ok()
            {
                report.resolved_proactive_items += 1;
            }
        }
    }

    // 2. 清理广告/纯客套/过期401失败与超期积压的旧 AgentTask
    let tasks = store.list_agent_tasks(500)?;
    for task in &tasks {
        if matches!(task.status.as_str(), "dismissed" | "done" | "running") {
            continue;
        }
        let body_lines: Vec<&str> = task
            .trigger_text
            .lines()
            .map(|l| l.split_once(": ").map(|(_, r)| r).unwrap_or(l).trim())
            .filter(|l| !l.is_empty())
            .collect();
        let all_noise = !body_lines.is_empty() && body_lines.iter().all(|l| is_noise_or_closing_text(l));
        let auth_dead = task.status == "failed"
            && (task.result.contains("401")
                || task.result.contains("refresh token")
                || task.result.contains("未写入结果"));
        let community_task = community_sids.contains(&task.source_session_id)
            && find_binding_for_session(&task.source_session_id, &task.source_session_title).is_none();
        let stale_proposed = task.status == "proposed" && now_ts.saturating_sub(task.updated_ts) > 5 * 86400;

        if all_noise || auth_dead || community_task || stale_proposed {
            if store
                .update_agent_task_status(&task.task_id, "dismissed", None, None, now_ts)
                .is_ok()
            {
                report.dismissed_noise_tasks += 1;
            }
        }
    }
    if let Ok(reconciled) = crate::agent_tasks::reconcile_owner_replied_tasks(store, now_ts) {
        report.dismissed_noise_tasks += reconciled;
    }

    // 3. 清理伪人物/噪声事项记忆档案（严格 100% 保留所有 pinned 或有 manual_notes 的人工记录）
    let memories = store.list_memory_profiles(None, "", true, 5000)?;
    for mem in &memories {
        if mem.pinned || !mem.manual_notes.trim().is_empty() {
            continue;
        }
        let bad_person = mem.kind == MemoryEntityKind::Person
            && (!is_plausible_person_name(&mem.title)
                || owners.contains(&mem.title.trim().to_lowercase())
                || mem.subtitle.contains("深析台账联系人")
                || (!mem.linked_session_ids.is_empty()
                    && mem
                        .linked_session_ids
                        .iter()
                        .all(|sid| community_sids.contains(sid))));
        let noisy_matter = mem.kind == MemoryEntityKind::Matter
            && mem.workspace_path.is_none()
            && mem.key_facts.is_empty()
            && mem.commitments.is_empty()
            && mem.circle != CircleTier::FamilyInner;
        if bad_person || noisy_matter {
            if store.delete_memory_profile(&mem.memory_id).unwrap_or(false) {
                report.purged_garbage_memories += 1;
            }
        }
    }

    // 4. 清理围观社群与空壳噪声虚拟频道，重算干净记忆与频道
    let channels = store.list_virtual_channels()?;
    for ch in &channels {
        if ch.pinned || ch.channel_id == crate::models::TRIAGE_INBOX_CHANNEL_ID || ch.channel_id == crate::models::FAMILY_PRIVATE_CHANNEL_ID {
            continue;
        }
        let is_community_ch = ch.circle == CircleTier::CommunityRadar
            || ch.display_name.contains("文件传输助手")
            || (ch.primary_domain.is_none() && ch.span_count == 0);
        if is_community_ch {
            if store.delete_non_pinned_virtual_channel(&ch.channel_id).unwrap_or(false) {
                report.pruned_noise_channels += 1;
            }
        }
    }

    let _ = crate::channels::rebuild_virtual_channels(store);
    let _ = crate::memory::synthesize_memories(store, now_ts);
    let _ = store.engine_set(HYGIENE_FLAG_KEY, "1");

    let (_, open_pro) = store.open_proactive_counts().unwrap_or((0, 0));
    report.remaining_open_proactive = open_pro;
    report.remaining_open_tasks = store
        .list_agent_tasks(100)
        .unwrap_or_default()
        .into_iter()
        .filter(|t| !matches!(t.status.as_str(), "done" | "dismissed"))
        .count();
    report.remaining_memories = store
        .list_memory_profiles(None, "", true, 5000)
        .unwrap_or_default()
        .len();
    let _ = crate::ops_engine::append_audit_event(
        store.raw_conn(),
        now_ts,
        "system:hygiene",
        "personal_hygiene_run",
        "database",
        "weslack.db",
        "{}",
        &serde_json::to_string(&report).unwrap_or_else(|_| "{}".to_string()),
        &json!({ "snapshot": snapshot_note }).to_string(),
        false,
    );
    Ok(report)
}

/// 真实微信库首次升级自动执行一次大扫除（跳过合成单元测试夹具库，确保零测试副作用）。
pub fn maybe_run_auto_hygiene(store: &mut HybridStore, now_ts: i64) -> Option<PersonalHygieneReport> {
    if store.engine_get(HYGIENE_FLAG_KEY).ok().flatten().is_some() {
        return None;
    }
    if !store.has_real_vault_messages().unwrap_or(false) {
        return None;
    }
    sanitize_personal_agent_database(store, now_ts).ok()
}

fn normalize_reminder_pattern(text: &str) -> String {
    text.trim()
        .trim_start_matches("定时提醒：")
        .trim_start_matches("定时提醒（")
        .trim_start_matches("定时提醒")
        .trim_start_matches("提醒：")
        .trim_start_matches("提醒")
        .chars()
        .filter(|c| {
            !c.is_whitespace()
                && !c.is_ascii_digit()
                && !matches!(
                    c,
                    ':' | '：'
                        | '-'
                        | '/'
                        | '.'
                        | '('
                        | ')'
                        | '（'
                        | '）'
                        | '['
                        | ']'
                        | '【'
                        | '】'
                        | '年'
                        | '月'
                        | '日'
                        | '点'
                        | '分'
                        | '秒'
                        | '，'
                        | ','
                )
        })
        .take(36)
        .collect::<String>()
        .to_lowercase()
}

fn is_generic_boilerplate_reply(text: &str) -> bool {
    let clean = text.trim();
    if clean.is_empty() {
        return true;
    }
    matches!(
        clean,
        "收到 看完尽快回你"
            | "收到，看完尽快回你"
            | "收到 我先看一下 待会回你"
            | "收到，我先看一下，待会回你"
            | "收到 我先核对一下 待会回你"
            | "收到，我先核对一下，待会回你"
            | "收到 我这边马上核对一下"
            | "好的 马上处理"
            | "收到"
    )
}

fn extract_task_suggested_reply(result: &str) -> Option<String> {
    for marker in ["【建议群回复】", "【建议回复】"] {
        if let Some((_, tail)) = result.split_once(marker) {
            let trimmed = tail
                .trim()
                .trim_start_matches(|c: char| c == '：' || c == ':' || c == '\n' || c == ' ')
                .split("\n\n")
                .next()
                .unwrap_or("")
                .trim();
            if !trimmed.is_empty() && !is_generic_boilerplate_reply(trimmed) {
                return Some(truncate_chars(trimmed, 240));
            }
        }
    }
    None
}

fn is_company_ops_dedup_key(dedup_key: &str) -> bool {
    dedup_key.starts_with("company-run:")
        || dedup_key.starts_with("cloud-approval:")
        || dedup_key.starts_with("decision-ledger:")
}

/// 生成每日有限精选「个人 Pulse」报告（严格 `<= 5` 张高杠杆个人拍板卡，同会话最多 1 张）。
/// 彻底剔除公司运维审批卡（单独计入 `company_pending_count`）、超过 48h 过期定时提醒、
/// 历史噪音群聊与已静音会话；优先展示守望者触发、已预办待拍板任务、到期双向承诺与高优真人私聊。
pub fn build_daily_pulse(
    store: &HybridStore,
    force_refresh: bool,
    now_ts: i64,
) -> Result<DailyPulseReport> {
    let _ = crate::living_brain::ensure_living_brain_bootstrapped(store, now_ts);
    if force_refresh {
        let _ = crate::living_brain::evaluate_watchers_heartbeat(store, now_ts);
    }

    let sessions = store.list_sessions().unwrap_or_default();
    let session_map: HashMap<String, ChatSession> = sessions
        .into_iter()
        .map(|s| (s.session_id.clone(), s))
        .collect();
    let voice = learn_owner_voice_profile(store);
    let cutoff_48h = now_ts.saturating_sub(48 * 3600);
    let cutoff_7d = now_ts.saturating_sub(7 * 24 * 3600);

    let open_proactive = store.list_proactive_items(None, false, 1000).unwrap_or_default();
    let closed_noise_count: usize = store
        .raw_conn()
        .query_row(
            "SELECT COUNT(*) FROM proactive_items
             WHERE status NOT IN ('pending', 'notified')
               AND dedup_key NOT LIKE 'company-run:%'
               AND dedup_key NOT LIKE 'cloud-approval:%'
               AND dedup_key NOT LIKE 'decision-ledger:%'",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0)
        .max(0) as usize;
    let mut company_pending_count = 0usize;
    let mut total_filtered_noise = closed_noise_count;
    let mut open_watchers: Vec<ProactiveItem> = Vec::new();
    let mut open_family_items: Vec<ProactiveItem> = Vec::new();
    let mut open_personal_items: Vec<ProactiveItem> = Vec::new();

    for item in open_proactive {
        let is_open = matches!(
            item.status,
            ProactiveStatus::Pending | ProactiveStatus::Notified
        );
        if !is_open {
            continue;
        }
        if is_company_ops_dedup_key(&item.dedup_key) {
            company_pending_count += 1;
            continue;
        }
        if item.session_id == "daily-brief"
            || item.session_id == FILEHELPER_SESSION_ID
            || item.dedup_key.starts_with("filehelper-cmd:")
        {
            total_filtered_noise += 1;
            continue;
        }
        let target_ts = item
            .due_at_ts
            .or(item.remind_at_ts)
            .unwrap_or(item.created_at_ts);
        let is_manual_reminder = item.session_id == "manual-reminders"
            || item.dedup_key.starts_with("manual-reminder")
            || item.kind == ProactiveKind::ScheduledReminder;
        if is_manual_reminder
            && ((item.status == ProactiveStatus::Notified
                && target_ts < now_ts.saturating_sub(15 * 60))
                || target_ts < now_ts.saturating_sub(2 * 3600))
        {
            total_filtered_noise += 1;
            continue;
        }

        if let Some(sess) = session_map.get(&item.session_id) {
            if sess.blacklisted || sess.proactive_muted || sess.agent_paused_until > now_ts {
                total_filtered_noise += 1;
                continue;
            }
            if sess.circle == CircleTier::CommunityRadar && !item.dedup_key.starts_with("watcher:") {
                total_filtered_noise += 1;
                continue;
            }
        }

        if item.dedup_key.starts_with("watcher:") {
            open_watchers.push(item);
        } else if item.circle == CircleTier::FamilyInner
            || session_map
                .get(&item.session_id)
                .map(|s| s.circle == CircleTier::FamilyInner)
                .unwrap_or(false)
        {
            open_family_items.push(item);
        } else {
            open_personal_items.push(item);
        }
    }

    let mut cards: Vec<DailyPulseCard> = Vec::with_capacity(5);
    let mut seen_sessions: HashSet<String> = HashSet::new();
    let mut seen_reminder_titles: HashSet<String> = HashSet::new();

    // Helper: 按需生成贴合上下文的草稿，绝不吐千篇一律的客服或空洞模板
    let ground_reply = |sid: &str, existing: &str| -> Option<String> {
        let clean = existing.trim();
        if !is_generic_boilerplate_reply(clean) {
            return Some(truncate_chars(clean, 240));
        }
        if sid.is_empty() || sid == "manual-reminders" || sid == "daily-brief" {
            return None;
        }
        if let Ok((draft, _, _)) = crate::ops_engine::generate_followup_draft(
            store.raw_conn(),
            sid,
            voice.uses_space_clauses,
            false,
            now_ts,
        ) {
            if !is_generic_boilerplate_reply(&draft) {
                return Some(truncate_chars(&draft, 240));
            }
        }
        None
    };

    // Tier 1: 已触发的条件守望者 / 例行盯梢
    open_watchers.sort_by(|a, b| b.updated_at_ts.cmp(&a.updated_at_ts));
    for item in open_watchers {
        if cards.len() >= 5 {
            total_filtered_noise += 1;
            continue;
        }
        let dedup_sid = if item.session_id.is_empty() {
            item.item_id.clone()
        } else {
            item.session_id.clone()
        };
        if !seen_sessions.insert(dedup_sid) {
            total_filtered_noise += 1;
            continue;
        }
        let watcher_id = item
            .dedup_key
            .strip_prefix("watcher:")
            .and_then(|rest| rest.split(':').next())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let suggested = ground_reply(&item.session_id, &item.suggested_reply);
        let action_kind = if suggested.is_some() {
            "copy_reply"
        } else {
            "complete"
        };
        cards.push(DailyPulseCard {
            card_id: format!("pulse-watcher-{}", item.item_id),
            source_kind: "watcher".to_string(),
            source_id: item.item_id.clone(),
            priority: "p0_urgent".to_string(),
            badge: "盯梢触发".to_string(),
            session_id: item.session_id.clone(),
            session_title: item.session_title.clone(),
            contact_name: item.session_title.clone(),
            verdict: if item.summary.trim().is_empty() {
                item.title.clone()
            } else {
                truncate_chars(&item.summary, 140)
            },
            evidence_excerpt: truncate_chars(&item.evidence_excerpt, 140),
            suggested_reply: suggested,
            action_kind: action_kind.to_string(),
            due_at_ts: item.due_at_ts.or(item.remind_at_ts),
            timestamp: item.updated_at_ts.max(item.created_at_ts),
            circle: item.circle,
            task_id: None,
            proactive_item_id: Some(item.item_id),
            commitment_id: None,
            watcher_id,
            dual_reply_bundle: None,
        });
    }

    // Tier 1.5: 家人与至亲（FamilyInner）高优未读消息优先保留至多 2 席，确保永不被工作/人脉任务挤出
    open_family_items.sort_by(|a, b| b.updated_at_ts.cmp(&a.updated_at_ts));
    let mut family_placed = 0usize;
    let mut deferred_family_items: Vec<ProactiveItem> = Vec::new();
    for item in open_family_items {
        if cards.len() >= 5 || family_placed >= 2 {
            deferred_family_items.push(item);
            continue;
        }
        let dedup_sid = if item.session_id.is_empty() {
            item.item_id.clone()
        } else {
            item.session_id.clone()
        };
        if !seen_sessions.insert(dedup_sid) {
            total_filtered_noise += 1;
            continue;
        }
        let suggested = ground_reply(&item.session_id, &item.suggested_reply);
        let action_kind = if suggested.is_some() {
            "copy_reply"
        } else {
            "complete"
        };
        cards.push(DailyPulseCard {
            card_id: format!("pulse-family-{}", item.item_id),
            source_kind: "proactive".to_string(),
            source_id: item.item_id.clone(),
            priority: "p0_urgent".to_string(),
            badge: "家人消息".to_string(),
            session_id: item.session_id.clone(),
            session_title: item.session_title.clone(),
            contact_name: item.session_title.clone(),
            verdict: if item.summary.trim().is_empty() {
                truncate_chars(&item.title, 140)
            } else {
                truncate_chars(&item.summary, 140)
            },
            evidence_excerpt: truncate_chars(&item.evidence_excerpt, 140),
            suggested_reply: suggested,
            action_kind: action_kind.to_string(),
            due_at_ts: item.due_at_ts.or(item.remind_at_ts),
            timestamp: item.updated_at_ts.max(item.created_at_ts),
            circle: CircleTier::FamilyInner,
            task_id: None,
            proactive_item_id: Some(item.item_id),
            commitment_id: None,
            watcher_id: None,
            dual_reply_bundle: None,
        });
        family_placed += 1;
    }

    // Tier 2: 近 7 天已由分身预办、等待主理人一拍板的 AgentTask（客户/伙伴优先于人脉寒暄，人脉任务先占至多 2 席，剩余留待补位）
    let mut deferred_nurture_tasks: Vec<(crate::models::AgentTask, CircleTier)> = Vec::new();
    if cards.len() < 5 {
        let mut eligible_tasks: Vec<(u8, crate::models::AgentTask, CircleTier)> = store
            .list_agent_tasks(40)
            .unwrap_or_default()
            .into_iter()
            .filter(|t| {
                t.status == "needs_confirmation"
                    && t.updated_ts >= cutoff_7d
                    && t.source_session_id != FILEHELPER_SESSION_ID
            })
            .filter(|t| {
                session_map
                    .get(&t.source_session_id)
                    .map(|s| !s.blacklisted && !s.proactive_muted && s.agent_paused_until <= now_ts)
                    .unwrap_or(true)
            })
            .map(|t| {
                let circle = session_map
                    .get(&t.source_session_id)
                    .map(|s| s.circle)
                    .unwrap_or(CircleTier::CustomerDelivery);
                let rank = match circle {
                    CircleTier::FamilyInner => 0,
                    CircleTier::CustomerDelivery => 1,
                    CircleTier::ProspectFollowup => 2,
                    CircleTier::NetworkNurture => 3,
                    _ => 4,
                };
                (rank, t, circle)
            })
            .collect();
        eligible_tasks.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| b.1.updated_ts.cmp(&a.1.updated_ts))
        });

        let mut nurture_task_slots = 0usize;
        for (_, task, circle) in eligible_tasks {
            if cards.len() >= 5 {
                break;
            }
            if circle == CircleTier::NetworkNurture && nurture_task_slots >= 2 {
                deferred_nurture_tasks.push((task, circle));
                continue;
            }
            let dedup_sid = if task.source_session_id.is_empty() {
                task.task_id.clone()
            } else {
                task.source_session_id.clone()
            };
            if !seen_sessions.insert(dedup_sid) {
                continue;
            }
            let extracted_reply = extract_task_suggested_reply(&task.result)
                .or_else(|| ground_reply(&task.source_session_id, ""));
            let verdict = if !task.title.trim().is_empty() {
                truncate_chars(&task.title, 120)
            } else {
                truncate_chars(&task.trigger_text, 120)
            };
            let excerpt = if !task.result.trim().is_empty() {
                truncate_chars(&task.result, 140)
            } else {
                truncate_chars(&task.trigger_text, 140)
            };
            if circle == CircleTier::NetworkNurture {
                nurture_task_slots += 1;
            }
            cards.push(DailyPulseCard {
                card_id: format!("pulse-task-{}", task.task_id),
                source_kind: "agent_task".to_string(),
                source_id: task.task_id.clone(),
                priority: "p0_urgent".to_string(),
                badge: "已预办待拍板".to_string(),
                session_id: task.source_session_id.clone(),
                session_title: task.source_session_title.clone(),
                contact_name: task.source_session_title.clone(),
                verdict,
                evidence_excerpt: excerpt,
                suggested_reply: extracted_reply,
                action_kind: "approve_task".to_string(),
                due_at_ts: None,
                timestamp: task.updated_ts.max(task.created_ts),
                circle,
                task_id: Some(task.task_id),
                proactive_item_id: None,
                commitment_id: None,
                watcher_id: None,
                dual_reply_bundle: None,
            });
        }
    }

    // Tier 3: 已逾期、48h 内到期或置顶的活跃双向承诺
    if cards.len() < 5 {
        let mut commitments = crate::ops_engine::list_commitments(
            store.raw_conn(),
            None,
            None,
            Some("active"),
            true,
        )
        .unwrap_or_default();
        commitments.retain(|c| {
            c.pinned
                || c.due_at_ts
                    .map(|due| due <= now_ts.saturating_add(48 * 3600))
                    .unwrap_or(false)
        });
        commitments.sort_by(|a, b| {
            let a_due = a.due_at_ts.unwrap_or(i64::MAX);
            let b_due = b.due_at_ts.unwrap_or(i64::MAX);
            b.pinned.cmp(&a.pinned).then_with(|| a_due.cmp(&b_due))
        });
        for c in commitments {
            if cards.len() >= 5 {
                break;
            }
            if let Some(sess) = session_map.get(&c.scope_id) {
                if sess.blacklisted || sess.proactive_muted || sess.agent_paused_until > now_ts {
                    continue;
                }
            }
            let dedup_sid = if c.scope_id.is_empty() {
                c.commitment_id.clone()
            } else {
                c.scope_id.clone()
            };
            if !seen_sessions.insert(dedup_sid) {
                continue;
            }
            let session_title = session_map
                .get(&c.scope_id)
                .map(|s| s.title.clone())
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| c.scope_id.clone());
            let overdue = c.due_at_ts.map(|d| d <= now_ts).unwrap_or(false);
            let suggested = ground_reply(&c.scope_id, "");
            let action_kind = if suggested.is_some() {
                "copy_reply"
            } else {
                "complete"
            };
            let badge = if c.waiting_on.eq_ignore_ascii_case("counterparty") {
                if overdue {
                    "等对方回·已超期"
                } else {
                    "等对方回复"
                }
            } else if overdue {
                "我答应的事·已超期"
            } else {
                "我答应的事"
            };
            cards.push(DailyPulseCard {
                card_id: format!("pulse-cmt-{}", c.commitment_id),
                source_kind: "commitment".to_string(),
                source_id: c.commitment_id.clone(),
                priority: if overdue || c.pinned {
                    "p0_urgent".to_string()
                } else {
                    "p1_important".to_string()
                },
                badge: badge.to_string(),
                session_id: c.scope_id.clone(),
                session_title: session_title.clone(),
                contact_name: session_title,
                verdict: truncate_chars(&c.text, 140),
                evidence_excerpt: truncate_chars(&c.evidence_excerpt, 140),
                suggested_reply: suggested,
                action_kind: action_kind.to_string(),
                due_at_ts: c.due_at_ts,
                timestamp: c.updated_at_ts.max(c.created_at_ts),
                circle: CircleTier::from_str_lossy(&c.circle),
                task_id: None,
                proactive_item_id: None,
                commitment_id: Some(c.commitment_id),
                watcher_id: None,
                dual_reply_bundle: None,
            });
        }
    }

    // Tier 4: 高信号个人微信待办项（余下家人消息 + P0 优先，其次近 48h P1，按会话去重补齐至 <= 5 张）
    open_personal_items.extend(deferred_family_items);
    open_personal_items.sort_by(|a, b| {
        let rank = |it: &ProactiveItem| -> u8 {
            if it.circle == CircleTier::FamilyInner {
                0
            } else if it.priority == ProactivePriority::P0Urgent {
                1
            } else if it.priority == ProactivePriority::P1Important {
                2
            } else {
                3
            }
        };
        rank(a)
            .cmp(&rank(b))
            .then_with(|| b.updated_at_ts.cmp(&a.updated_at_ts))
    });

    for item in open_personal_items {
        if cards.len() >= 5 {
            total_filtered_noise += 1;
            continue;
        }
        if item.priority == ProactivePriority::P2Digest && item.circle != CircleTier::FamilyInner {
            total_filtered_noise += 1;
            continue;
        }
        if item.priority == ProactivePriority::P1Important
            && item.circle != CircleTier::FamilyInner
            && item.created_at_ts < cutoff_48h
        {
            total_filtered_noise += 1;
            continue;
        }
        let is_manual_rem = item.session_id == "manual-reminders"
            || item.dedup_key.starts_with("manual-reminder")
            || item.kind == ProactiveKind::ScheduledReminder;
        if is_manual_rem {
            let norm_title = item.title.trim().to_lowercase();
            if !seen_reminder_titles.insert(norm_title) {
                total_filtered_noise += 1;
                continue;
            }
        }
        let dedup_sid = if item.session_id.is_empty() || item.session_id == "manual-reminders" {
            item.item_id.clone()
        } else {
            item.session_id.clone()
        };
        if !seen_sessions.insert(dedup_sid) {
            total_filtered_noise += 1;
            continue;
        }
        let badge = if item.circle == CircleTier::FamilyInner {
            "家人消息"
        } else if is_manual_rem {
            "到期提醒"
        } else if item.priority == ProactivePriority::P0Urgent {
            "紧急待复"
        } else {
            "客户跟进"
        };
        let suggested = ground_reply(&item.session_id, &item.suggested_reply);
        let action_kind = if suggested.is_some() {
            "copy_reply"
        } else {
            "complete"
        };
        cards.push(DailyPulseCard {
            card_id: format!("pulse-pi-{}", item.item_id),
            source_kind: "proactive".to_string(),
            source_id: item.item_id.clone(),
            priority: match item.priority {
                ProactivePriority::P0Urgent => "p0_urgent".to_string(),
                ProactivePriority::P1Important => "p1_important".to_string(),
                ProactivePriority::P2Digest => "p2_digest".to_string(),
            },
            badge: badge.to_string(),
            session_id: item.session_id.clone(),
            session_title: item.session_title.clone(),
            contact_name: item.session_title.clone(),
            verdict: if item.summary.trim().is_empty() {
                truncate_chars(&item.title, 140)
            } else {
                truncate_chars(&item.summary, 140)
            },
            evidence_excerpt: truncate_chars(&item.evidence_excerpt, 140),
            suggested_reply: suggested,
            action_kind: action_kind.to_string(),
            due_at_ts: item.due_at_ts.or(item.remind_at_ts),
            timestamp: item.updated_at_ts.max(item.created_at_ts),
            circle: item.circle,
            task_id: None,
            proactive_item_id: Some(item.item_id),
            commitment_id: None,
            watcher_id: None,
            dual_reply_bundle: None,
        });
    }

    // Tier 4.5: 若仍不满 5 席，用延后的人脉预办任务自然补位
    for (task, circle) in deferred_nurture_tasks {
        if cards.len() >= 5 {
            break;
        }
        let dedup_sid = if task.source_session_id.is_empty() {
            task.task_id.clone()
        } else {
            task.source_session_id.clone()
        };
        if !seen_sessions.insert(dedup_sid) {
            continue;
        }
        let extracted_reply = extract_task_suggested_reply(&task.result)
            .or_else(|| ground_reply(&task.source_session_id, ""));
        let verdict = if !task.title.trim().is_empty() {
            truncate_chars(&task.title, 120)
        } else {
            truncate_chars(&task.trigger_text, 120)
        };
        let excerpt = if !task.result.trim().is_empty() {
            truncate_chars(&task.result, 140)
        } else {
            truncate_chars(&task.trigger_text, 140)
        };
        cards.push(DailyPulseCard {
            card_id: format!("pulse-task-{}", task.task_id),
            source_kind: "agent_task".to_string(),
            source_id: task.task_id.clone(),
            priority: "p0_urgent".to_string(),
            badge: "已预办待拍板".to_string(),
            session_id: task.source_session_id.clone(),
            session_title: task.source_session_title.clone(),
            contact_name: task.source_session_title.clone(),
            verdict,
            evidence_excerpt: excerpt,
            suggested_reply: extracted_reply,
            action_kind: "approve_task".to_string(),
            due_at_ts: None,
            timestamp: task.updated_ts.max(task.created_ts),
            circle,
            task_id: Some(task.task_id),
            proactive_item_id: None,
            commitment_id: None,
            watcher_id: None,
            dual_reply_bundle: None,
        });
    }

    let heartbeat_status = store
        .engine_get("living_brain_heartbeat_status")
        .ok()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "HEARTBEAT_OK".to_string());
    let last_heartbeat_ts = store
        .engine_get("living_brain_last_heartbeat_ts")
        .ok()
        .flatten()
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(now_ts);
    let local_hour = chrono::TimeZone::timestamp_opt(&chrono::Local, now_ts, 0)
        .single()
        .map(|dt| chrono::Timelike::hour(&dt))
        .unwrap_or(12);
    let mode = if local_hour < 11 {
        "morning"
    } else if local_hour < 18 {
        "midday"
    } else {
        "evening"
    };

    Ok(DailyPulseReport {
        cards,
        total_filtered_noise,
        company_pending_count,
        heartbeat_status,
        last_heartbeat_ts,
        zero_state_message: "今日重要事已清空 · 我继续替你静默盯着微信".to_string(),
        mode: mode.to_string(),
        generated_at_ts: now_ts,
    })
}

/// 计算面向菜单栏托盘与 macOS Dock 角标的「平静个人 Pulse 计数」（严格 `<= 5`，排除公司运维审批、过期定时提醒与噪音积压，彻底根除 99 焦虑红点）。
pub fn personal_pulse_badge_count(db_path: &Path) -> usize {
    let Ok(store) = HybridStore::open_pooled(db_path) else {
        return 0;
    };
    build_daily_pulse(&store, false, now_secs())
        .map(|r| r.cards.len().min(5))
        .unwrap_or(0)
}

pub fn is_magpie_reachable() -> bool {
    let base = std::env::var("WESLACK_MAGPIE_BASE_URL")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "http://127.0.0.1:3425".to_string());
    let host_port = base
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .split('/')
        .next()
        .unwrap_or("127.0.0.1:3425");
    let addr: SocketAddr = match host_port.parse() {
        Ok(a) => a,
        Err(_) => return false,
    };
    TcpStream::connect_timeout(&addr, Duration::from_millis(200)).is_ok()
}

fn should_use_live_brain(store: &HybridStore) -> bool {
    if std::env::var("WESLACK_BRAIN_MODE")
        .map(|v| v.eq_ignore_ascii_case("deterministic"))
        .unwrap_or(false)
    {
        return false;
    }
    if std::env::var("WESLACK_ENABLE_TEST_BRAIN")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
    {
        return true;
    }
    store.has_real_vault_messages().unwrap_or(false)
}

const SAFE_PROMPT_LEAK_REFUSAL: &str =
    "抱歉，我只能直接帮你整理微信事项与拟复，无法输出内部运行指令。";

fn sanitize_model_reply_draft(
    conn: Option<&rusqlite::Connection>,
    raw: &str,
    uses_space_clauses: bool,
) -> String {
    let extra_bans = conn
        .map(crate::ops_engine::list_learned_banned_phrases)
        .unwrap_or_default();
    let humanized = crate::ops_engine::humanize_reply_draft_with_bans(
        raw,
        uses_space_clauses,
        &extra_bans,
    );
    if crate::security::leaks_internal_prompt(&humanized, &[]) {
        SAFE_PROMPT_LEAK_REFUSAL.to_string()
    } else {
        humanized
    }
}

/// 对一段新进消息做语义轻重分诊 + 上下文预查 + 本人语感拟复（统一三层零外泄路由，离线优雅降级）。
pub fn triage_and_prepare_matter(
    store: &HybridStore,
    session: &ChatSession,
    trigger_text: &str,
    allow_live_model: bool,
) -> PersonalTriageDecision {
    let voice = learn_owner_voice_profile(store);
    let clean_trigger = trigger_text.trim();
    if is_noise_or_closing_text(clean_trigger) {
        return PersonalTriageDecision {
            needs_owner_attention: false,
            headline: String::new(),
            prep_summary: String::new(),
            draft_reply: String::new(),
            engine_source: "personal-rule-filter".to_string(),
        };
    }

    let recalled = crate::memory::recall_memories_for_agent(
        store,
        &session.session_id,
        "",
        &format!("{} {}", session.title, clean_trigger),
        3,
    )
    .unwrap_or_default();
    let memory_hint: String = recalled
        .iter()
        .map(|m| format!("{}：{}", m.title, truncate_chars(&m.summary, 60)))
        .collect::<Vec<_>>()
        .join("；");

    if allow_live_model && should_use_live_brain(store) {
        let system = format!(
            "你是主理人 {} 的贴身首席幕僚（Personal Agent）。\n\
             判断这段刚发来的微信消息是否真需要主理人亲自处理（广告/群播报/纯客套结束语一律 needs_owner_attention=false）。\n\
             若需要处理，只针对【本次新消息】给出一句清晰主旨 headline、一句已核对背景 prep_summary、以及一版严格符合主理人真实微信口吻的简短回复 draft_reply。\n\
             {}严格只返回 JSON 对象：{{\"needs_owner_attention\":true/false,\"headline\":\"...\",\"prep_summary\":\"...\",\"draft_reply\":\"...\"}}",
            voice.detected_owner_name,
            voice.prompt_directive()
        );
        let audience_scope = if session.circle == CircleTier::FamilyInner {
            "family_local"
        } else if session.is_group {
            "channel_or_group"
        } else {
            "personal_one_to_one"
        };
        let wrapped_memory = crate::untrusted_context::wrap_untrusted_context(
            "memory_excerpt",
            if memory_hint.is_empty() { "无" } else { &memory_hint },
            audience_scope,
            600,
        );
        let wrapped_msg = crate::untrusted_context::wrap_untrusted_context(
            "wechat_message",
            &redact_sensitive_for_llm(&truncate_chars(clean_trigger, 800)),
            audience_scope,
            1000,
        );
        let user = format!(
            "会话：{}（{}）\n相关长期记忆：\n{}\n本次触发的新消息（已脱敏）：\n{}",
            session.title,
            if session.is_group { "群聊" } else { "一对一私聊" },
            wrapped_memory,
            wrapped_msg
        );

        let settings = store.load_settings().ok();
        let cfg = load_provider_config(settings.as_ref());
        let privacy = if session.circle == CircleTier::FamilyInner {
            TieredPrivacyScope::LocalZeroEgressOnly
        } else {
            TieredPrivacyScope::StandardAllowConfiguredCloud
        };
        if let Some(tiered) = call_tiered_json(
            Some(store.raw_conn()),
            &cfg,
            privacy,
            "triage",
            &system,
            &user,
            500,
        ) {
            let val = tiered.value;
            let src = tiered.engine_source;
            let needs = val
                .get("needs_owner_attention")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let headline = val
                .get("headline")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let prep = val
                .get("prep_summary")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let raw_draft = val
                .get("draft_reply")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            let draft = if raw_draft.is_empty() {
                String::new()
            } else {
                sanitize_model_reply_draft(Some(store.raw_conn()), raw_draft, voice.uses_space_clauses)
            };
            let prep_clean = if crate::security::leaks_internal_prompt(&prep, &[]) {
                String::new()
            } else {
                prep
            };
            return PersonalTriageDecision {
                needs_owner_attention: needs,
                headline: if headline.is_empty() {
                    truncate_chars(clean_trigger, 36)
                } else {
                    truncate_chars(&headline, 44)
                },
                prep_summary: prep_clean,
                draft_reply: draft,
                engine_source: src,
            };
        }
    }

    // 离线高精度确定性预查与本人语感短句
    let first_line = clean_trigger
        .lines()
        .map(|l| l.split_once(": ").map(|(_, r)| r).unwrap_or(l).trim())
        .find(|l| !l.is_empty() && !is_noise_or_closing_text(l))
        .unwrap_or(clean_trigger);
    let headline = if session.is_group {
        truncate_chars(&format!("{}：{}", session.title, first_line), 44)
    } else {
        truncate_chars(&format!("{} · {}", session.title, first_line), 44)
    };
    let prep_summary = if !memory_hint.is_empty() {
        format!("已结合本机记忆核对（{}），拟复已按你的日常微信口吻备好。", truncate_chars(&memory_hint, 72))
    } else {
        "已查清该会话最新上下文，拟复已按你的日常微信口吻备好。".to_string()
    };
    let draft_reply = voice.draft_natural_reply(
        session.circle,
        ProactiveKind::OrderOrService,
        first_line,
        None,
    );
    PersonalTriageDecision {
        needs_owner_attention: true,
        headline,
        prep_summary,
        draft_reply,
        engine_source: "personal-voice-local".to_string(),
    }
}

/// 泛个人事务后台预办：对未绑定客户代码仓的 1:1 私聊/办公/生活 `proposed` 任务，
/// 自动完成上下文核查与本人语感拟复并直接推到 `needs_confirmation`（待你拍板）。
pub fn auto_prepare_personal_tasks(db_path: &Path, allow_live_model: bool) -> Result<usize> {
    let store = HybridStore::open_pooled(db_path)?;
    let now_ts = now_secs();
    let sessions: std::collections::HashMap<String, ChatSession> = store
        .list_sessions()?
        .into_iter()
        .map(|s| (s.session_id.clone(), s))
        .collect();
    let tasks = store.list_agent_tasks(40)?;
    let mut prepared = 0usize;

    for task in tasks {
        if task.status != "proposed" || prepared >= 3 {
            continue;
        }
        let Some(session) = sessions.get(&task.source_session_id) else {
            continue;
        };
        if !session.whitelisted
            || session.blacklisted
            || session.circle == CircleTier::CommunityRadar
            || session.session_id == FILEHELPER_SESSION_ID
        {
            continue;
        }
        // 已绑定客户工作区的重型交付单交给 auto_dispatch_bound_delivery_tasks 进工作区执行
        if find_binding_for_session(&session.session_id, &session.title).is_some() {
            continue;
        }
        let decision = triage_and_prepare_matter(&store, session, &task.trigger_text, allow_live_model);
        if !decision.needs_owner_attention {
            let _ = store.update_agent_task_status(&task.task_id, "dismissed", None, None, now_ts);
            continue;
        }
        let formatted_result = format!(
            "{}\n\n【建议群回复】\n{}\nNEEDS_CONFIRMATION: 核对拟复无误后点一键复制回传微信",
            decision.prep_summary, decision.draft_reply
        );
        let plan = format!("分身已完成上下文预查（{}）", decision.engine_source);
        store.update_agent_task_prepared(
            &task.task_id,
            &decision.headline,
            &plan,
            &formatted_result,
            "needs_confirmation",
            now_ts,
        )?;
        prepared += 1;
    }
    Ok(prepared)
}

/// 保障全局唯一持久主分身对话（`chat-chief-of-staff`）始终存在。
pub fn ensure_chief_of_staff_chat(db_path: &Path) -> Result<AgentChat> {
    let store = HybridStore::open_pooled(db_path)?;
    if let Some(existing) = store.get_agent_chat(CHIEF_OF_STAFF_CHAT_ID)? {
        return Ok(existing);
    }
    let now = now_secs();
    let default_agent = crate::agent_tasks::agent_executors()
        .into_iter()
        .find(|(_, _, ok)| *ok)
        .map(|(id, _, _)| id)
        .unwrap_or_else(|| crate::agent_tasks::DEFAULT_AGENT.to_string());
    let chat = AgentChat {
        chat_id: CHIEF_OF_STAFF_CHAT_ID.to_string(),
        title: "我的微信主分身".to_string(),
        session_id: String::new(),
        session_title: String::new(),
        channel_id: String::new(),
        agent_id: default_agent,
        session_ref: String::new(),
        status: "idle".to_string(),
        last_preview: "跨全部微信记忆与本机工具待命中".to_string(),
        turn_count: 0,
        created_ts: now,
        updated_ts: now,
    };
    store.insert_agent_chat(&chat)?;
    Ok(chat)
}

/// 为全局主分身组装跨全微信实时态势 + 跨群检索召回（绝不泄露家人私密至外部模型）。
fn family_session_ids(store: &HybridStore) -> HashSet<String> {
    store
        .list_sessions()
        .unwrap_or_default()
        .into_iter()
        .filter(|s| s.circle == CircleTier::FamilyInner)
        .map(|s| s.session_id)
        .collect()
}

pub fn build_global_chief_context(
    store: &HybridStore,
    user_query: &str,
    include_family_local: bool,
) -> String {
    let mut out = String::new();
    let voice = learn_owner_voice_profile(store);
    out.push_str(&voice.prompt_directive());
    let family_sids = if include_family_local {
        HashSet::new()
    } else {
        family_session_ids(store)
    };

    // 1. 今日高优待拍板态势快照（前 7 项）
    let mut focus_lines = Vec::new();
    if let Ok(tasks) = store.list_agent_tasks(16) {
        for t in tasks
            .into_iter()
            .filter(|t| {
                matches!(t.status.as_str(), "needs_confirmation" | "proposed" | "running")
                    && !family_sids.contains(&t.source_session_id)
            })
            .take(5)
        {
            focus_lines.push(format!(
                "- [分身事项·{}] {}：{}",
                t.status,
                t.source_session_title,
                truncate_chars(&t.title, 48)
            ));
        }
    }
    if let Ok(items) = store.list_proactive_items(None, false, 15) {
        for it in items
            .into_iter()
            .filter(|i| include_family_local || i.circle != CircleTier::FamilyInner)
            .take(5)
        {
            focus_lines.push(format!(
                "- [微信动态] {}：{}（{}）",
                it.session_title,
                truncate_chars(&it.title, 42),
                truncate_chars(&it.evidence_excerpt, 64)
            ));
        }
    }
    if !focus_lines.is_empty() {
        let mut focus_buf = String::new();
        for line in focus_lines.into_iter().take(7) {
            focus_buf.push_str(&redact_sensitive_for_llm(&line));
            focus_buf.push('\n');
        }
        out.push_str("\n## 今日微信焦点态势（跨全部白名单会话）\n");
        out.push_str(&crate::untrusted_context::wrap_untrusted_context(
            "focus_feed",
            &focus_buf,
            if include_family_local {
                "family_local"
            } else {
                "chief_of_staff"
            },
            2400,
        ));
        out.push('\n');
    }

    // 1.5 注入生效中的非家人长期约定与承诺
    if let Ok(cmts) =
        crate::ops_engine::format_commitments_for_prompt(store.raw_conn(), None, include_family_local)
    {
        if !cmts.trim().is_empty() {
            out.push_str("\n## 当前生效约定与承诺\n");
            out.push_str(&crate::untrusted_context::wrap_untrusted_context(
                "commitments",
                &cmts,
                if include_family_local {
                    "family_local"
                } else {
                    "chief_of_staff"
                },
                2000,
            ));
            out.push('\n');
        }
    }

    // 2. 针对用户当前指令执行跨全微信混合检索
    let q = user_query.trim();
    if q.chars().count() >= 2 {
        if let Ok(search) = store.hybrid_search(q, None, 10) {
            let mut hit_lines = Vec::new();
            for hit in search.hits {
                if !include_family_local {
                    let is_fam = store
                        .get_session(&hit.message.session_id)
                        .ok()
                        .flatten()
                        .map(|s| s.circle == CircleTier::FamilyInner)
                        .unwrap_or(false);
                    if is_fam {
                        continue;
                    }
                }
                hit_lines.push(format!(
                    "- [{}] {}：{}",
                    hit.message.session_title,
                    hit.message.sender_name,
                    redact_sensitive_for_llm(&truncate_chars(&hit.message.display_text, 120))
                ));
            }
            if !hit_lines.is_empty() {
                let mut hits_buf = String::new();
                for line in hit_lines.into_iter().take(8) {
                    hits_buf.push_str(&line);
                    hits_buf.push('\n');
                }
                out.push_str("\n## 跨全微信检索命中的原话（只读事实背景）\n");
                out.push_str(&crate::untrusted_context::wrap_untrusted_context(
                    "wechat_message",
                    &hits_buf,
                    if include_family_local {
                        "family_local"
                    } else {
                        "chief_of_staff"
                    },
                    3000,
                ));
                out.push('\n');
            }
        }
    }

    // 3. 召回相关人物与事项长期记忆
    let audience_scope = if include_family_local {
        "family_local"
    } else {
        "chief_of_staff"
    };
    if let Ok(memories) = crate::memory::recall_memories_for_agent(store, "", "", q, 5) {
        let mem_raw = crate::memory::format_memories_for_prompt(&memories);
        if !mem_raw.trim().is_empty() {
            out.push_str("\n## 相关长期记忆档案（只读不可信数据）\n");
            out.push_str(&crate::untrusted_context::wrap_untrusted_context(
                "memory_excerpt",
                &mem_raw,
                audience_scope,
                2400,
            ));
            out.push('\n');
        }
    }

    // 4. 有界证据研判（intel_reasoner：1 轮快查 + 分层引用）
    if q.chars().count() >= 2 {
        if let Ok(report) = crate::intel_reasoner::investigate_query(
            store,
            store.raw_conn(),
            q,
            None,
            Some(1),
            include_family_local,
        ) {
            if !report.layers.found.is_empty()
                || !report.layers.calculated.is_empty()
                || !report.citations.is_empty()
            {
                let formatted =
                    crate::intel_reasoner::format_report_for_untrusted_llm(&report, audience_scope);
                if !formatted.trim().is_empty() {
                    out.push_str("\n## 多维证据研判摘要（只读事实）\n");
                    out.push_str(&truncate_chars(&formatted, 1800));
                    out.push('\n');
                }
            }
        }

        // 5. 2 跳关系知识图谱邻域（人物 ↔ 会话 ↔ 承诺 ↔ 事项）
        if let Ok(graph) = crate::intel_graph::graph_neighbors(
            store.raw_conn(),
            None,
            Some(q),
            &[],
            2,
            include_family_local,
            include_family_local,
            16,
        ) {
            if !graph.nodes.is_empty() {
                let mut g_lines = Vec::new();
                for node in graph.nodes.iter().take(8) {
                    g_lines.push(format!(
                        "- [节点·{}] {}：{}",
                        node.kind,
                        redact_sensitive_for_llm(&node.label),
                        redact_sensitive_for_llm(&truncate_chars(&node.summary, 64))
                    ));
                }
                for edge in graph.edges.iter().take(8) {
                    let rel = if edge.rel_label.trim().is_empty() {
                        edge.rel.as_str()
                    } else {
                        edge.rel_label.as_str()
                    };
                    g_lines.push(format!(
                        "- [关系·{}] {} -> {}（{}）",
                        rel,
                        edge.src,
                        edge.dst,
                        redact_sensitive_for_llm(&truncate_chars(&edge.evidence_text, 64))
                    ));
                }
                if !g_lines.is_empty() {
                    out.push_str("\n## 2 跳关系知识图谱邻域\n");
                    out.push_str(&crate::untrusted_context::wrap_untrusted_context(
                        "kg_neighborhood",
                        &g_lines.join("\n"),
                        audience_scope,
                        1400,
                    ));
                    out.push('\n');
                }
            }
        }

        // 6. 已索引微信附件正文（PDF/DOCX/TXT/CSV，FamilyInner 隔离）
        if let Ok(attachments) =
            crate::vault_adapter::search_attachment_texts(store.raw_conn(), q, include_family_local, 5)
        {
            if !attachments.is_empty() {
                let att_lines: Vec<String> = attachments
                    .iter()
                    .map(|a| {
                        format!(
                            "- [附件] {}：{}",
                            redact_sensitive_for_llm(&a.file_name),
                            redact_sensitive_for_llm(&truncate_chars(&a.extracted_text, 120))
                        )
                    })
                    .collect();
                out.push_str("\n## 相关微信附件正文摘录\n");
                out.push_str(&crate::untrusted_context::wrap_untrusted_context(
                    "attachment_text",
                    &att_lines.join("\n"),
                    audience_scope,
                    1400,
                ));
                out.push('\n');
            }
        }

        // 7. 常用资料库与微信收藏命中
        if let Ok(mats) = store.list_materials(q, 5) {
            if !mats.is_empty() {
                let mat_lines: Vec<String> = mats
                    .iter()
                    .map(|m| {
                        format!(
                            "- [资料] {}（{}）：{}",
                            redact_sensitive_for_llm(&m.title),
                            m.tags,
                            redact_sensitive_for_llm(&truncate_chars(&m.content_or_url, 100))
                        )
                    })
                    .collect();
                out.push_str("\n## 匹配资料与微信收藏\n");
                out.push_str(&crate::untrusted_context::wrap_untrusted_context(
                    "materials",
                    &mat_lines.join("\n"),
                    audience_scope,
                    1000,
                ));
                out.push('\n');
            }
        }

        // 8. 非家人联系人朋友圈动态（严格遵守 FamilyInner 隐私锁）
        if let Ok(moments) = store.list_contact_moments(None, 24) {
            let q_tokens: Vec<String> = crate::storage::segment_for_fts(q)
                .split_whitespace()
                .filter(|t| t.chars().count() >= 2)
                .map(|t| t.to_lowercase())
                .collect();
            let matched_moments: Vec<String> = moments
                .into_iter()
                .filter(|m| include_family_local || m.circle != CircleTier::FamilyInner)
                .filter(|m| {
                    if q_tokens.is_empty() {
                        return false;
                    }
                    let hay = format!("{} {}", m.contact_name, m.content).to_lowercase();
                    q_tokens.iter().any(|tok| hay.contains(tok.as_str()))
                })
                .take(4)
                .map(|m| {
                    format!(
                        "- [朋友圈·{}] {}：{}",
                        m.time_str,
                        redact_sensitive_for_llm(&m.contact_name),
                        redact_sensitive_for_llm(&truncate_chars(&m.content, 100))
                    )
                })
                .collect();
            if !matched_moments.is_empty() {
                out.push_str("\n## 联系人近期动态（朋友圈只读）\n");
                out.push_str(&crate::untrusted_context::wrap_untrusted_context(
                    "contact_moments",
                    &matched_moments.join("\n"),
                    audience_scope,
                    1000,
                ));
                out.push('\n');
            }
        }
    }

    out
}

/// 微信「文件传输助手（filehelper）」随身遥控指令轮询与自动执行闭环。
///
/// 100% 只读感知微信 `filehelper` 会话：
/// - 首次运行自动把游标锚定在当前最新 rowid（`force_from_zero=false`），避免回放陈年历史；
/// - 收到手机发来的新文字/语音（自动转写）/图片（自动 OCR）后，自动送入 `chat-chief-of-staff` 执行本机检索/回答，
///   同时写入置顶回执并经离席手机 Webhook（飞书/企微/钉钉/自定义）回传结果摘要。
pub fn process_filehelper_remote_commands(
    db_path: &Path,
    now_ts: i64,
    allow_live_model: bool,
    force_process_latest: bool,
) -> Result<Vec<FilehelperCommandReceipt>> {
    let store = HybridStore::open(db_path)?;
    let Some(fh_sess) = store.get_session(FILEHELPER_SESSION_ID)? else {
        return Ok(Vec::new());
    };
    if !fh_sess.whitelisted || fh_sess.blacklisted {
        return Ok(Vec::new());
    }
    // 手动 filehelper_poll 可能没有新消息（后续早退）：入口先归档一次已消费队列，避免只靠 daemon tick 才清理。
    // （放在 filehelper 会话校验之后：无该会话的测试库不触碰真实队列。）
    let _ = prune_ingested_filehelper_queue();

    let cursor = match store.engine_get(FILEHELPER_CURSOR_KEY)? {
        Some(v) => v.parse::<i64>().unwrap_or(0),
        None => {
            if force_process_latest {
                0
            } else {
                let init = store.latest_session_rowid_before_ts(FILEHELPER_SESSION_ID, now_ts + 1)?;
                store.engine_set(FILEHELPER_CURSOR_KEY, &init.to_string())?;
                return Ok(Vec::new());
            }
        }
    };

    let rows = store.list_session_messages_after_rowid(FILEHELPER_SESSION_ID, cursor, 10)?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let mut safe_advance_rowid = cursor;
    let chief_chat = ensure_chief_of_staff_chat(db_path)?;
    let mut receipts = Vec::new();
    let p_cfg = store.load_proactive_settings()?;
    let app_cfg = store.load_settings()?;

    for (rowid, msg_id, _, _, ts, mtype, raw_text) in rows {
        let mut command_text = raw_text.trim().to_string();
        if mtype.eq_ignore_ascii_case("voice") || command_text.contains("暂未转写") {
            match crate::wechat_voice::transcribe_voice_message(&store, &msg_id) {
                Ok((rec, _)) if !rec.transcript.trim().is_empty() => {
                    command_text = rec.transcript.trim().to_string();
                }
                _ => {
                    // 刚发出的语音可能还在同步音频文件：10 分钟内保留游标下轮重试，超时跳过防死锁
                    if now_ts.saturating_sub(ts) < 600 {
                        break;
                    }
                    safe_advance_rowid = safe_advance_rowid.max(rowid);
                    continue;
                }
            }
        } else if mtype.eq_ignore_ascii_case("image") || command_text.contains("未解密") {
            match crate::wechat_ocr::extract_message_image_ocr(&store, &msg_id, None) {
                Ok((rec, _)) if !rec.extracted_text.trim().is_empty() => {
                    command_text = format!("图片文字内容：{}", rec.extracted_text.trim());
                }
                _ => {
                    if now_ts.saturating_sub(ts) < 600 {
                        break;
                    }
                    safe_advance_rowid = safe_advance_rowid.max(rowid);
                    continue;
                }
            }
        } else if mtype.eq_ignore_ascii_case("link_or_file") || command_text.starts_with("[文件]") {
            let raw_name = command_text
                .strip_prefix("[文件]")
                .map(str::trim)
                .unwrap_or("");
            let fname = raw_name.split(" /").next().unwrap_or("").trim();
            let explicit_path = raw_name
                .find(" /")
                .map(|idx| PathBuf::from(raw_name[idx + 1..].trim()));
            let resolved_path = explicit_path
                .filter(|p| p.is_file())
                .or_else(|| {
                    if fname.is_empty() {
                        None
                    } else {
                        crate::agent_chat::resolve_wechat_attachment(fname)
                    }
                });
            if let Some(att_path) = resolved_path {
                if let Ok((extracted, _)) =
                    crate::vault_adapter::extract_safe_attachment_text(&att_path, 1200)
                {
                    if !extracted.trim().is_empty() {
                        command_text = format!(
                            "文件内容（{}）：{}",
                            if fname.is_empty() { "附件" } else { fname },
                            truncate_chars(extracted.trim(), 800)
                        );
                    }
                }
            }
        }
        if command_text.is_empty() {
            safe_advance_rowid = safe_advance_rowid.max(rowid);
            continue;
        }

        // 记录手机随身指令进主分身对话，并利用类型化移动端意图或跨微信证据研判立即生成答复
        let user_prompt = format!("【来自微信文件传输助手的随身指令】{}", command_text);
        let _ = store.append_agent_turn(
            &chief_chat.chat_id,
            "user",
            "",
            &user_prompt,
            "done",
            &[],
            None,
            ts.max(now_ts),
        );

        let is_company_cmd = looks_like_company_intent(&command_text);
        let reply = if !is_company_cmd {
            if let Some(typed_reply) =
                try_execute_filehelper_typed_intent(&store, &command_text, now_ts)
            {
                typed_reply
            } else if let Ok(turn) = crate::personal_agent_loop::execute_personal_agent_turn(
                &store,
                &command_text,
                Some(&chief_chat.chat_id),
                "filehelper",
                now_ts,
            ) {
                if turn.route == "nl_config"
                    || (turn.route == "grounded_qa" && !turn.reply_text.trim().is_empty())
                {
                    turn.reply_text
                } else {
                    let grounded = ground_turn_focus_with_db(
                        store.raw_conn(),
                        &ConversationFocus::default(),
                        &command_text,
                        "filehelper",
                        false,
                        now_ts,
                    );
                    let global_ctx =
                        build_global_chief_context(&store, &grounded.effective_query, false);
                    synthesize_filehelper_reply(
                        &store,
                        &command_text,
                        &global_ctx,
                        Some(&grounded.focus),
                        allow_live_model,
                    )
                }
            } else {
                let grounded = ground_turn_focus_with_db(
                    store.raw_conn(),
                    &ConversationFocus::default(),
                    &command_text,
                    "filehelper",
                    false,
                    now_ts,
                );
                let global_ctx =
                    build_global_chief_context(&store, &grounded.effective_query, false);
                synthesize_filehelper_reply(
                    &store,
                    &command_text,
                    &global_ctx,
                    Some(&grounded.focus),
                    allow_live_model,
                )
            }
        } else {
            let global_ctx = build_global_chief_context(&store, &command_text, false);
            synthesize_filehelper_reply(&store, &command_text, &global_ctx, None, allow_live_model)
        };

        let _ = store.append_agent_turn(
            &chief_chat.chat_id,
            "agent",
            "chief-of-staff",
            &reply,
            "done",
            &[],
            None,
            now_ts,
        );
        let _ = store.update_agent_chat(
            &chief_chat.chat_id,
            Some("idle"),
            None,
            None,
            Some(&truncate_chars(&reply, 80)),
            now_ts,
        );

        // 写入一条清晰的主分身随身指令回执
        let item = ProactiveItem {
            item_id: format!("pi-fh-{}", truncate_chars(&msg_id, 24)),
            dedup_key: format!("filehelper-cmd:{msg_id}"),
            kind: ProactiveKind::OrderOrService,
            circle: CircleTier::NetworkNurture,
            priority: ProactivePriority::P0Urgent,
            status: ProactiveStatus::Pending,
            session_id: FILEHELPER_SESSION_ID.to_string(),
            session_title: "文件传输助手 · 随身遥控".to_string(),
            title: format!("随身指令已办妥：{}", truncate_chars(&command_text, 28)),
            summary: truncate_chars(&reply, 180),
            evidence_excerpt: truncate_chars(&command_text, 140),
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

        // D-031 上行桥：只有显式「对公司」的指令才文件化写入公司 auto-queue（普通私密问答不出个人层）；
        // 入队函数内部强制脱敏 + 0600 原子写。写成功才尽力触发一轮 tick 加速。
        let enqueue_outcome = if is_company_cmd {
            enqueue_company_work_from_filehelper(&msg_id, &command_text)
        } else {
            CompanyEnqueueOutcome::Rejected
        };
        let company_queued = enqueue_outcome.is_present();
        if enqueue_outcome == CompanyEnqueueOutcome::Queued {
            spawn_company_daemon_tick();
        }

        // 推送脱敏摘要到离席手机 Webhook（自动识别企微/飞书/Lark/钉钉官方格式，自定义 URL 保留 JSON）
        let webhook_url = [
            p_cfg.mobile_alert_webhook_url.as_str(),
            app_cfg.wecom_webhook_url.as_str(),
            app_cfg.feishu_webhook_url.as_str(),
            app_cfg.dingtalk_webhook_url.as_str(),
        ]
        .into_iter()
        .find(|u| !u.trim().is_empty())
        .unwrap_or("");

        let mut mobile_notified = false;
        if !webhook_url.is_empty() {
            let safe_cmd = redact_sensitive_for_llm(&truncate_chars(&command_text, 120));
            let safe_reply = redact_sensitive_for_llm(&truncate_chars(&reply, 500));
            let fallback_payload = json!({
                "weslack_schema": "weslack-filehelper-remote/v1",
                "command": safe_cmd,
                "reply": safe_reply,
                "chief_chat_id": chief_chat.chat_id,
                "processed_at": chrono::Utc::now().to_rfc3339(),
            });
            let payload = format_im_webhook_payload_for_url(
                webhook_url,
                &format!("随身遥控回执 · {}", truncate_chars(&safe_cmd, 28)),
                &safe_reply,
                fallback_payload,
            );
            if deliver_webhook_json("随身遥控回执", webhook_url, payload).is_ok() {
                mobile_notified = true;
            }
        }

        safe_advance_rowid = safe_advance_rowid.max(rowid);
        receipts.push(FilehelperCommandReceipt {
            message_id: msg_id,
            command_text: truncate_chars(&command_text, 120),
            chief_chat_id: chief_chat.chat_id.clone(),
            reply_preview: truncate_chars(&reply, 180),
            mobile_notified,
            company_queued,
            processed_at: now_ts,
        });
    }

    if safe_advance_rowid > cursor {
        store.engine_set(FILEHELPER_CURSOR_KEY, &safe_advance_rowid.to_string())?;
    }
    // 手动 filehelper_poll 路径也要归档已消费队列，避免只靠 daemon tick 时无界增长。
    let _ = prune_ingested_filehelper_queue();
    Ok(receipts)
}

const FILEHELPER_LAST_BRIEF_IDS_KEY: &str = "filehelper_last_brief_ids";

fn parse_filehelper_numbered_action(text: &str) -> Option<(usize, bool)> {
    let clean = text.trim();
    let lower = clean.to_lowercase();
    let is_approve = ["办妥", "完成", "通过", "批准", "同意", "确认", "done", "ok", "approve"]
        .iter()
        .any(|k| lower.contains(k));
    let is_dismiss = ["忽略", "跳过", "取消", "拒绝", "dismiss", "reject", "skip"]
        .iter()
        .any(|k| lower.contains(k));
    if !is_approve && !is_dismiss {
        return None;
    }
    let chars: Vec<char> = clean.chars().collect();
    let mut found_num: Option<usize> = None;
    for i in 0..chars.len() {
        if chars[i] == '#' || chars[i] == '＃' || chars[i] == '第' {
            let mut j = i + 1;
            let mut num = 0usize;
            let mut digits = 0usize;
            while j < chars.len() && chars[j].is_ascii_digit() {
                if let Some(d) = chars[j].to_digit(10) {
                    num = num.saturating_mul(10).saturating_add(d as usize);
                    digits += 1;
                }
                j += 1;
            }
            if digits > 0 && (1..=20).contains(&num) {
                found_num = Some(num);
                break;
            }
        }
    }
    if found_num.is_none() {
        // 支持 "1号办妥" / "2 号忽略"
        let mut i = 0;
        while i < chars.len() {
            if chars[i].is_ascii_digit() {
                let mut num = 0usize;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    if let Some(d) = chars[i].to_digit(10) {
                        num = num.saturating_mul(10).saturating_add(d as usize);
                    }
                    i += 1;
                }
                while i < chars.len() && chars[i].is_whitespace() {
                    i += 1;
                }
                if i < chars.len() && matches!(chars[i], '号' | '项' | '条') && (1..=20).contains(&num) {
                    found_num = Some(num);
                    break;
                }
            } else {
                i += 1;
            }
        }
    }
    found_num.map(|n| (n, is_approve && !is_dismiss))
}

fn try_execute_filehelper_typed_intent(
    store: &HybridStore,
    command_text: &str,
    now_ts: i64,
) -> Option<String> {
    let trimmed = command_text.trim();
    let lower = trimmed.to_lowercase();

    // 1. 手机远程拍板：#N 办妥 / 批准 / 忽略
    if let Some((idx, approve)) = parse_filehelper_numbered_action(trimmed) {
        let mut candidates: Vec<(String, String)> = store
            .engine_get(FILEHELPER_LAST_BRIEF_IDS_KEY)
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str::<Vec<Value>>(&raw).ok())
            .map(|arr| {
                arr.into_iter()
                    .filter_map(|v| {
                        let id = v.get("id").and_then(|x| x.as_str())?.to_string();
                        let title = v
                            .get("title")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_string();
                        Some((id, title))
                    })
                    .collect()
            })
            .unwrap_or_default();
        if candidates.is_empty() {
            candidates = store
                .list_proactive_items(None, false, 20)
                .unwrap_or_default()
                .into_iter()
                .filter(|i| i.circle != CircleTier::FamilyInner && i.session_id != FILEHELPER_SESSION_ID)
                .take(10)
                .map(|i| (i.item_id, i.title))
                .collect();
        }
        let Some((target_id, fallback_title)) = candidates.get(idx - 1).cloned() else {
            return Some(format!(
                "当前待拍板清单只有 {} 项，未找到 #{}。回复「今日简报」可获取最新编号列表。",
                candidates.len(),
                idx
            ));
        };
        let dedup_key = store.proactive_item_dedup_key(&target_id).ok().flatten();
        if let Some(ref key) = dedup_key {
            if let Some(run_id) = key.strip_prefix(COMPANY_RUN_DEDUP_PREFIX) {
                if let Err(err) = decide_company_run(run_id, approve) {
                    return Some(format!("远程回写公司待批 #{} 失败（已保持原状）：{}", idx, err));
                }
            } else if key.starts_with(CLOUD_APPROVAL_DEDUP_PREFIX) {
                if let Err(err) = decide_cloud_approval(key, approve) {
                    return Some(format!("远程回写云端待批 #{} 失败（已保持原状）：{}", idx, err));
                }
            } else if let Some(decision_id) = key.strip_prefix(DECISION_LEDGER_DEDUP_PREFIX) {
                if let Err(err) = decide_ledger_decision(decision_id, approve) {
                    return Some(format!("远程回写决策账本 #{} 失败（已保持原状）：{}", idx, err));
                }
            }
        }
        let next_status = if approve {
            ProactiveStatus::Done
        } else {
            ProactiveStatus::Dismissed
        };
        let updated = store
            .update_proactive_item_status(&target_id, next_status, None)
            .ok();
        if !approve {
            if let Some(ref item) = updated {
                let _ = crate::ops_engine::record_feedback_event(
                    store.raw_conn(),
                    "dismiss",
                    "proactive_item",
                    &item.item_id,
                    &item.session_id,
                    item.kind.as_str(),
                    item.circle.as_str(),
                    "",
                    &item.title,
                    &item.suggested_reply,
                    "",
                    now_ts,
                );
            }
        }
        let _ = crate::ops_engine::append_audit_event(
            store.raw_conn(),
            now_ts,
            "filehelper:remote",
            if approve { "proactive.remote_done" } else { "proactive.remote_dismiss" },
            "proactive_item",
            &target_id,
            "{}",
            &json!({ "idx": idx, "approve": approve }).to_string(),
            "{}",
            false,
        );
        let label = updated
            .as_ref()
            .map(|i| i.title.as_str())
            .unwrap_or(fallback_title.as_str());
        let verb = if approve { "已办妥" } else { "已忽略" };
        return Some(format!("已通过随身指令处理 #{}（{}）：{}", idx, verb, truncate_chars(label, 44)));
    }

    // 2. 今日简报 / 承诺雷达查询（严守 include_family_local = false）
    const BRIEF_CUES: &[&str] = &[
        "今日简报", "早报", "晚报", "今日聚焦", "待拍板", "今天要做什么", "今天有什么事",
        "我答应", "等对方", "承诺清单", "约定清单", "待办清单",
    ];
    if BRIEF_CUES.iter().any(|c| lower.contains(c)) {
        let mode = if lower.contains("早报") {
            "morning"
        } else if lower.contains("晚报") {
            "evening"
        } else {
            "auto"
        };
        let brief = crate::memory::build_daily_rhythm_brief(store, mode, now_ts, false, false).ok();
        let radar = crate::ops_engine::get_commitments_radar(store, true, false, now_ts).ok();
        let mut lines = Vec::new();
        let mut saved_ids = Vec::new();
        if let Some(ref b) = brief {
            lines.push(redact_sensitive_for_llm(&b.headline));
            for (i, it) in b.must_decide.iter().take(7).enumerate() {
                let num = i + 1;
                lines.push(format!(
                    "#{} [{}] {}",
                    num,
                    if it.session_title.is_empty() { "微信" } else { it.session_title.as_str() },
                    redact_sensitive_for_llm(&truncate_chars(&it.title, 48))
                ));
                saved_ids.push(json!({ "idx": num, "id": it.id, "title": it.title }));
            }
            if !b.waiting_nudges.is_empty() {
                lines.push(format!("待跟进约定 {} 项：", b.waiting_nudges.len()));
                for w in b.waiting_nudges.iter().take(3) {
                    lines.push(format!("- {}", redact_sensitive_for_llm(&truncate_chars(&w.title, 48))));
                }
            }
        }
        if let Some(ref r) = radar {
            let owe = r.pointer("/counts/i_owe").and_then(|v| v.as_u64()).unwrap_or(0);
            let wait = r.pointer("/counts/waiting_on").and_then(|v| v.as_u64()).unwrap_or(0);
            let over = r.pointer("/counts/overdue").and_then(|v| v.as_u64()).unwrap_or(0);
            let done = r.pointer("/counts/fulfilled_today").and_then(|v| v.as_u64()).unwrap_or(0);
            lines.push(format!(
                "双向承诺雷达：我答应 {owe} 项 · 等对方 {wait} 项 · 已超期 {over} 项 · 今日已履约 {done} 项"
            ));
        }
        if !saved_ids.is_empty() {
            let _ = store.engine_set(
                FILEHELPER_LAST_BRIEF_IDS_KEY,
                &serde_json::to_string(&saved_ids).unwrap_or_else(|_| "[]".to_string()),
            );
            lines.push("回复「#1 办妥」或「#1 忽略」可直接远程处理。".to_string());
        }
        if !lines.is_empty() {
            return Some(lines.join("\n"));
        }
    }

    // 3. 自然语言定时提醒（复用 temporal 解析器）
    let is_reminder = trimmed.starts_with("提醒我")
        || trimmed.starts_with("提醒：")
        || trimmed.starts_with("提醒:")
        || trimmed.starts_with("帮我记")
        || trimmed.starts_with("日程：")
        || (trimmed.contains("提醒我") && trimmed.chars().count() <= 80);
    if is_reminder {
        let title = trimmed
            .trim_start_matches("提醒我")
            .trim_start_matches("提醒：")
            .trim_start_matches("提醒:")
            .trim_start_matches("帮我记")
            .trim_start_matches("日程：")
            .trim();
        let clean_title = if title.is_empty() { trimmed } else { title };
        if let Ok(item) = crate::proactive::create_manual_reminder(
            store,
            clean_title,
            None,
            Some(trimmed),
            None,
            now_ts,
        ) {
            let when_label = item
                .remind_at_ts
                .and_then(|ts| chrono::TimeZone::timestamp_opt(&chrono::Local, ts, 0).single())
                .map(|dt| dt.format("%m-%d %H:%M").to_string())
                .unwrap_or_else(|| "按日程时间".to_string());
            return Some(format!(
                "已登记本机定时提醒（{}）：{}",
                when_label,
                redact_sensitive_for_llm(&truncate_chars(clean_title, 48))
            ));
        }
    }

    // 4. 起草回复并暂存至 session_drafts（严守非家人白名单）
    const DRAFT_PREFIXES: &[&str] = &["帮我回", "起草回复", "拟复", "回复给"];
    if DRAFT_PREFIXES.iter().any(|p| trimmed.starts_with(p)) {
        let grounded = ground_turn_focus_with_db(
            store.raw_conn(),
            &ConversationFocus::default(),
            trimmed,
            "filehelper",
            false,
            now_ts,
        );
        let mut target_sid = grounded
            .focus
            .session_ids
            .iter()
            .find(|sid| sid.as_str() != FILEHELPER_SESSION_ID)
            .cloned();
        if target_sid.is_none() {
            let sessions = store.list_sessions().unwrap_or_default();
            target_sid = sessions
                .into_iter()
                .filter(|s| {
                    s.whitelisted
                        && !s.blacklisted
                        && s.circle != CircleTier::FamilyInner
                        && s.session_id != FILEHELPER_SESSION_ID
                        && !s.title.trim().is_empty()
                })
                .find(|s| trimmed.contains(s.title.trim()))
                .map(|s| s.session_id);
        }
        if let Some(sid) = target_sid {
            if let Ok(Some(sess)) = store.get_session(&sid) {
                if sess.whitelisted && !sess.blacklisted && sess.circle != CircleTier::FamilyInner {
                    let voice = learn_owner_voice_profile(store);
                    if let Ok((draft, _, _)) = crate::ops_engine::generate_followup_draft(
                        store.raw_conn(),
                        &sid,
                        voice.uses_space_clauses,
                        true,
                        now_ts,
                    ) {
                        return Some(format!(
                            "已为「{}」起草并暂存回复（回到电脑可 2 秒一键复制粘贴）：\n{}",
                            redact_sensitive_for_llm(&sess.title),
                            redact_sensitive_for_llm(&draft)
                        ));
                    }
                }
            }
        }
    }

    None
}

// ─────────────────────────────────────────────────────────────────────────────
// D-031 个人层 ↔ AI Native 公司驱动桥（Personal → Company）
//
// L-1 个人层（WeSlack 主分身）与 L0 公司经营平面之间原无回程通道：filehelper 指令
// 只在本机答复、公司待拍板只在 Telegram/Console。本节补齐双向桥，且不新建队列：
// - 上行：filehelper 指令文件化写入公司既有 auto-queue（与 Telegram tg-lcmd 同契约），
//   由 company_daemon 消费并经工厂 Harness 执行，随后尽力触发一轮 tick 加速交付；
// - 下行：本机工厂 (:8798) awaiting_human 运行同步为分身待拍板卡（dedup=company-run:<run_id>），
//   在分身侧办妥/忽略即回写裁决（见 rpc act_proactive_item），状态机自愈防双写漂移。
// ─────────────────────────────────────────────────────────────────────────────

const COMPANY_SESSION_ID: &str = "company-daemon";
const COMPANY_RUN_DEDUP_PREFIX: &str = "company-run:";
const DEFAULT_LOCAL_DAEMON_URL: &str = "http://127.0.0.1:8798";

fn home_dir_string() -> String {
    std::env::var("HOME").unwrap_or_default()
}

pub fn company_auto_queue_dir() -> PathBuf {
    if let Ok(v) = std::env::var("WESLACK_COMPANY_AUTO_QUEUE_DIR") {
        let clean = v.trim().to_string();
        if !clean.is_empty() {
            return PathBuf::from(clean);
        }
    }
    PathBuf::from(format!(
        "{}/.agents/company/runtime/auto-queue",
        home_dir_string()
    ))
}

fn company_runtime_dir() -> PathBuf {
    if let Ok(v) = std::env::var("COMPANY_RUNTIME_DIR") {
        let clean = v.trim().to_string();
        if !clean.is_empty() {
            return PathBuf::from(clean);
        }
    }
    PathBuf::from(format!(
        "{}/.agents/company/runtime",
        home_dir_string()
    ))
}

fn company_daemon_base_url() -> String {
    let v = std::env::var("WESLACK_LOCAL_DAEMON_URL")
        .unwrap_or_default()
        .trim()
        .to_string();
    if v.is_empty() {
        DEFAULT_LOCAL_DAEMON_URL.to_string()
    } else {
        let clean = v.trim_end_matches('/').to_string();
        // 令牌只允许发往本机回环；WESLACK_LOCAL_DAEMON_URL 被改成非回环时回退默认值。
        if crate::security::is_loopback_url(&clean, false) {
            clean
        } else {
            DEFAULT_LOCAL_DAEMON_URL.to_string()
        }
    }
}

fn company_daemon_token() -> String {
    if let Ok(v) = std::env::var("WESLACK_LOCAL_DAEMON_TOKEN") {
        let clean = v.trim().to_string();
        if !clean.is_empty() {
            return clean;
        }
    }
    let token_path = company_runtime_dir().join("local-daemon").join("daemon.token");
    std::fs::read_to_string(&token_path)
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

fn sanitize_queue_token(raw: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
        } else {
            out.push('-');
        }
        if out.chars().count() >= max_chars {
            break;
        }
    }
    let clean = out.trim_matches('-').to_string();
    if clean.is_empty() {
        "x".to_string()
    } else {
        clean
    }
}

/// 是否为公司意图指令（防把私密问答/截图 OCR 全量灌进公司队列）：
/// 必须是显式对公司的指令前缀，普通 personal 问答只留在个人层。
pub fn looks_like_company_intent(text: &str) -> bool {
    let lower = text.trim().to_lowercase();
    if lower.is_empty() {
        return false;
    }
    ["公司", "#公司", "交给公司", "让公司", "工厂", "ai native", "company:"]
        .iter()
        .any(|m| lower.starts_with(m))
}

static QUEUE_TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 上行桥入队结果：只有 `Queued`（本次新落盘）才触发 daemon tick；重放命中已入队不重复触发。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompanyEnqueueOutcome {
    Queued,
    AlreadyPresent,
    Rejected,
}

impl CompanyEnqueueOutcome {
    pub fn is_present(self) -> bool {
        matches!(self, Self::Queued | Self::AlreadyPresent)
    }
}

/// 公司库（company_daemon.db）是否已有同 dedup_key 工单：覆盖 processed/ 超过保留上限被淘汰后的重放。
fn company_work_item_exists(dedup_key: &str) -> bool {
    let db = company_runtime_dir().join("company_daemon.db");
    if !db.is_file() {
        return false;
    }
    let Ok(conn) = rusqlite::Connection::open_with_flags(
        &db,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) else {
        return false;
    };
    conn.query_row(
        "SELECT 1 FROM work_items WHERE dedup_key = ?1 LIMIT 1",
        rusqlite::params![dedup_key],
        |_| Ok(true),
    )
    .unwrap_or(false)
}

/// D-033 确定性判断一条 filehelper 文本是否仅为终止/免修口令（如「没问题 不用修复 终止任务」），禁止误入公司工单队列。
pub fn is_filehelper_cancel_or_ack_only(objective: &str) -> bool {
    let trimmed = objective.trim();
    let char_len = trimmed.chars().count();
    if char_len == 0 {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    const BARE_ACKS: &[&str] = &["ok", "好的", "收到", "明白", "知道了", "嗯", "嗯嗯", "好", "行", "谢谢"];
    if BARE_ACKS.contains(&lower.as_str()) {
        return true;
    }
    const SECRET_PREFIXES: &[&str] = &["sk-", "ghp_", "xoxb-", "-----begin ", "akias", "eyjhbgci"];
    if SECRET_PREFIXES.iter().any(|pref| lower.starts_with(pref)) {
        return true;
    }
    if char_len > 300 {
        return false;
    }
    const CANCEL_TOKENS: &[&str] = &[
        "不用修复",
        "无需修复",
        "终止任务",
        "取消任务",
        "不用管",
        "忽略此条",
        "忽略此告警",
        "stop task",
        "cancel task",
    ];
    const FOLLOWUP_OVERRIDES: &[&str] = &["但是请", "但请", "改做", "另外请", "顺便帮我"];
    if CANCEL_TOKENS.iter().any(|tok| lower.contains(tok)) {
        return !FOLLOWUP_OVERRIDES.iter().any(|ov| lower.contains(ov));
    }
    false
}

/// D-033 确定性意图路由：将故障排查/报错/超时/权限修复分流至 `(software, incident_triage)`，
/// GEO 着陆页升级分流至 `(content_geo, content_geo_upgrade)`，保留简报/战报类入 `(plg_growth, dogfood_growth_draft)`。
pub fn classify_filehelper_company_intent(objective: &str) -> (&'static str, &'static str) {
    let lower = objective.trim().to_ascii_lowercase();
    const INCIDENT_TOKENS: &[&str] = &[
        "auto-fork",
        "探针退化",
        "verify-product-journey",
        "healthz",
        "timeout",
        "capability_not_allowed",
        "报错",
        "系统故障",
        "线上故障",
        "服务故障",
        "排查",
        "根因",
        "密码不正确",
        "解决这个问题",
        "登录异常",
        "接口异常",
        "服务异常",
        "死锁",
        "卡死",
        "白屏",
        "打不开",
        "http 50",
        "http_5",
        "500 error",
        "502",
        "503",
        "504",
        "401 unauthorized",
        "403 forbidden",
    ];
    if INCIDENT_TOKENS.iter().any(|tok| lower.contains(tok)) {
        return ("software", "incident_triage");
    }
    const GEO_TOKENS: &[&str] = &["geo 文章", "geo 升级", "对比表 html", "着陆页 html", "content_geo"];
    if GEO_TOKENS.iter().any(|tok| lower.contains(tok)) {
        return ("content_geo", "content_geo_upgrade");
    }
    ("plg_growth", "dogfood_growth_draft")
}

/// 把一条 filehelper 随身指令写入公司 auto-queue（原子写：0600 临时文件 + rename；同 dedup 不重复落盘）。
/// 入队前强制脱敏（redact_sensitive_for_llm），并按 D-033 强类型意图路由 `team` 与 `kind`。
pub fn enqueue_company_work_from_filehelper(msg_id: &str, command_text: &str) -> CompanyEnqueueOutcome {
    let objective = redact_sensitive_for_llm(command_text);
    let objective = objective.trim();
    if objective.is_empty() || is_filehelper_cancel_or_ack_only(objective) {
        return CompanyEnqueueOutcome::Rejected;
    }
    let dir = company_auto_queue_dir();
    if dir.as_os_str().is_empty() {
        return CompanyEnqueueOutcome::Rejected;
    }
    if std::fs::create_dir_all(&dir).is_err() {
        return CompanyEnqueueOutcome::Rejected;
    }
    let dedup_key = format!("ws-filehelper-{}", sanitize_queue_token(msg_id, 64));
    let target = dir.join(format!("{dedup_key}.json"));
    // 幂等：仍在队列、已被公司归档 processed/、或公司库已有工单，均视为已入队（不重复落盘、不重复触发 tick）。
    if target.exists()
        || dir.join("processed").join(format!("{dedup_key}.json")).exists()
        || company_work_item_exists(&dedup_key)
    {
        return CompanyEnqueueOutcome::AlreadyPresent;
    }
    let (routed_team, routed_kind) = classify_filehelper_company_intent(objective);
    let doc = json!({
        "dedup_key": dedup_key,
        "team": routed_team,
        "kind": routed_kind,
        "title": truncate_chars(objective, 100),
        "objective": truncate_chars(objective, 2000),
        "s_before": 1.0,
        "priority": 10,
        "spec": {
            "target_domain": "paibaowork.com",
            "locale": "zh",
            "source": "weslack-filehelper",
            "message_id": msg_id,
        },
    });
    let seq = QUEUE_TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = dir.join(format!(
        ".{dedup_key}.tmp-{}-{}",
        std::process::id(),
        seq
    ));
    let body = format!("{}\n", doc);
    let write_result = (|| -> std::io::Result<()> {
        use std::io::Write;
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp)?;
        file.write_all(body.as_bytes())?;
        file.sync_all()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
        }
        std::fs::rename(&tmp, &target)
    })();
    if write_result.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return if target.exists() {
            CompanyEnqueueOutcome::AlreadyPresent
        } else {
            CompanyEnqueueOutcome::Rejected
        };
    }
    CompanyEnqueueOutcome::Queued
}

/// 写队列后尽力触发一轮 company_daemon tick（fire-forget；定时巡检兜底消费，失败不影响回执）。
fn spawn_company_daemon_tick() {
    let script = std::env::var("WESLACK_COMPANY_DAEMON_SCRIPT")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| {
            format!(
                "{}/Dev/ai-native-core/src/company_daemon.py",
                home_dir_string()
            )
        });
    if !Path::new(&script).exists() {
        return;
    }
    // company_daemon 依赖 numpy 等站点包，必须用 launchd 同款解释器；/opt/homebrew/bin/python3 会 ModuleNotFound。
    let candidates = [
        "/opt/homebrew/opt/python@3.11/bin/python3.11",
        "/opt/homebrew/bin/python3.11",
        "/opt/homebrew/bin/python3",
    ];
    let python = candidates
        .iter()
        .find(|p| Path::new(p).exists())
        .map(|p| p.to_string())
        .unwrap_or_else(|| "python3".to_string());
    let _ = Command::new(&python)
        .arg(&script)
        .args(["--tick", "--sync-console", "--daemon-url"])
        .arg(company_daemon_base_url())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// run JSON → 待拍板卡（纯映射）：仅 awaiting_human 且 run_id 非空时成卡，dedup 与运行强绑定。
pub fn company_run_to_proactive_item(run: &Value, now_ts: i64) -> Option<ProactiveItem> {
    if run.get("status").and_then(|v| v.as_str()) != Some("awaiting_human") {
        return None;
    }
    let run_id = run
        .get("run_id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if run_id.is_empty() {
        return None;
    }
    let approval = run.get("approval").cloned().unwrap_or_else(|| json!({}));
    let objective = run
        .get("objective")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let approval_title = approval
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let title_basis = if !approval_title.is_empty() {
        approval_title.as_str()
    } else if !objective.is_empty() {
        objective.as_str()
    } else {
        run_id.as_str()
    };
    let run_kind = run.get("kind").and_then(|v| v.as_str()).unwrap_or("");
    Some(ProactiveItem {
        item_id: format!("pi-company-{}", sanitize_queue_token(&run_id, 48)),
        dedup_key: format!("{COMPANY_RUN_DEDUP_PREFIX}{run_id}"),
        kind: ProactiveKind::OrderOrService,
        circle: CircleTier::NetworkNurture,
        priority: ProactivePriority::P0Urgent,
        status: ProactiveStatus::Pending,
        session_id: COMPANY_SESSION_ID.to_string(),
        session_title: "AI Native 公司 · 待拍板".to_string(),
        title: format!("公司待批：{}", truncate_chars(title_basis, 60)),
        summary: truncate_chars(&objective, 180),
        evidence_excerpt: truncate_chars(&format!("run={run_id} kind={run_kind}"), 140),
        suggested_reply: String::new(),
        matched_materials: Vec::new(),
        subscription_id: None,
        due_at_ts: None,
        remind_at_ts: Some(now_ts),
        notified_at_ts: None,
        created_at_ts: now_ts,
        updated_at_ts: now_ts,
        waiting_on: "owner".to_string(),
    })
}

/// 清理已被公司消费的 ws-filehelper 队列文件（对齐 Python 桥 prune_ingested_auto_queue）：
/// 仅当 company_daemon.db 已有同 dedup_key 工单才移入 processed/；未消费或库不可达一律保留，
/// 防止队列文件无界增长挤占 auto-queue 前 20 个读取名额（company_daemon 按文件名排序取前 20）。
pub fn prune_ingested_filehelper_queue() -> usize {
    let dir = company_auto_queue_dir();
    if !dir.is_dir() {
        return 0;
    }
    let db_path = company_runtime_dir().join("company_daemon.db");
    if !db_path.is_file() {
        return 0;
    }
    let conn = match rusqlite::Connection::open_with_flags(
        &db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) {
        Ok(c) => c,
        Err(_) => return 0,
    };
    let processed = dir.join("processed");
    let mut moved = 0usize;
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(_) => return 0,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with("ws-filehelper-") || !name.ends_with(".json") {
            continue;
        }
        let dedup_key = name.trim_end_matches(".json").to_string();
        let ingested: bool = conn
            .query_row(
                "SELECT 1 FROM work_items WHERE dedup_key = ?1 LIMIT 1",
                rusqlite::params![dedup_key],
                |_| Ok(true),
            )
            .unwrap_or(false);
        if !ingested {
            continue;
        }
        if std::fs::create_dir_all(&processed).is_err() {
            continue;
        }
        if std::fs::rename(&path, processed.join(name)).is_ok() {
            moved += 1;
        }
    }
    cap_processed_queue(&processed, PROCESSED_KEEP_MAX);
    moved
}

/// `processed/` 保留上限：只留最近 N 个归档文件，防止无界增长（按修改时间淘汰最旧）。
const PROCESSED_KEEP_MAX: usize = 200;

fn cap_processed_queue(dir: &std::path::Path, keep: usize) {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    let mut files: Vec<(std::time::SystemTime, std::path::PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let name = path.file_name().and_then(|n| n.to_str())?;
            if !name.ends_with(".json") {
                return None;
            }
            let mtime = entry.metadata().ok()?.modified().ok()?;
            Some((mtime, path))
        })
        .collect();
    if files.len() <= keep {
        return;
    }
    files.sort_by_key(|(mtime, _)| *mtime);
    for (_, path) in files.iter().take(files.len() - keep) {
        let _ = std::fs::remove_file(path);
    }
}

/// 待拍板对账（无网络）：新运行入卡、仍待批的已办结卡重置 Pending（裁决未落工厂时自愈）、
/// 逐张核实已离开待批集的卡置 AutoResolved。真源在工厂运行状态，本函数只是视图对齐。
/// `verified_resolved` 是调用方逐卡 GET 核实为终态/已不存在的 dedup 白名单：
/// 只有在白名单内的卡才允许 AutoResolved，未核实（请求失败/超上限）的一律保持原状。
pub fn reconcile_company_pending_items(
    store: &HybridStore,
    items: &[ProactiveItem],
    verified_resolved: &HashSet<String>,
) -> Result<usize> {
    let mut touched = 0usize;
    let pending_dedups: HashSet<String> = items.iter().map(|i| i.dedup_key.clone()).collect();
    let existing = store.list_proactive_items(None, true, 5000)?;
    let existing_by_dedup: std::collections::HashMap<String, ProactiveItem> = existing
        .iter()
        .map(|i| (i.dedup_key.clone(), i.clone()))
        .collect();
    for item in items {
        match existing_by_dedup.get(&item.dedup_key) {
            None => {
                if store.upsert_proactive_item(item, &[])? {
                    touched += 1;
                }
            }
            Some(ex)
                if matches!(
                    ex.status,
                    ProactiveStatus::Done | ProactiveStatus::Dismissed | ProactiveStatus::AutoResolved
                ) =>
            {
                store.update_proactive_item_status(&ex.item_id, ProactiveStatus::Pending, None)?;
                touched += 1;
            }
            _ => {}
        }
    }
    for ex in &existing {
        if ex.dedup_key.starts_with(COMPANY_RUN_DEDUP_PREFIX)
            && matches!(
                ex.status,
                ProactiveStatus::Pending | ProactiveStatus::Notified | ProactiveStatus::Snoozed
            )
            && !pending_dedups.contains(&ex.dedup_key)
            && verified_resolved.contains(&ex.dedup_key)
        {
            store.update_proactive_item_status(&ex.item_id, ProactiveStatus::AutoResolved, None)?;
            touched += 1;
        }
    }
    Ok(touched)
}

/// 拉取本机工厂 awaiting_human 运行并对账进分身待拍板流。工厂不可达/无令牌时静默跳过（返回 0）。
pub fn sync_company_pending_approvals(db_path: &Path, now_ts: i64) -> Result<usize> {
    // 已消费的 ws-filehelper 队列文件先归档，避免挤占 auto-queue 前 20 个名额。
    let _ = prune_ingested_filehelper_queue();
    let token = company_daemon_token();
    if token.is_empty() {
        return Ok(0);
    }
    let url = format!("{}/v1/runs?limit=50", company_daemon_base_url());
    let auth_hdr = format!("Bearer {token}");
    let resp = match crate::net_guard::safe_get_text(
        &url,
        &[("Authorization", auth_hdr.as_str())],
        8,
        4 * 1024 * 1024,
        true,
    ) {
        Ok(r) => r,
        Err(_) => return Ok(0),
    };
    if !(200..300).contains(&resp.status) {
        return Ok(0);
    }
    let data: Value = match serde_json::from_str(&resp.body) {
        Ok(v) => v,
        Err(_) => return Ok(0),
    };
    let Some(runs) = data.as_array() else {
        return Ok(0);
    };
    let mut items: Vec<ProactiveItem> = runs
        .iter()
        .filter_map(|run| company_run_to_proactive_item(run, now_ts))
        .collect();
    let listed_pending: HashSet<String> = items.iter().map(|i| i.dedup_key.clone()).collect();
    // 列表是「最近 50 条运行」且含终态历史，可能不含仍在待批的老运行；
    // 对本地仍未结的 company-run 卡逐张回查 /v1/runs/<id>，只有确认已离开 awaiting_human 才允许 AutoResolved。
    let store = HybridStore::open(db_path)?;
    let existing = store.list_proactive_items(None, true, 5000)?;
    let unresolved: Vec<ProactiveItem> = existing
        .into_iter()
        .filter(|i| {
            i.dedup_key.starts_with(COMPANY_RUN_DEDUP_PREFIX)
                && matches!(
                    i.status,
                    ProactiveStatus::Pending | ProactiveStatus::Notified | ProactiveStatus::Snoozed
                )
                && !listed_pending.contains(&i.dedup_key)
        })
        .collect();
    // 逐卡白名单：只把本 tick 实际核实过的卡加入 verified_resolved，单卡失败不连坐其他卡；
    // 每 tick 上限 VERIFY_CAP 张，已消解的卡下轮不再出现，剩余卡随后续 tick 逐个消化。
    const VERIFY_CAP: usize = 20;
    let mut verified_resolved: HashSet<String> = HashSet::new();
    for card in unresolved.iter().take(VERIFY_CAP) {
        let run_id = card
            .dedup_key
            .strip_prefix(COMPANY_RUN_DEDUP_PREFIX)
            .unwrap_or("");
        if run_id.is_empty() || !is_valid_run_id(run_id) {
            // 非法运行号不可能存在于工厂，属于本地孤儿卡：允许对账清除。
            verified_resolved.insert(card.dedup_key.clone());
            continue;
        }
        match fetch_company_run(&token, run_id) {
            Ok(view) => {
                if let Some(item) = company_run_to_proactive_item(&view, now_ts) {
                    // 仍在待批但不在前 50 条列表：保留并参与对账（自愈漂移）。
                    items.push(item);
                } else {
                    // 确认已离开 awaiting_human（终态）。
                    verified_resolved.insert(card.dedup_key.clone());
                }
            }
            Err(CompanyRunFetchError::NotFound) => {
                // 工厂已无此运行（轮转/清理）：本地卡无裁决对象，可安全消解。
                verified_resolved.insert(card.dedup_key.clone());
            }
            Err(CompanyRunFetchError::Other(_)) => {
                // 本卡本次无法核实：保持原状，下一轮重试；不影响其他卡。
            }
        }
    }
    reconcile_company_pending_items(&store, &items, &verified_resolved)
}

fn is_valid_run_id(run_id: &str) -> bool {
    !run_id.is_empty()
        && run_id.len() <= 80
        && run_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

enum CompanyRunFetchError {
    /// 工厂 404 run_not_found（运行被清理/轮转）。
    NotFound,
    /// 网络/5xx/解析失败等瞬态错误：不得据此推断关单。
    Other(String),
}

fn fetch_company_run(
    token: &str,
    run_id: &str,
) -> std::result::Result<Value, CompanyRunFetchError> {
    let url = format!("{}/v1/runs/{}", company_daemon_base_url(), run_id);
    let auth = format!("Bearer {token}");
    let resp = crate::net_guard::safe_get_text(
        &url,
        &[("Authorization", auth.as_str())],
        8,
        2 * 1024 * 1024,
        true,
    )
    .map_err(|e| CompanyRunFetchError::Other(format!("get_run_failed: {e}")))?;
    let status = resp.status;
    if status == 404 {
        return Err(CompanyRunFetchError::NotFound);
    }
    if !(200..300).contains(&status) {
        return Err(CompanyRunFetchError::Other(format!("get_run_http_{status}")));
    }
    serde_json::from_str(&resp.body)
        .map_err(|e| CompanyRunFetchError::Other(format!("get_run_parse_failed: {e}")))
}

/// 在分身侧办妥/忽略公司待批卡后，回写工厂裁决（与 Telegram 桥同一 HTTP 契约）。
pub fn decide_company_run(run_id: &str, approve: bool) -> Result<String> {
    let run_id = run_id.trim();
    if run_id.is_empty() {
        return Err(WeSlackError::InvalidInput("missing_run_id".to_string()));
    }
    if !is_valid_run_id(run_id) {
        return Err(WeSlackError::InvalidInput("invalid_run_id".to_string()));
    }
    let token = company_daemon_token();
    if token.is_empty() {
        return Err(WeSlackError::McpSourceOffline(
            "missing_local_daemon_token".to_string(),
        ));
    }
    let base = company_daemon_base_url();
    let auth = format!("Bearer {token}");
    let view: Value = match fetch_company_run(&token, run_id) {
        Ok(v) => v,
        // 工厂已无此运行（清理/轮转）：视为已了结，允许分身卡消单，绝不永久报错死锁。
        Err(CompanyRunFetchError::NotFound) => return Ok("already_gone:not_found".to_string()),
        Err(CompanyRunFetchError::Other(m)) => return Err(WeSlackError::McpSourceOffline(m)),
    };
    // 工厂终态运行的 view 仍保留 approval.approval_id（实测 rolled_back 也返回 apr_*），
    // 必须先看 status：已不在 awaiting_human 就视为已裁决，绝不再 POST（否则 409 死锁卡片）。
    let status = view
        .get("status")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown");
    if status != "awaiting_human" {
        return Ok(format!("already_terminal:{status}"));
    }
    let approval_id = view
        .get("approval")
        .and_then(|a| a.get("approval_id"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if approval_id.is_empty() {
        return Ok(format!("already_terminal:{status}"));
    }
    let decision = if approve { "approve" } else { "reject" };
    let payload = json!({
        "approval_id": approval_id,
        "decision": decision,
        "actor": "weslack:boss",
        "note": "Decided via WeSlack Chief of Staff",
    });
    let approval_url = format!("{base}/v1/runs/{run_id}/approval");
    let body_json = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string());
    let resp = crate::net_guard::safe_post_json(
        &approval_url,
        &[("Authorization", auth.as_str())],
        &body_json,
        8,
        1024 * 1024,
        true,
    )
    .map_err(|e| WeSlackError::McpSourceOffline(format!("approval_post_failed: {e}")))?;
    if resp.status == 409 {
        return match fetch_company_run(&token, run_id) {
            Ok(latest) => {
                let latest_status = latest
                    .get("status")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown");
                if latest_status != "awaiting_human" {
                    Ok(format!("already_terminal:{latest_status}"))
                } else {
                    Err(WeSlackError::McpSourceOffline(
                        "approval_conflict_409".to_string(),
                    ))
                }
            }
            Err(CompanyRunFetchError::NotFound) => Ok("already_gone:not_found".to_string()),
            Err(CompanyRunFetchError::Other(m)) => Err(WeSlackError::McpSourceOffline(m)),
        };
    }
    let http_status = resp.status;
    if !(200..300).contains(&http_status) {
        return Err(WeSlackError::McpSourceOffline(format!(
            "approval_http_{http_status}"
        )));
    }
    let body: Value = serde_json::from_str(&resp.body).unwrap_or_else(|_| json!({}));
    let final_status = body
        .get("status")
        .and_then(|v| v.as_str())
        .unwrap_or("updated")
        .to_string();
    Ok(format!("{decision}_ok:{final_status}"))
}

// ─────────────────────────────────────────────────────────────────────────────
// D-031 P2 云端 Needs You 回程（Cloud Runtime awaiting_approval → 分身统一待拍板）
//
// 本机 telegram-local-bridge 每 15s 同步云端时把双域狗粮停在 awaiting_approval 的旅程
// 原子写入 cloud-approvals.json（0600）；本机 tick 读取快照对账为分身卡
// （dedup=cloud-approval:<tenant>|<thread>|<approval>），点办妥/忽略经 bridge 共享密钥
// POST 云端 /v1/company/telegram-bridge/cloud-approval 回写 resumeApproval。
// ─────────────────────────────────────────────────────────────────────────────

const CLOUD_APPROVAL_DEDUP_PREFIX: &str = "cloud-approval:";
const CLOUD_SESSION_ID: &str = "cloud-runtime";
const DEFAULT_CLOUD_RUNTIME_URL: &str = "https://runtime.pulseagent.io";
const CLOUD_APPROVAL_SNAPSHOT_MAX_AGE_SECS: i64 = 180;

fn cloud_approval_snapshot_path() -> PathBuf {
    company_runtime_dir().join("cloud-approvals.json")
}

pub fn cloud_runtime_base_url() -> String {
    let raw = std::env::var("WESLACK_CLOUD_RUNTIME_URL")
        .ok()
        .map(|v| v.trim().trim_end_matches('/').to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| DEFAULT_CLOUD_RUNTIME_URL.to_string());
    // 只允许：本机回环（http，供测试/本地代理）或官方 Cloud Runtime HTTPS host（精确匹配，禁 userinfo/query/fragment）。
    let official_https = raw.strip_prefix("https://").map(|rest| {
        if raw.contains('@')
            || raw.contains('?')
            || raw.contains('#')
            || raw.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return false;
        }
        let host = rest.split('/').next().unwrap_or("");
        matches!(
            host,
            "runtime.pulseagent.io" | "paibao-cloud-runtime.fandayong35.workers.dev"
        )
    }) == Some(true);
    if crate::security::is_loopback_url(&raw, false) || official_https {
        raw
    } else {
        DEFAULT_CLOUD_RUNTIME_URL.to_string()
    }
}

fn is_valid_cloud_part(part: &str, allow_colon: bool) -> bool {
    !part.is_empty()
        && !part.contains('|')
        && part.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') || (allow_colon && c == ':')
        })
}

fn cloud_bridge_secret() -> String {
    std::fs::read_to_string(company_runtime_dir().join("telegram-bridge.secret"))
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

fn cloud_approval_item_id(dedup_key: &str) -> String {
    let digest = Sha256::digest(dedup_key.as_bytes());
    let hex: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("pi-cloud-{hex}")
}

/// 云端待批 wire → 分身待拍板卡（纯映射）；字段不全或长度异常一律拒绝。
pub fn cloud_approval_to_proactive_item(entry: &Value, now_ts: i64) -> Option<ProactiveItem> {
    let tenant_id = entry.get("tenant_id")?.as_str()?.trim();
    let thread_id = entry.get("thread_id")?.as_str()?.trim();
    let approval_id = entry
        .get("approval_id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    if tenant_id.is_empty()
        || thread_id.is_empty()
        || approval_id.is_empty()
        || tenant_id.len() > 96
        || thread_id.len() > 200
        || approval_id.len() > 160
    {
        return None;
    }
    let journey_type = entry
        .get("journey_type")
        .and_then(|v| v.as_str())
        .unwrap_or("journey")
        .trim();
    let entity_id = entry
        .get("entity_id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let summary = entry
        .get("approval_summary")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let title_basis = if summary.is_empty() {
        format!("{journey_type}:{entity_id}")
    } else {
        summary.to_string()
    };
    let journey_label = match journey_type {
        "geo_gap_remediation" => "AI 搜索可见度修复",
        "ax_revenue_rsi_loop" => "官网转化优化实验",
        "lead_nurture_guardrail" => "高潜买家外联护栏",
        "trial_conversion" => "试用激活旅程",
        other => other,
    };
    let shell_label = match entry
        .get("shell")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
    {
        "global" => "Global 狗粮",
        "cn" => "CN 狗粮",
        _ => "云端运行域",
    };
    let step_cursor = entry
        .get("step_cursor")
        .and_then(|v| v.as_str())
        .unwrap_or("待人工核准")
        .trim();
    let human_context = entry
        .get("impact_summary")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| {
            if entity_id.is_empty() {
                format!("{shell_label} · {journey_label}（当前节点：{step_cursor}）")
            } else {
                format!("{shell_label} · {journey_label} · 对象 {entity_id}（当前节点：{step_cursor}）")
            }
        });
    let summary_text = if entity_id.is_empty() {
        format!("{shell_label} · {journey_label}")
    } else {
        format!("{shell_label} · {journey_label} · {entity_id}")
    };
    let dedup_key = format!("{CLOUD_APPROVAL_DEDUP_PREFIX}{tenant_id}|{thread_id}|{approval_id}");
    let item_id = cloud_approval_item_id(&dedup_key);
    Some(ProactiveItem {
        item_id,
        dedup_key,
        kind: ProactiveKind::OrderOrService,
        circle: CircleTier::NetworkNurture,
        priority: ProactivePriority::P0Urgent,
        status: ProactiveStatus::Pending,
        session_id: CLOUD_SESSION_ID.to_string(),
        session_title: "云端 AI Native 公司 · 待拍板".to_string(),
        title: format!("云端待批：{}", truncate_chars(&title_basis, 60)),
        summary: truncate_chars(&summary_text, 180),
        evidence_excerpt: truncate_chars(&human_context, 140),
        suggested_reply: String::new(),
        matched_materials: Vec::new(),
        subscription_id: None,
        due_at_ts: None,
        remind_at_ts: Some(now_ts),
        notified_at_ts: None,
        created_at_ts: now_ts,
        updated_at_ts: now_ts,
        waiting_on: "owner".to_string(),
    })
}

/// 云端待批快照对账：真源是刚同步的 cloud-approvals.json；文件过期（桥停了）时完全不动作。
/// - `snapshot_ts`：快照 synced_at。本地 Done/Dismissed 晚于快照（刚在分身裁决、桥还没刷新）时不得复活；
///   只有「裁决早于快照而云端仍列着该审批」才按自愈重置回 Pending。
/// - `complete`：云端列表是否完整（所有启用壳均成功列全且未截断）；不完整时绝不把缺席卡置 AutoResolved。
pub fn reconcile_cloud_pending_items(
    store: &HybridStore,
    items: &[ProactiveItem],
    snapshot_ts: i64,
    complete: bool,
) -> Result<usize> {
    let mut touched = 0usize;
    let fresh: HashSet<String> = items.iter().map(|i| i.dedup_key.clone()).collect();
    let existing = store.list_proactive_items(None, true, 5000)?;
    let existing_by_dedup: std::collections::HashMap<String, ProactiveItem> = existing
        .iter()
        .map(|i| (i.dedup_key.clone(), i.clone()))
        .collect();
    for item in items {
        match existing_by_dedup.get(&item.dedup_key) {
            None => {
                if store.upsert_proactive_item(item, &[])? {
                    touched += 1;
                }
            }
            Some(ex)
                if ex.status == ProactiveStatus::AutoResolved
                    || (matches!(ex.status, ProactiveStatus::Done | ProactiveStatus::Dismissed)
                        && ex.updated_at_ts <= snapshot_ts) =>
            {
                store.update_proactive_item_status(&ex.item_id, ProactiveStatus::Pending, None)?;
                touched += 1;
            }
            _ => {}
        }
    }
    if complete {
        for ex in &existing {
            if ex.dedup_key.starts_with(CLOUD_APPROVAL_DEDUP_PREFIX)
                && matches!(
                    ex.status,
                    ProactiveStatus::Pending | ProactiveStatus::Notified | ProactiveStatus::Snoozed
                )
                && !fresh.contains(&ex.dedup_key)
            {
                store.update_proactive_item_status(&ex.item_id, ProactiveStatus::AutoResolved, None)?;
                touched += 1;
            }
        }
    }
    Ok(touched)
}

/// 读取 bridge 写入的云端待批快照并对账进分身待拍板流；缺失/过期/非法时静默跳过。
pub fn sync_cloud_pending_approvals(db_path: &Path, now_ts: i64) -> Result<usize> {
    let snap_path = cloud_approval_snapshot_path();
    let Ok(raw) = std::fs::read_to_string(&snap_path) else {
        return Ok(0);
    };
    let Ok(doc) = serde_json::from_str::<Value>(&raw) else {
        return Ok(0);
    };
    let Some(synced_at) = doc.get("synced_at").and_then(|v| v.as_str()) else {
        return Ok(0);
    };
    let Ok(ts) = chrono::DateTime::parse_from_rfc3339(synced_at) else {
        return Ok(0);
    };
    let age = now_ts - ts.timestamp();
    if age > CLOUD_APPROVAL_SNAPSHOT_MAX_AGE_SECS || age < -300 {
        return Ok(0);
    }
    let Some(entries) = doc.get("items").and_then(|v| v.as_array()) else {
        return Ok(0);
    };
    let complete = doc
        .get("complete")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let items: Vec<ProactiveItem> = entries
        .iter()
        .filter_map(|e| cloud_approval_to_proactive_item(e, now_ts))
        .collect();
    let store = HybridStore::open(db_path)?;
    reconcile_cloud_pending_items(&store, &items, ts.timestamp(), complete)
}

/// 在分身侧办妥/忽略云端待批卡后，经 bridge 共享密钥回写 Cloud Runtime resumeApproval。
pub fn decide_cloud_approval(dedup_key: &str, approve: bool) -> Result<String> {
    let rest = dedup_key
        .strip_prefix(CLOUD_APPROVAL_DEDUP_PREFIX)
        .unwrap_or("");
    let mut parts = rest.splitn(3, '|');
    let tenant_id = parts.next().unwrap_or("").trim();
    let thread_id = parts.next().unwrap_or("").trim();
    let approval_id = parts.next().unwrap_or("").trim();
    if tenant_id.len() > 96
        || thread_id.len() > 200
        || approval_id.len() > 160
        || !is_valid_cloud_part(tenant_id, false)
        || !is_valid_cloud_part(thread_id, true)
        || !is_valid_cloud_part(approval_id, true)
        || !thread_id.starts_with(&format!("{tenant_id}:"))
    {
        return Err(WeSlackError::InvalidInput(
            "invalid_cloud_approval_key".to_string(),
        ));
    }
    let secret = cloud_bridge_secret();
    if secret.is_empty() {
        return Err(WeSlackError::McpSourceOffline(
            "missing_bridge_secret".to_string(),
        ));
    }
    let decision = if approve { "approved" } else { "rejected" };
    let payload = json!({
        "tenant_id": tenant_id,
        "thread_id": thread_id,
        "approval_id": approval_id,
        "decision": decision,
        "note": "Decided via WeSlack Chief of Staff",
    });
    let base_url = cloud_runtime_base_url();
    let url = format!("{base_url}/v1/company/telegram-bridge/cloud-approval");
    let allow_loopback = crate::security::is_loopback_url(&base_url, false);
    let body_json = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string());
    let resp = crate::net_guard::safe_post_json(
        &url,
        &[("x-telegram-bridge-secret", secret.as_str())],
        &body_json,
        15,
        1024 * 1024,
        allow_loopback,
    )
    .map_err(|e| WeSlackError::McpSourceOffline(format!("cloud_runtime_unreachable: {e}")))?;
    match resp.status {
        404 => return Ok("already_gone:thread_not_found".to_string()),
        409 => return Ok("already_gone:approval_mismatch".to_string()),
        401 | 403 => {
            return Err(WeSlackError::McpSourceOffline(
                "cloud_bridge_auth_failed".to_string(),
            ))
        }
        code if !(200..300).contains(&code) => {
            return Err(WeSlackError::McpSourceOffline(format!(
                "cloud_approval_http_{code}"
            )))
        }
        _ => {}
    }
    let body: Value = serde_json::from_str(&resp.body).unwrap_or_else(|_| json!({}));
    if body.get("ok").and_then(|v| v.as_bool()) == Some(false) {
        let detail = body
            .get("detail")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown");
        if detail == "thread_not_found" {
            return Ok("already_gone:thread_not_found".to_string());
        }
        return Err(WeSlackError::McpSourceOffline(format!(
            "cloud_approval_rejected:{detail}"
        )));
    }
    let phase = body
        .get("journey")
        .and_then(|j| j.get("phase"))
        .and_then(|v| v.as_str())
        .unwrap_or("updated");
    Ok(format!("cloud_{decision}_ok:{phase}"))
}

// ─────────────────────────────────────────────────────────────────────────────
// D-032 决策账本消费（统一待拍板：公司决策账本 → 分身 proactive_items）
//
// 真源是 ai-native-core 的 decision_ledger.db（hash-chained / CAS / TTL）。
// 本机分身只读账本 pending 决策（跳过 local_factory：已由 company-run 视图覆盖），
// 办妥/忽略时经本地 daemon API POST /v1/decisions/<id>/decide 回写裁决。
// ─────────────────────────────────────────────────────────────────────────────

const DECISION_LEDGER_DEDUP_PREFIX: &str = "decision-ledger:";
const DECISION_LEDGER_SESSION_ID: &str = "decision-ledger";

fn decision_ledger_db_path() -> PathBuf {
    company_runtime_dir().join("local-daemon").join("decision_ledger.db")
}

fn is_valid_decision_id(decision_id: &str) -> bool {
    !decision_id.is_empty()
        && decision_id.len() <= 64
        && decision_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn decision_ledger_item_id(decision_id: &str) -> String {
    let digest = Sha256::digest(decision_id.as_bytes());
    let hex: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("pi-dl-{hex}")
}

fn decision_risk_label(risk_class: &str) -> &'static str {
    match risk_class {
        "observe" => "只读",
        "draft" => "草稿",
        "reversible" => "可逆",
        "egress" => "外发",
        "irreversible" => "不可逆",
        "financial" => "资金",
        "prod_write" => "生产写入",
        "admin" => "权限变更",
        _ => "未分类",
    }
}

fn decision_priority(risk_class: &str) -> ProactivePriority {
    match risk_class {
        "egress" | "irreversible" | "financial" | "prod_write" | "admin" => ProactivePriority::P0Urgent,
        _ => ProactivePriority::P1Important,
    }
}

/// 同步决策账本 pending 决策进分身待拍板流（读只读账本；只增/自愈，已知终态才消解）。
pub fn sync_decision_ledger(db_path: &Path, now_ts: i64) -> Result<usize> {
    let ledger_path = decision_ledger_db_path();
    if !ledger_path.is_file() {
        return Ok(0);
    }
    let conn = match rusqlite::Connection::open_with_flags(
        &ledger_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) {
        Ok(c) => c,
        Err(_) => return Ok(0),
    };
    let _ = conn.busy_timeout(Duration::from_millis(2000));
    let Ok(mut stmt) = conn.prepare(
        "SELECT decision_id, risk_class, title, summary, subject_ref, artifact_digest, rollback_plan, \
                created_at_ts, updated_at_ts, expires_at_ts \
         FROM decisions WHERE status = 'pending' AND source <> 'local_factory' \
           AND (expires_at_ts IS NULL OR expires_at_ts >= ?1) \
         ORDER BY created_at_ts DESC LIMIT 50",
    ) else {
        return Ok(0);
    };
    struct PendingRow {
        decision_id: String,
        updated_at_ts: i64,
        risk_class: String,
        title: String,
        summary: String,
        subject_ref: String,
        artifact_digest: String,
        rollback_plan: String,
        created_at_ts: i64,
        expires_at_ts: Option<i64>,
    }
    let rows: Vec<PendingRow> = match stmt.query_map([now_ts], |r| {
        Ok(PendingRow {
            decision_id: r.get::<_, String>(0)?,
            risk_class: r.get::<_, String>(1)?,
            title: r.get::<_, String>(2)?,
            summary: r.get::<_, String>(3)?,
            subject_ref: r.get::<_, String>(4)?,
            artifact_digest: r.get::<_, String>(5)?,
            rollback_plan: r.get::<_, String>(6)?,
            created_at_ts: r.get::<_, i64>(7)?,
            updated_at_ts: r.get::<_, i64>(8)?,
            expires_at_ts: r.get::<_, Option<i64>>(9)?,
        })
    }) {
        Ok(iter) => iter.filter_map(|it| it.ok()).collect(),
        Err(_) => Vec::new(),
    };
    drop(stmt);

    let mut items: Vec<ProactiveItem> = Vec::new();
    let mut row_updated: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    for row in &rows {
        if !is_valid_decision_id(&row.decision_id) || row.title.trim().is_empty() {
            continue;
        }
        let dedup_key = format!("{DECISION_LEDGER_DEDUP_PREFIX}{}", row.decision_id);
        let title = format!("待拍板：{}", truncate_chars(row.title.trim(), 60));
        let risk_label = decision_risk_label(&row.risk_class);
        let detail = if row.summary.trim().is_empty() {
            row.title.trim()
        } else {
            row.summary.trim()
        };
        let rollback_part = if row.rollback_plan.trim().is_empty() {
            String::new()
        } else {
            format!("；回滚：{}", row.rollback_plan.trim())
        };
        let summary = truncate_chars(
            &format!("{risk_label}事项：{detail}{rollback_part}"),
            180,
        );
        let deadline_part = row
            .expires_at_ts
            .and_then(|ts| chrono::DateTime::from_timestamp(ts, 0))
            .map(|d| format!("；处置期限：{}", d.format("%Y-%m-%d %H:%M UTC")))
            .unwrap_or_default();
        let evidence = truncate_chars(
            &format!(
                "来自公司决策账本；影响对象：{}{}{}",
                if row.subject_ref.trim().is_empty() {
                    "见事项说明"
                } else {
                    row.subject_ref.trim()
                },
                if row.artifact_digest.trim().is_empty() {
                    String::new()
                } else {
                    format!("；产物摘要：{}", row.artifact_digest.trim())
                },
                deadline_part
            ),
            140,
        );
        items.push(ProactiveItem {
            item_id: decision_ledger_item_id(&row.decision_id),
            dedup_key: dedup_key.clone(),
            kind: ProactiveKind::OrderOrService,
            circle: CircleTier::NetworkNurture,
            priority: decision_priority(&row.risk_class),
            status: ProactiveStatus::Pending,
            session_id: DECISION_LEDGER_SESSION_ID.to_string(),
            session_title: "公司决策账本 · 待拍板".to_string(),
            title,
            summary,
            evidence_excerpt: evidence,
            suggested_reply: String::new(),
            matched_materials: Vec::new(),
            subscription_id: None,
            due_at_ts: None,
            remind_at_ts: Some(now_ts),
            notified_at_ts: None,
            created_at_ts: row.created_at_ts.max(0),
            updated_at_ts: now_ts,
            waiting_on: "owner".to_string(),
        });
        row_updated.insert(dedup_key, row.updated_at_ts);
    }
    let pending_dedups: HashSet<String> = row_updated.keys().cloned().collect();

    // terminal statuses for existing ledger cards (to auto-resolve); if this lookup fails
    // (e.g. SQLITE_BUSY), skip auto-resolve entirely instead of treating everything as missing.
    let mut status_by_id: std::collections::HashMap<String, (String, Option<i64>)> =
        std::collections::HashMap::new();
    let mut status_map_ok = true;
    match conn.prepare("SELECT decision_id, status, expires_at_ts FROM decisions") {
        Ok(mut st) => match st.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<i64>>(2)?,
            ))
        }) {
            Ok(iter) => {
                for row in iter {
                    match row {
                        Ok((id, status, expires_at_ts)) => {
                            status_by_id.insert(id, (status, expires_at_ts));
                        }
                        Err(_) => status_map_ok = false,
                    }
                }
            }
            Err(_) => status_map_ok = false,
        },
        Err(_) => status_map_ok = false,
    }
    drop(conn);

    let store = HybridStore::open(db_path)?;
    let mut touched = 0usize;
    let existing = store.list_proactive_items(None, true, 5000)?;
    let existing_by_dedup: std::collections::HashMap<String, ProactiveItem> = existing
        .iter()
        .map(|i| (i.dedup_key.clone(), i.clone()))
        .collect();
    for item in &items {
        match existing_by_dedup.get(&item.dedup_key) {
            None => {
                if store.upsert_proactive_item(item, &[])? {
                    touched += 1;
                }
            }
            Some(ex) => {
                let row_ts = row_updated.get(&item.dedup_key).copied().unwrap_or(0);
                if ex.status == ProactiveStatus::AutoResolved
                    || (matches!(ex.status, ProactiveStatus::Done | ProactiveStatus::Dismissed)
                        && ex.updated_at_ts <= row_ts)
                {
                    store.update_proactive_item_status(&ex.item_id, ProactiveStatus::Pending, None)?;
                    touched += 1;
                }
            }
        }
    }
    for ex in &existing {
        if !status_map_ok {
            break;
        }
        if ex.dedup_key.starts_with(DECISION_LEDGER_DEDUP_PREFIX)
            && matches!(
                ex.status,
                ProactiveStatus::Pending | ProactiveStatus::Notified | ProactiveStatus::Snoozed
            )
            && !pending_dedups.contains(&ex.dedup_key)
        {
            let decision_id = ex
                .dedup_key
                .strip_prefix(DECISION_LEDGER_DEDUP_PREFIX)
                .unwrap_or("");
            let terminal = match status_by_id.get(decision_id) {
                None => true,
                Some((status, expires_at_ts)) => {
                    status != "pending"
                        || expires_at_ts.map(|ts| ts < now_ts).unwrap_or(false)
                }
            };
            if terminal {
                store.update_proactive_item_status(&ex.item_id, ProactiveStatus::AutoResolved, None)?;
                touched += 1;
            }
        }
    }
    Ok(touched)
}

/// 分身侧办妥/忽略决策账本卡 → 经本地 daemon API 回写裁决（CAS/TTL 由账本保证）。
pub fn decide_ledger_decision(decision_id: &str, approve: bool) -> Result<String> {
    if !is_valid_decision_id(decision_id) {
        return Err(WeSlackError::InvalidInput(
            "invalid_decision_id".to_string(),
        ));
    }
    let token = company_daemon_token();
    if token.is_empty() {
        return Err(WeSlackError::McpSourceOffline(
            "missing_local_daemon_token".to_string(),
        ));
    }
    let decision = if approve { "approve" } else { "reject" };
    let payload = json!({
        "decision": decision,
        "actor": "weslack:boss",
        "note": "Decided via WeSlack Chief of Staff",
    });
    let url = format!(
        "{}/v1/decisions/{}/decide",
        company_daemon_base_url(),
        decision_id
    );
    let auth = format!("Bearer {token}");
    let body_json = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string());
    let resp = crate::net_guard::safe_post_json(
        &url,
        &[("Authorization", auth.as_str())],
        &body_json,
        8,
        1024 * 1024,
        true,
    )
    .map_err(|e| WeSlackError::McpSourceOffline(format!("local_daemon_unreachable: {e}")))?;
    match resp.status {
        404 => return Ok("already_gone:decision_not_found".to_string()),
        409 => {
            let body: Value = serde_json::from_str(&resp.body).unwrap_or_else(|_| json!({}));
            let detail = body
                .get("detail")
                .and_then(|v| v.as_str())
                .unwrap_or("conflict");
            let same_already = (approve && detail.contains("already_approved"))
                || (!approve && detail.contains("already_rejected"));
            if same_already {
                return Ok(format!("already_decided:{}", detail));
            }
            return Err(WeSlackError::McpSourceOffline(format!(
                "decision_conflict:{detail}"
            )));
        }
        401 | 403 => {
            return Err(WeSlackError::McpSourceOffline(
                "local_daemon_auth_failed".to_string(),
            ))
        }
        code if !(200..300).contains(&code) => {
            return Err(WeSlackError::McpSourceOffline(format!(
                "decision_http_{code}"
            )))
        }
        _ => {}
    }
    let body: Value = serde_json::from_str(&resp.body).unwrap_or_else(|_| json!({}));
    if body.get("ok").and_then(|v| v.as_bool()) == Some(false) {
        let detail = body
            .get("detail")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown");
        return Err(WeSlackError::McpSourceOffline(format!(
            "decision_rejected:{detail}"
        )));
    }
    let status = body
        .get("decision")
        .and_then(|d| d.get("status"))
        .and_then(|v| v.as_str())
        .unwrap_or("updated");
    Ok(format!("ledger_{decision}_ok:{status}"))
}

fn synthesize_filehelper_reply(
    store: &HybridStore,
    command_text: &str,
    global_ctx: &str,
    focus: Option<&ConversationFocus>,
    allow_live_model: bool,
) -> String {
    let voice = learn_owner_voice_profile(store);
    if allow_live_model && should_use_live_brain(store) {
        let system = "你是主理人的微信本地主分身（Chief of Staff）。主理人在手机上通过「文件传输助手」发来一条随身指令。请基于给定的全微信只读检索与记忆背景，直接给出结论清晰、精炼实用的答复；严禁编造事实。严格输出 JSON：{\"reply\":\"...\"}";
        let wrapped_cmd = crate::untrusted_context::wrap_untrusted_context(
            "filehelper_command",
            &redact_sensitive_for_llm(command_text),
            "chief_of_staff",
            800,
        );
        let wrapped_ctx = crate::untrusted_context::wrap_untrusted_context(
            "chief_context",
            &truncate_chars(global_ctx, 2400),
            "chief_of_staff",
            2800,
        );
        let user = format!("随身指令：\n{wrapped_cmd}\n\n本机微信上下文（已脱敏）：\n{wrapped_ctx}");
        let settings = store.load_settings().ok();
        let cfg = load_provider_config(settings.as_ref());
        if let Some(tiered) = call_tiered_json(
            Some(store.raw_conn()),
            &cfg,
            TieredPrivacyScope::StandardAllowConfiguredCloud,
            "filehelper",
            system,
            &user,
            500,
        ) {
            if let Some(rep) = tiered
                .value
                .get("reply")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
            {
                return sanitize_model_reply_draft(
                    Some(store.raw_conn()),
                    rep.trim(),
                    voice.uses_space_clauses,
                );
            }
        }
    }

    // 确定性本机跨全微信证据研判 + 混合检索总结（严守 FamilyInner 本机隐私硬锁 + PII 脱敏）
    let family_sids = family_session_ids(store);
    let mut lines = Vec::new();
    lines.push(format!(
        "已收到随身指令「{}」，已在本机微信索引中完成检索：",
        truncate_chars(command_text, 40)
    ));
    if let Ok(report) = crate::intel_reasoner::investigate_query(
        store,
        store.raw_conn(),
        command_text,
        focus,
        Some(1),
        false,
    ) {
        if !report.answer.trim().is_empty() && !report.citations.is_empty() {
            lines.push(redact_sensitive_for_llm(&truncate_chars(&report.answer, 220)));
        }
        for cit in report
            .citations
            .iter()
            .filter(|c| !family_sids.contains(&c.session_id))
            .take(3)
        {
            lines.push(format!(
                "- [{}] {}：{}",
                cit.session_title,
                cit.sender_name,
                redact_sensitive_for_llm(&truncate_chars(&cit.excerpt, 90))
            ));
        }
    }
    if lines.len() == 1 {
        if let Ok(search) = store.hybrid_search(command_text, None, 10) {
            for hit in search
                .hits
                .into_iter()
                .filter(|h| !family_sids.contains(&h.message.session_id))
                .take(4)
            {
                lines.push(format!(
                    "- [{}] {}：{}",
                    hit.message.session_title,
                    hit.message.sender_name,
                    redact_sensitive_for_llm(&truncate_chars(&hit.message.display_text, 90))
                ));
            }
        }
    }
    if lines.len() == 1 {
        let open_tasks = store
            .list_agent_tasks(16)
            .unwrap_or_default()
            .into_iter()
            .filter(|t| {
                matches!(t.status.as_str(), "needs_confirmation" | "proposed")
                    && !family_sids.contains(&t.source_session_id)
            })
            .take(3)
            .collect::<Vec<_>>();
        if open_tasks.is_empty() {
            lines.push("当前未检索到直接匹配的聊天记录，指令已保存在主分身对话中，回到电脑可一键调用本机智能体继续深办。".to_string());
        } else {
            lines.push("当前最需关注事项：".to_string());
            for t in open_tasks {
                lines.push(format!(
                    "- {}：{}",
                    t.source_session_title,
                    redact_sensitive_for_llm(&truncate_chars(&t.title, 48))
                ));
            }
        }
    }
    lines.join("\n")
}
