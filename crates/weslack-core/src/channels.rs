use crate::error::{Result, WeSlackError};
use crate::models::{
    AnchorType, CandidateChannelHint, ChannelAnchor, ChannelBindOp, ChannelKind, ChatSession,
    CircleTier, ContactEntry, MessageSpan, NormalizedMessage, ProposedChannelDraft,
    SessionRoutingMode, VirtualChannel, VisibilityLane, FAMILY_PRIVATE_CHANNEL_ID,
    TRIAGE_INBOX_CHANNEL_ID,
};
use crate::storage::HybridStore;
use regex::Regex;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::OnceLock;

/// 公共/平台/工具域名排除表：永不当作客户主域名硬锚点，防止误建假客户频道。
const TOOL_DOMAIN_DENYLIST: &[&str] = &[
    "weixin.qq.com",
    "qq.com",
    "qlogo.cn",
    "qpic.cn",
    "meeting.tencent.com",
    "paibaowork.com",
    "geoz.com.cn",
    "feishu.cn",
    "larksuite.com",
    "notion.so",
    "google.com",
    "baidu.com",
    "yandex.com",
    "yandex.ru",
    "bing.com",
    "migadu.com",
    "workbuddy.host",
    "miit.gov.cn",
    "faiusr.com",
    "fkw.com",
    "github.com",
    "localhost",
    "weslack.example",
    "linkedin.com",
    "youtube.com",
    "facebook.com",
    "instagram.com",
    "tiktok.com",
    "twitter.com",
    "x.com",
    "openai.com",
    "chatgpt.com",
    "apple.com",
    "icloud.com",
    "aliyun.com",
    "cloudflare.com",
];

const FILE_EXT_DENYLIST: &[&str] = &[
    "pdf", "xlsx", "xls", "docx", "doc", "pptx", "ppt", "png", "jpg", "jpeg", "gif", "webp",
    "zip", "rar", "7z", "dat", "db", "txt", "md", "json", "csv", "html", "htm", "mp4", "mp3",
    "wav", "m4a", "silk",
];

const GENERIC_FILE_PREFIXES: &[&str] = &[
    "demo", "test", "final", "quote", "report", "wechat", "file", "copy", "doc", "image", "img",
    "temp", "draft", "index", "readme", "data",
];

const PARTNER_ROLE_HINTS: &[&str] = &[
    "合作伙伴",
    "渠道",
    "代理",
    "销售",
    "同事",
    "内部",
    "助理",
    "合伙人",
    "伙伴",
];

const PARTNER_OPS_KEYWORDS: &[&str] = &[
    "老员工",
    "官司",
    "代理资格",
    "返点",
    "佣金",
    "分成",
    "企业邮箱",
    "登录账号",
    "初始密码",
    "公司简介",
    "报价手册",
    "取消他们的代理",
];

#[derive(Debug, Clone, Default)]
pub struct ExtractedMessageSignals {
    pub domains: Vec<String>,
    pub files: Vec<String>,
    pub file_prefixes: Vec<String>,
    pub external_people: Vec<String>,
    pub is_voice_call: bool,
    pub has_anaphoric_ref: bool,
    pub trailing_clarifier_stem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum EntitySig {
    KnownChannel(String),
    NewDomain(String),
}

#[derive(Debug, Clone)]
struct AnnotatedMsg {
    msg: NormalizedMessage,
    signals: ExtractedMessageSignals,
    sig: Option<EntitySig>,
    matched_reason: Option<String>,
}

/// 从单条消息中抽取企业域名、文件名/前缀、合并转发外部联系人、通话标记与后置消歧短语。
pub fn extract_message_signals(
    msg: &NormalizedMessage,
    excluded_people: &HashSet<String>,
) -> ExtractedMessageSignals {
    static URL_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static BARE_DOMAIN_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static FILE_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static FWD_PAIR_RE: OnceLock<Option<Regex>> = OnceLock::new();
    static QUOTE_AT_RE: OnceLock<Option<Regex>> = OnceLock::new();

    let url_re = URL_RE.get_or_init(|| {
        Regex::new(r"(?i)https?://([a-z0-9][a-z0-9.-]*\.[a-z]{2,16})").ok()
    });
    let bare_re = BARE_DOMAIN_RE.get_or_init(|| {
        Regex::new(r"(?i)(?:^|[^a-z0-9@._/-])([a-z0-9][a-z0-9-]{1,40}\.(?:com\.cn|com|cn|io|ai|net|org|co|hk|de|jp|uk|us|eu))(?:[^a-z0-9.-]|$)").ok()
    });
    let file_re = FILE_RE.get_or_init(|| {
        Regex::new(r"(?i)([A-Za-z0-9\u4e00-\u9fff._-]{2,72}\.(?:pdf|xlsx?|docx?|pptx?|zip|csv))")
            .ok()
    });
    let fwd_pair_re = FWD_PAIR_RE.get_or_init(|| {
        Regex::new(r"([A-Za-z][A-Za-z0-9 ._-]{1,26}|[\u4e00-\u9fff]{2,10})和([^\s的]{2,24})的聊天记录")
            .ok()
    });
    let quote_at_re = QUOTE_AT_RE.get_or_init(|| Regex::new(r"引用\s*@([^:：\s]{2,20})").ok());

    let text = &msg.display_text;
    let mut domains_set = BTreeSet::new();
    if let Some(re) = url_re {
        for cap in re.captures_iter(text) {
            if let Some(m) = cap.get(1) {
                if let Some(dom) = normalize_customer_domain(m.as_str()) {
                    domains_set.insert(dom);
                }
            }
        }
    }
    if let Some(re) = bare_re {
        for cap in re.captures_iter(text) {
            if let Some(m) = cap.get(1) {
                if let Some(dom) = normalize_customer_domain(m.as_str()) {
                    domains_set.insert(dom);
                }
            }
        }
    }

    let mut files_set = BTreeSet::new();
    let mut prefixes_set = BTreeSet::new();
    if let Some(re) = file_re {
        for cap in re.captures_iter(text) {
            if let Some(m) = cap.get(1) {
                let fname = m.as_str().trim().to_string();
                files_set.insert(fname.clone());
                if let Some(prefix) = extract_file_prefix(&fname) {
                    prefixes_set.insert(prefix);
                }
            }
        }
    }

    let mut people_set = BTreeSet::new();
    if let Some(re) = fwd_pair_re {
        for cap in re.captures_iter(text) {
            for idx in [1usize, 2usize] {
                if let Some(m) = cap.get(idx) {
                    let cand = clean_person_name(m.as_str());
                    if is_valid_external_person(&cand, excluded_people) {
                        people_set.insert(cand);
                    }
                }
            }
        }
    }
    if let Some(re) = quote_at_re {
        for cap in re.captures_iter(text) {
            if let Some(m) = cap.get(1) {
                let cand = clean_person_name(m.as_str());
                if is_valid_external_person(&cand, excluded_people) {
                    people_set.insert(cand);
                }
            }
        }
    }

    let is_voice_call = text.contains("[通话")
        || text.contains("通话时长")
        || text.contains("[语音通话]")
        || msg.msg_type == "call";
    let has_anaphoric_ref = text.contains("他们")
        || text.contains("这家")
        || text.contains("这个是")
        || text.contains("那个客户")
        || text.contains("刚才")
        || text.contains("上面那个");

    let trimmed = text.trim();
    let char_len = trimmed.chars().count();
    let trailing_clarifier_stem = if !is_voice_call
        && char_len >= 2
        && char_len <= 10
        && trimmed.ends_with('的')
        && !trimmed.contains("好的")
        && !trimmed.contains("是的")
        && !trimmed.contains("我的")
        && !trimmed.contains("你的")
        && !trimmed.contains("他的")
    {
        let stem = trimmed.trim_end_matches('的').trim();
        if stem.chars().count() >= 2 {
            Some(stem.to_string())
        } else {
            None
        }
    } else {
        None
    };

    ExtractedMessageSignals {
        domains: domains_set.into_iter().collect(),
        files: files_set.into_iter().collect(),
        file_prefixes: prefixes_set.into_iter().collect(),
        external_people: people_set.into_iter().collect(),
        is_voice_call,
        has_anaphoric_ref,
        trailing_clarifier_stem,
    }
}

pub fn normalize_customer_domain(raw: &str) -> Option<String> {
    let mut host = raw
        .trim()
        .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != '-')
        .to_lowercase();
    if let Some(stripped) = host.strip_prefix("www.") {
        host = stripped.to_string();
    }
    if host.is_empty() || !host.contains('.') || host.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return None;
    }
    let ext = host.rsplit('.').next().unwrap_or("");
    if FILE_EXT_DENYLIST.contains(&ext) {
        return None;
    }
    for blocked in TOOL_DOMAIN_DENYLIST {
        if host == *blocked || host.ends_with(&format!(".{}", blocked)) {
            return None;
        }
    }
    Some(host)
}

fn extract_file_prefix(filename: &str) -> Option<String> {
    let stem = filename.rsplit_once('.').map(|(s, _)| s).unwrap_or(filename);
    let first = stem
        .split(|c: char| c == '-' || c == '_' || c == ' ')
        .next()
        .unwrap_or("")
        .trim()
        .to_lowercase();
    if first.len() >= 4
        && first.is_ascii()
        && first.chars().any(|c| c.is_ascii_alphabetic())
        && !GENERIC_FILE_PREFIXES.contains(&first.as_str())
    {
        Some(first)
    } else {
        None
    }
}

fn clean_person_name(raw: &str) -> String {
    raw.trim()
        .trim_start_matches("[合并转发摘要]")
        .trim_matches(|c: char| c == '「' || c == '」' || c == '"' || c == '\'' || c == '：' || c == ':')
        .trim()
        .to_string()
}

fn is_valid_external_person(name: &str, excluded: &HashSet<String>) -> bool {
    let trimmed = name.trim();
    if trimmed.chars().count() < 2 || trimmed.chars().count() > 28 {
        return false;
    }
    let lower = trimmed.to_lowercase();
    if lower == "我" || lower == "群成员" || lower == "系统" {
        return false;
    }
    for ex in excluded {
        if ex.is_empty() {
            continue;
        }
        if lower == *ex || lower.starts_with(ex) || ex.starts_with(&lower) {
            return false;
        }
    }
    true
}

fn slugify_channel(seed: &str) -> String {
    let clean: String = seed
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || ('\u{4e00}'..='\u{9fff}').contains(&c) {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = clean.trim_matches('-').to_string();
    if trimmed.is_empty() {
        format!("ch-{}", chrono::Utc::now().timestamp())
    } else {
        trimmed.chars().take(40).collect()
    }
}

fn make_stable_id(prefix: &str, key: &str) -> String {
    let mut hash: u64 = 14695981039346656037;
    for b in key.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(1099511628211);
    }
    format!("{}-{:012x}", prefix, hash & 0xffff_ffff_ffff)
}

fn extract_dedicated_channel_name(session_title: &str) -> String {
    let mut name = session_title.trim().to_string();
    for suffix in [
        "全球品牌增长",
        "GEO 优化 VIP",
        "GEO优化VIP",
        "项目交付群",
        "项目对接群",
        "交付群",
        "对接群",
        "寻访群",
        "VIP群",
        "沟通群",
        "服务群",
        "群",
    ] {
        if let Some(stripped) = name.strip_suffix(suffix) {
            let candidate = stripped.trim().trim_end_matches(|c: char| c == '(' || c == '（' || c == '-' || c == '·').trim();
            if candidate.chars().count() >= 2 {
                name = candidate.to_string();
                break;
            }
        }
    }
    // 去掉尾部括号人数，例如 "(9)"
    if let Some(idx) = name.rfind('(') {
        let tail = name[idx..].trim();
        if tail.ends_with(')') && tail.len() <= 6 {
            name = name[..idx].trim().to_string();
        }
    }
    if name.is_empty() {
        session_title.trim().to_string()
    } else {
        name
    }
}

fn strip_partner_suffix(title: &str) -> String {
    let clean = title
        .split('（')
        .next()
        .unwrap_or(title)
        .split('(')
        .next()
        .unwrap_or(title)
        .trim();
    if clean.is_empty() {
        title.trim().to_string()
    } else {
        clean.to_string()
    }
}

fn build_excluded_people_set(
    aliases: &[String],
    contacts: &[ContactEntry],
    session: &ChatSession,
) -> HashSet<String> {
    let mut set = HashSet::new();
    for a in aliases {
        let lower = a.trim().to_lowercase();
        if !lower.is_empty() {
            set.insert(lower);
        }
    }
    set.insert("沐言ai".to_string());
    if !session.is_group {
        let peer = strip_partner_suffix(&session.title).to_lowercase();
        if !peer.is_empty() {
            set.insert(peer);
        }
    }
    for c in contacts {
        let is_hub_role = c
            .role_hint
            .as_deref()
            .map(|r| PARTNER_ROLE_HINTS.iter().any(|h| r.contains(h)))
            .unwrap_or(false);
        if is_hub_role {
            let nm = strip_partner_suffix(&c.display_name).to_lowercase();
            if !nm.is_empty() {
                set.insert(nm);
            }
        }
    }
    set
}

fn infer_effective_routing_mode(
    session: &ChatSession,
    contacts: &[ContactEntry],
    distinct_domains_in_session: usize,
) -> SessionRoutingMode {
    if session.routing_mode != SessionRoutingMode::Auto {
        return session.routing_mode;
    }
    if session.circle == CircleTier::FamilyInner {
        return SessionRoutingMode::FamilyLocked;
    }
    if session.circle == CircleTier::CommunityRadar {
        return SessionRoutingMode::RadarPool;
    }
    let clean_title = strip_partner_suffix(&session.title);
    let contact_is_hub = contacts.iter().any(|c| {
        let matches_session = c.contact_id == session.session_id
            || (!clean_title.is_empty() && strip_partner_suffix(&c.display_name) == clean_title);
        matches_session
            && c.role_hint
                .as_deref()
                .map(|r| PARTNER_ROLE_HINTS.iter().any(|h| r.contains(h)))
                .unwrap_or(false)
    });
    let title_is_hub = ["合作伙伴", "渠道", "内部", "共赢", "协同", "总群", "小目标"]
        .iter()
        .any(|kw| session.title.contains(kw));
    if contact_is_hub || title_is_hub || distinct_domains_in_session >= 2 {
        SessionRoutingMode::MultiplexedHub
    } else {
        SessionRoutingMode::Dedicated
    }
}

/// 扫描全部已授权白名单会话，自举专群频道并运行三刀话轮切分与硬锚点解纠缠。
/// 绝不读取未授权会话，绝不覆盖 `manually_locked = 1` 的人工裁决切片。
pub fn rebuild_virtual_channels(store: &mut HybridStore) -> Result<Vec<VirtualChannel>> {
    let settings = store.load_settings()?;
    let contacts = store.list_contacts()?;
    let sessions = store.list_sessions()?;
    let subscriptions = store.list_subscriptions()?;
    let now_ts = chrono::Utc::now().timestamp();

    // 1. 仅拉取已授权且未拉黑的会话消息，先预统计域名数并判定路由模式
    let mut active_sessions: Vec<(ChatSession, Vec<NormalizedMessage>, SessionRoutingMode)> =
        Vec::new();

    for sess in sessions.into_iter().filter(|s| s.whitelisted && !s.blacklisted) {
        if sess.session_id == "paste-archive" || sess.session_id == "filehelper" {
            continue;
        }
        if sess.circle == CircleTier::CommunityRadar
            && sess.routing_mode == SessionRoutingMode::Auto
            && sess.bound_channel_id.is_none()
        {
            continue;
        }
        let msgs = store.get_session_messages(&sess.session_id, 400)?;
        let excluded = build_excluded_people_set(&settings.current_user_aliases, &contacts, &sess);
        let mut distinct_domains = HashSet::new();
        for m in &msgs {
            let sig = extract_message_signals(m, &excluded);
            for d in sig.domains {
                distinct_domains.insert(d);
            }
        }
        let mode = infer_effective_routing_mode(&sess, &contacts, distinct_domains.len());
        active_sessions.push((sess, msgs, mode));
    }

    // 2. Stage 2：专群自举、家人私密频道、伙伴协同频道、雷达频道
    let mut session_bound_channel: HashMap<String, String> = HashMap::new();
    let mut partner_ops_channel_by_session: HashMap<String, String> = HashMap::new();

    for (sess, msgs, mode) in &active_sessions {
        match mode {
            SessionRoutingMode::FamilyLocked => {
                let family_ch = VirtualChannel {
                    channel_id: FAMILY_PRIVATE_CHANNEL_ID.to_string(),
                    slug: "family-private".to_string(),
                    display_name: "家人与至亲".to_string(),
                    kind: ChannelKind::FamilyPrivate,
                    circle: CircleTier::FamilyInner,
                    primary_domain: None,
                    crm_account_hint: None,
                    summary_snapshot: "受本机隐私硬锁保护，严禁混入商业频道或外发外部系统。".to_string(),
                    pinned: true,
                    archived: false,
                    span_count: 0,
                    unread_span_count: 0,
                    last_active_ts: sess.last_active_ts,
                    anchors: Vec::new(),
                    created_at: now_ts,
                    updated_at: now_ts,
                };
                let _ = store.upsert_virtual_channel(&family_ch)?;
                session_bound_channel
                    .insert(sess.session_id.clone(), FAMILY_PRIVATE_CHANNEL_ID.to_string());
            }
            SessionRoutingMode::Dedicated => {
                let ch_id = sess
                    .bound_channel_id
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| make_stable_id("ch-ded", &sess.session_id));
                let display_name = extract_dedicated_channel_name(&sess.title);
                let excluded =
                    build_excluded_people_set(&settings.current_user_aliases, &contacts, sess);
                let mut found_domain: Option<String> = None;
                let mut found_prefixes: BTreeSet<String> = BTreeSet::new();
                for m in msgs {
                    let sig = extract_message_signals(m, &excluded);
                    if found_domain.is_none() {
                        found_domain = sig.domains.first().cloned();
                    }
                    for p in sig.file_prefixes {
                        found_prefixes.insert(p);
                    }
                }
                let ch = VirtualChannel {
                    channel_id: ch_id.clone(),
                    slug: format!("{}-{}", slugify_channel(&display_name), &ch_id[ch_id.len().saturating_sub(4)..]),
                    display_name: display_name.clone(),
                    kind: ChannelKind::CustomerDeal,
                    circle: sess.circle,
                    primary_domain: found_domain.clone(),
                    crm_account_hint: Some(display_name.clone()),
                    summary_snapshot: msgs
                        .last()
                        .map(|m| format!("最新动态：{}：{}", m.sender_name, truncate_str(&m.display_text, 48)))
                        .unwrap_or_default(),
                    pinned: false,
                    archived: false,
                    span_count: 0,
                    unread_span_count: 0,
                    last_active_ts: sess.last_active_ts,
                    anchors: Vec::new(),
                    created_at: now_ts,
                    updated_at: now_ts,
                };
                let _ = store.upsert_virtual_channel(&ch)?;
                session_bound_channel.insert(sess.session_id.clone(), ch_id.clone());

                // 自举公司名硬锚点
                let norm_name = display_name.to_lowercase();
                if norm_name.chars().count() >= 2 {
                    let _ = store.upsert_channel_anchor(&ChannelAnchor {
                        anchor_id: make_stable_id("anc", &format!("{}:company:{}", ch_id, norm_name)),
                        channel_id: ch_id.clone(),
                        anchor_type: AnchorType::CompanyName,
                        anchor_value: display_name.clone(),
                        normalized_value: norm_name,
                        weight: AnchorType::CompanyName.default_weight(),
                        is_mutex: true,
                        source: "session_bootstrap".to_string(),
                        hit_count: 0,
                        created_at: now_ts,
                    })?;
                }
                if let Some(dom) = found_domain {
                    let _ = store.upsert_channel_anchor(&ChannelAnchor {
                        anchor_id: make_stable_id("anc", &format!("{}:domain:{}", ch_id, dom)),
                        channel_id: ch_id.clone(),
                        anchor_type: AnchorType::Domain,
                        anchor_value: dom.clone(),
                        normalized_value: dom,
                        weight: AnchorType::Domain.default_weight(),
                        is_mutex: true,
                        source: "session_bootstrap".to_string(),
                        hit_count: 0,
                        created_at: now_ts,
                    })?;
                }
                for pref in found_prefixes {
                    let _ = store.upsert_channel_anchor(&ChannelAnchor {
                        anchor_id: make_stable_id("anc", &format!("{}:file:{}", ch_id, pref)),
                        channel_id: ch_id.clone(),
                        anchor_type: AnchorType::FilePrefix,
                        anchor_value: pref.clone(),
                        normalized_value: pref,
                        weight: AnchorType::FilePrefix.default_weight(),
                        is_mutex: true,
                        source: "session_bootstrap".to_string(),
                        hit_count: 0,
                        created_at: now_ts,
                    })?;
                }
            }
            SessionRoutingMode::MultiplexedHub => {
                let partner_ch_id = make_stable_id("ch-partner", &sess.session_id);
                let clean = strip_partner_suffix(&sess.title);
                let label = format!("{} · 渠道协同", clean);
                let ch = VirtualChannel {
                    channel_id: partner_ch_id.clone(),
                    slug: format!("partner-{}", slugify_channel(&clean)),
                    display_name: label,
                    kind: ChannelKind::PartnerOps,
                    circle: sess.circle,
                    primary_domain: None,
                    crm_account_hint: None,
                    summary_snapshot: "承接该枢纽会话中的合作政策、协同事务与非具体客户沟通用语。".to_string(),
                    pinned: false,
                    archived: false,
                    span_count: 0,
                    unread_span_count: 0,
                    last_active_ts: 0,
                    anchors: Vec::new(),
                    created_at: now_ts,
                    updated_at: now_ts,
                };
                let _ = store.upsert_virtual_channel(&ch)?;
                partner_ops_channel_by_session.insert(sess.session_id.clone(), partner_ch_id);
            }
            SessionRoutingMode::RadarPool | SessionRoutingMode::Auto => {}
        }
    }

    // 刷新所有已知频道与锚点表（供枢纽会话解纠缠匹配）
    let all_channels = store.list_virtual_channels()?;
    let channel_name_map: HashMap<String, String> = all_channels
        .iter()
        .map(|c| (c.channel_id.clone(), c.display_name.clone()))
        .collect();
    let business_channels: Vec<&VirtualChannel> = all_channels
        .iter()
        .filter(|c| matches!(c.kind, ChannelKind::CustomerDeal | ChannelKind::PartnerOps))
        .collect();
    let all_anchors = store.list_all_channel_anchors()?;

    // 3. Stage 3 & 4：为每个活跃会话生成自动话轮切片并写入数据库（严格保留人工锁定切片）
    for (sess, msgs, mode) in &active_sessions {
        if msgs.is_empty() {
            continue;
        }
        let locked_ids = store.list_locked_span_message_ids(&sess.session_id)?;
        let unlocked_msgs: Vec<NormalizedMessage> = msgs
            .iter()
            .filter(|m| !locked_ids.contains(&m.message_id))
            .cloned()
            .collect();
        if unlocked_msgs.is_empty() {
            continue;
        }

        let excluded = build_excluded_people_set(&settings.current_user_aliases, &contacts, sess);
        let auto_spans = match mode {
            SessionRoutingMode::FamilyLocked => build_dedicated_spans(
                sess,
                &unlocked_msgs,
                FAMILY_PRIVATE_CHANNEL_ID,
                VisibilityLane::CustomerFacing,
                &excluded,
                "家人与至亲本机私密频道（硬锁隔离）",
                now_ts,
            ),
            SessionRoutingMode::Dedicated => {
                let target = session_bound_channel
                    .get(&sess.session_id)
                    .cloned()
                    .unwrap_or_else(|| TRIAGE_INBOX_CHANNEL_ID.to_string());
                let reason = format!("专群直绑（{}）", sess.title);
                build_dedicated_spans(
                    sess,
                    &unlocked_msgs,
                    &target,
                    VisibilityLane::CustomerFacing,
                    &excluded,
                    &reason,
                    now_ts,
                )
            }
            SessionRoutingMode::RadarPool => {
                build_radar_spans(store, sess, &unlocked_msgs, &subscriptions, &excluded, now_ts)?
            }
            SessionRoutingMode::MultiplexedHub | SessionRoutingMode::Auto => {
                let partner_fallback = partner_ops_channel_by_session.get(&sess.session_id).map(String::as_str);
                build_hub_demultiplexed_spans(
                    sess,
                    &unlocked_msgs,
                    &excluded,
                    &all_anchors,
                    &channel_name_map,
                    &business_channels,
                    partner_fallback,
                    now_ts,
                )
            }
        };

        store.replace_session_auto_spans(&sess.session_id, &auto_spans)?;
    }

    store.list_virtual_channels()
}

fn build_dedicated_spans(
    session: &ChatSession,
    msgs: &[NormalizedMessage],
    channel_id: &str,
    lane: VisibilityLane,
    excluded: &HashSet<String>,
    reason: &str,
    now_ts: i64,
) -> Vec<MessageSpan> {
    let mut chunks: Vec<Vec<NormalizedMessage>> = Vec::new();
    for m in msgs {
        let should_cut = chunks
            .last()
            .and_then(|c| c.last())
            .map(|prev| m.timestamp - prev.timestamp > 3600)
            .unwrap_or(true);
        if should_cut {
            chunks.push(vec![m.clone()]);
        } else if let Some(last) = chunks.last_mut() {
            last.push(m.clone());
        }
    }

    chunks
        .into_iter()
        .map(|chunk| {
            let start_ts = chunk.first().map(|m| m.timestamp).unwrap_or(0);
            let end_ts = chunk.last().map(|m| m.timestamp).unwrap_or(start_ts);
            let first_id = chunk
                .first()
                .map(|m| m.message_id.as_str())
                .unwrap_or("0");
            let mut doms = BTreeSet::new();
            let mut ppl = BTreeSet::new();
            let mut files = BTreeSet::new();
            let mut has_call = false;
            for m in &chunk {
                let s = extract_message_signals(m, excluded);
                doms.extend(s.domains);
                ppl.extend(s.external_people);
                files.extend(s.files);
                if s.is_voice_call {
                    has_call = true;
                }
            }
            MessageSpan {
                span_id: make_stable_id("span", &format!("{}:{}", session.session_id, first_id)),
                channel_id: channel_id.to_string(),
                session_id: session.session_id.clone(),
                session_title: session.title.clone(),
                visibility_lane: lane,
                start_ts,
                end_ts,
                message_count: chunk.len(),
                message_ids: chunk.iter().map(|m| m.message_id.clone()).collect(),
                topic_headline: summarize_chunk_headline(&chunk),
                preview_lines: Vec::new(),
                messages: Vec::new(),
                extracted_domains: doms.into_iter().collect(),
                extracted_people: ppl.into_iter().collect(),
                extracted_files: files.into_iter().collect(),
                has_call_boundary: has_call,
                confidence: 1.0,
                bind_reason: reason.to_string(),
                proposed_channel: None,
                candidate_channels: Vec::new(),
                manually_locked: false,
                updated_at: now_ts,
            }
        })
        .collect()
}

fn build_radar_spans(
    store: &HybridStore,
    session: &ChatSession,
    msgs: &[NormalizedMessage],
    subs: &[crate::models::WatchSubscription],
    excluded: &HashSet<String>,
    now_ts: i64,
) -> Result<Vec<MessageSpan>> {
    let mut out = Vec::new();
    for m in msgs {
        let lower = m.display_text.to_lowercase();
        for sub in subs.iter().filter(|s| s.enabled) {
            let terms: Vec<&str> = sub
                .intent_query
                .split(|c: char| c.is_whitespace() || c == ',' || c == '，' || c == '、')
                .map(str::trim)
                .filter(|t| t.chars().count() >= 2)
                .collect();
            let hit = terms.iter().any(|t| lower.contains(&t.to_lowercase()));
            if hit {
                let ch_id = make_stable_id("ch-radar", &sub.sub_id);
                let _ = store.upsert_virtual_channel(&VirtualChannel {
                    channel_id: ch_id.clone(),
                    slug: format!("radar-{}", slugify_channel(&sub.name)),
                    display_name: format!("雷达 · {}", sub.name),
                    kind: ChannelKind::TopicRadar,
                    circle: CircleTier::CommunityRadar,
                    primary_domain: None,
                    crm_account_hint: None,
                    summary_snapshot: format!("关注词：{}", sub.intent_query),
                    pinned: false,
                    archived: false,
                    span_count: 0,
                    unread_span_count: 0,
                    last_active_ts: m.timestamp,
                    anchors: Vec::new(),
                    created_at: now_ts,
                    updated_at: now_ts,
                })?;
                let sig = extract_message_signals(m, excluded);
                out.push(MessageSpan {
                    span_id: make_stable_id("span", &format!("radar:{}:{}", ch_id, m.message_id)),
                    channel_id: ch_id,
                    session_id: session.session_id.clone(),
                    session_title: session.title.clone(),
                    visibility_lane: VisibilityLane::RadarSignal,
                    start_ts: m.timestamp,
                    end_ts: m.timestamp,
                    message_ids: vec![m.message_id.clone()],
                    message_count: 1,
                    topic_headline: summarize_chunk_headline(std::slice::from_ref(m)),
                    preview_lines: Vec::new(),
                    messages: Vec::new(),
                    extracted_domains: sig.domains,
                    extracted_people: sig.external_people,
                    extracted_files: sig.files,
                    has_call_boundary: sig.is_voice_call,
                    confidence: 0.85,
                    bind_reason: format!("命中订阅雷达「{}」", sub.name),
                    proposed_channel: None,
                    candidate_channels: Vec::new(),
                    manually_locked: false,
                    updated_at: now_ts,
                });
                break;
            }
        }
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn build_hub_demultiplexed_spans(
    session: &ChatSession,
    msgs: &[NormalizedMessage],
    excluded: &HashSet<String>,
    all_anchors: &[ChannelAnchor],
    channel_name_map: &HashMap<String, String>,
    business_channels: &[&VirtualChannel],
    partner_ops_channel_id: Option<&str>,
    now_ts: i64,
) -> Vec<MessageSpan> {
    // Step A：为每条消息计算信号与实体签名
    let annotated: Vec<AnnotatedMsg> = msgs
        .iter()
        .map(|m| {
            let signals = extract_message_signals(m, excluded);
            let (sig, matched_reason) = resolve_message_entity_sig(m, &signals, all_anchors, channel_name_map);
            AnnotatedMsg {
                msg: m.clone(),
                signals,
                sig,
                matched_reason,
            }
        })
        .collect();

    // Step B：三刀话轮切分（冲突硬锚点互斥锁 + 25 分钟静默窗 + 通话暗桥边界）
    let mut raw_spans: Vec<Vec<AnnotatedMsg>> = Vec::new();
    for item in annotated {
        let should_cut = match raw_spans.last() {
            None => true,
            Some(cur) => {
                let prev = match cur.last() {
                    Some(p) => p,
                    None => continue,
                };
                let cur_sig = span_dominant_sig(cur);
                let dt = item.msg.timestamp - prev.msg.timestamp;

                // 第一刀：硬锚点互斥冲突（最高优先级，物理禁止把两个不同客户/域名合在一起！）
                let hard_conflict = match (&cur_sig, &item.sig) {
                    (Some(a), Some(b)) => a != b,
                    _ => false,
                };
                // 第二刀：静默时间窗 > 25 分钟（除非两者命中完全相同的硬实体签名，
                // 或者是对方在 60 分钟内直接回应前序提问/报价请求且无冲突实体）
                let prev_asked_quote_or_q = prev.msg.display_text.contains('？')
                    || prev.msg.display_text.contains('?')
                    || prev.msg.display_text.contains("报价")
                    || prev.msg.display_text.contains("发我");
                let is_reply_continuation = dt <= 3600
                    && prev_asked_quote_or_q
                    && item.msg.sender_name != prev.msg.sender_name
                    && !hard_conflict
                    && item.sig.is_none();
                let silence_cut = dt > 1500
                    && !is_reply_continuation
                    && !matches!((&cur_sig, &item.sig), (Some(a), Some(b)) if a == b);
                // 第三刀：语音通话暗桥边界（通话距前一句 > 10 分钟，或前一句本身已完结另一话题）
                let call_cut = item.signals.is_voice_call && dt > 600;
                // 若前一条是纯图片（>20 分钟后才发转发），也允许断开
                hard_conflict || silence_cut || call_cut
            }
        };

        if should_cut {
            raw_spans.push(vec![item]);
        } else if let Some(last) = raw_spans.last_mut() {
            last.push(item);
        }
    }

    // Step C：双向指代回溯吸附
    // C1. 后置补主语回溯（例如 15:16「不同的价位 都有哪些服务 都麻烦列一下哈」+ 117秒后 15:18「德晟的」）
    let mut merged_spans: Vec<Vec<AnnotatedMsg>> = Vec::new();
    for span in raw_spans {
        let cur_sig = span_dominant_sig(&span);
        let cur_first_ts = span.first().map(|a| a.msg.timestamp).unwrap_or(0);
        let cur_has_clarifier = span.iter().any(|a| a.signals.trailing_clarifier_stem.is_some());

        let absorbed_into_prev = if let Some(prev) = merged_spans.last_mut() {
            let prev_sig = span_dominant_sig(prev);
            let prev_last_ts = prev.last().map(|a| a.msg.timestamp).unwrap_or(0);
            let gap = cur_first_ts - prev_last_ts;

            // 情况 1：上一段无硬锚点，且本段在 3 分钟内用短补语（如「德晟的」）给出了明确已知频道
            if prev_sig.is_none()
                && cur_sig.is_some()
                && gap <= 180
                && span.len() <= 2
                && (cur_has_clarifier
                    || span.iter().all(|a| a.msg.display_text.chars().count() <= 16))
            {
                prev.extend(span.clone());
                true
            }
            // 情况 2：上一段本身带着新域名（如 15:01 whdsbio.com），15 分钟内打了通电话并问价+补「德晟的」，
            // 且本段没有任何冲突域名/已知频道锚点，则归并为一个紧凑待建档话轮（建议频道名直接升级为「德晟」）
            else if matches!(prev_sig, Some(EntitySig::NewDomain(_)))
                && cur_sig.is_none()
                && gap <= 1200
                && cur_has_clarifier
            {
                prev.extend(span.clone());
                true
            } else {
                false
            }
        } else {
            false
        };

        if !absorbed_into_prev {
            merged_spans.push(span);
        }
    }

    // C2. 同话题通话后指代关联（例如 14:06 转发 Grace Qian 聊天记录 + 14:56「zyjcxs.com 这个是他们在用的官网吗？」）
    // 绝不跨不同域名合并，仅在「前一段无域名但含外部联系人 + 后一段带新域名且含『他们/这家/这个是』指代词」时，
    // 让两段共享同一份 ProposedChannelDraft（含该域名与外部联系人），按决策 2.B 一起进收件箱，一键建档双段同步归位！
    let mut linked_proposals: HashMap<usize, ProposedChannelDraft> = HashMap::new();
    for i in 0..merged_spans.len() {
        if let Some(EntitySig::NewDomain(dom)) = span_dominant_sig(&merged_spans[i]) {
            let mut people: BTreeSet<String> = merged_spans[i]
                .iter()
                .flat_map(|a| a.signals.external_people.clone())
                .collect();
            let mut files: BTreeSet<String> = merged_spans[i]
                .iter()
                .flat_map(|a| a.signals.files.clone())
                .collect();
            let clarifier_name = merged_spans[i]
                .iter()
                .rev()
                .find_map(|a| a.signals.trailing_clarifier_stem.clone());

            let has_anaphora = merged_spans[i].iter().any(|a| a.signals.has_anaphoric_ref);
            let mut linked_prev_idx = None;
            if has_anaphora && i > 0 {
                let prev = &merged_spans[i - 1];
                let prev_sig = span_dominant_sig(prev);
                let prev_end = prev.last().map(|a| a.msg.timestamp).unwrap_or(0);
                let cur_start = merged_spans[i].first().map(|a| a.msg.timestamp).unwrap_or(0);
                let prev_people: Vec<String> = prev
                    .iter()
                    .flat_map(|a| a.signals.external_people.clone())
                    .collect();
                if prev_sig.is_none() && !prev_people.is_empty() && (cur_start - prev_end) <= 4500 {
                    for p in prev_people {
                        people.insert(p);
                    }
                    for a in prev {
                        files.extend(a.signals.files.clone());
                    }
                    linked_prev_idx = Some(i - 1);
                }
            }

            let suggested_name = clarifier_name.unwrap_or_else(|| {
                let stem = dom.split('.').next().unwrap_or(&dom);
                format!("客户 · {}", stem)
            });
            let draft = ProposedChannelDraft {
                suggested_name,
                primary_domain: dom,
                candidate_people: people.into_iter().collect(),
                candidate_files: files.into_iter().collect(),
            };
            linked_proposals.insert(i, draft.clone());
            if let Some(prev_i) = linked_prev_idx {
                linked_proposals.insert(prev_i, draft);
            }
        }
    }

    // Step D：构造最终 MessageSpan（按决策 2.B 路由）
    let top_candidates: Vec<CandidateChannelHint> = business_channels
        .iter()
        .take(3)
        .map(|c| CandidateChannelHint {
            channel_id: c.channel_id.clone(),
            display_name: c.display_name.clone(),
            score: 0.6,
            reason: "近期活跃频道".to_string(),
        })
        .collect();

    let mut out = Vec::with_capacity(merged_spans.len());
    for (idx, span) in merged_spans.into_iter().enumerate() {
        if span.is_empty() {
            continue;
        }
        let start_ts = span.first().map(|a| a.msg.timestamp).unwrap_or(0);
        let end_ts = span.last().map(|a| a.msg.timestamp).unwrap_or(start_ts);
        let first_id = span
            .first()
            .map(|a| a.msg.message_id.as_str())
            .unwrap_or("0");

        let mut doms = BTreeSet::new();
        let mut ppl = BTreeSet::new();
        let mut files = BTreeSet::new();
        let mut has_call = false;
        let mut combined_text = String::new();
        for a in &span {
            doms.extend(a.signals.domains.clone());
            ppl.extend(a.signals.external_people.clone());
            files.extend(a.signals.files.clone());
            if a.signals.is_voice_call {
                has_call = true;
            }
            combined_text.push(' ');
            combined_text.push_str(&a.msg.display_text);
        }

        let dom_sig = span_dominant_sig(&span);
        let matched_reasons: Vec<String> = span
            .iter()
            .filter_map(|a| a.matched_reason.clone())
            .collect();
        let has_clarifier = span.iter().any(|a| a.signals.trailing_clarifier_stem.is_some());

        let (channel_id, confidence, bind_reason, proposed_channel) = match dom_sig {
            Some(EntitySig::KnownChannel(cid)) => {
                let reason = if has_clarifier && matched_reasons.is_empty() {
                    "后置指代回溯吸附".to_string()
                } else if has_clarifier {
                    format!("{} · 含后置指代回溯吸附", matched_reasons.join(" + "))
                } else {
                    matched_reasons
                        .first()
                        .cloned()
                        .unwrap_or_else(|| "命中频道硬锚点".to_string())
                };
                (cid, 0.95, reason, None)
            }
            Some(EntitySig::NewDomain(dom)) => {
                // 严格执行用户决策 2.B：陌生企业域名不静默自动建频道，先入待归属收件箱 + 一键建档建议！
                let draft = linked_proposals.get(&idx).cloned().unwrap_or(ProposedChannelDraft {
                    suggested_name: format!("客户 · {}", dom.split('.').next().unwrap_or(&dom)),
                    primary_domain: dom.clone(),
                    candidate_people: ppl.iter().cloned().collect(),
                    candidate_files: files.iter().cloned().collect(),
                });
                let reason = if draft.candidate_people.is_empty() {
                    format!("检出新客户域名 {}（待确认一键建档）", dom)
                } else {
                    format!(
                        "检出新客户域名 {} 并关联联系人 {}（待确认一键建档）",
                        dom,
                        draft.candidate_people.join("、")
                    )
                };
                (TRIAGE_INBOX_CHANNEL_ID.to_string(), 0.68, reason, Some(draft))
            }
            None => {
                if let Some(draft) = linked_proposals.get(&idx).cloned() {
                    let reason = format!(
                        "关联待建档域名 {}（联系人 {}，建档后将自动同步归位）",
                        draft.primary_domain,
                        draft.candidate_people.join("、")
                    );
                    (TRIAGE_INBOX_CHANNEL_ID.to_string(), 0.64, reason, Some(draft))
                } else if let Some(partner_cid) = partner_ops_channel_id {
                    let is_partner_ops = PARTNER_OPS_KEYWORDS
                        .iter()
                        .any(|kw| combined_text.contains(kw));
                    if is_partner_ops {
                        (
                            partner_cid.to_string(),
                            0.82,
                            "命中渠道伙伴日常协同与非客户事务".to_string(),
                            None,
                        )
                    } else {
                        (
                            TRIAGE_INBOX_CHANNEL_ID.to_string(),
                            0.45,
                            if has_call {
                                "通话附近无明确客户硬锚点，暂入待归属收件箱防串台".to_string()
                            } else {
                                "未检出明确客户硬锚点，暂入待归属收件箱".to_string()
                            },
                            None,
                        )
                    }
                } else {
                    (
                        TRIAGE_INBOX_CHANNEL_ID.to_string(),
                        0.45,
                        "未检出明确客户硬锚点，暂入待归属收件箱".to_string(),
                        None,
                    )
                }
            }
        };

        let raw_msgs: Vec<NormalizedMessage> = span.iter().map(|a| a.msg.clone()).collect();
        out.push(MessageSpan {
            span_id: make_stable_id("span", &format!("{}:{}", session.session_id, first_id)),
            channel_id: channel_id.clone(),
            session_id: session.session_id.clone(),
            session_title: session.title.clone(),
            visibility_lane: VisibilityLane::InternalBackchannel,
            start_ts,
            end_ts,
            message_count: raw_msgs.len(),
            message_ids: raw_msgs.iter().map(|m| m.message_id.clone()).collect(),
            topic_headline: summarize_chunk_headline(&raw_msgs),
            preview_lines: Vec::new(),
            messages: Vec::new(),
            extracted_domains: doms.into_iter().collect(),
            extracted_people: ppl.into_iter().collect(),
            extracted_files: files.into_iter().collect(),
            has_call_boundary: has_call,
            confidence,
            bind_reason,
            proposed_channel,
            candidate_channels: if channel_id == TRIAGE_INBOX_CHANNEL_ID {
                top_candidates.clone()
            } else {
                Vec::new()
            },
            manually_locked: false,
            updated_at: now_ts,
        });
    }
    out
}

fn resolve_message_entity_sig(
    msg: &NormalizedMessage,
    signals: &ExtractedMessageSignals,
    all_anchors: &[ChannelAnchor],
    channel_name_map: &HashMap<String, String>,
) -> (Option<EntitySig>, Option<String>) {
    let lower_text = msg.display_text.to_lowercase();

    // 1. 优先匹配已建档的域名硬锚点（最高权重 1.0）
    for dom in &signals.domains {
        if let Some(anc) = all_anchors.iter().find(|a| {
            a.anchor_type == AnchorType::Domain
                && a.channel_id != TRIAGE_INBOX_CHANNEL_ID
                && a.channel_id != FAMILY_PRIVATE_CHANNEL_ID
                && (a.normalized_value == *dom
                    || dom.ends_with(&format!(".{}", a.normalized_value)))
        }) {
            let cname = channel_name_map
                .get(&anc.channel_id)
                .cloned()
                .unwrap_or_else(|| anc.channel_id.clone());
            return (
                Some(EntitySig::KnownChannel(anc.channel_id.clone())),
                Some(format!("命中域名 {}（#{}）", dom, cname)),
            );
        }
    }

    // 2. 若消息带有尚未建档的新企业域名，优先返回 NewDomain（确保硬互斥锁立即触发！）
    if let Some(new_dom) = signals.domains.first() {
        return (
            Some(EntitySig::NewDomain(new_dom.clone())),
            Some(format!("检出未建档企业域名 {}", new_dom)),
        );
    }

    // 3. 匹配已建档的外部联系人 / 公司名 / 文件前缀互斥硬锚点
    let mut best: Option<(&ChannelAnchor, String)> = None;
    for anc in all_anchors {
        if anc.channel_id == TRIAGE_INBOX_CHANNEL_ID
            || anc.channel_id == FAMILY_PRIVATE_CHANNEL_ID
            || !anc.is_mutex
            || anc.normalized_value.chars().count() < 2
        {
            continue;
        }
        let hit_reason = match anc.anchor_type {
            AnchorType::ExternalPerson => {
                let in_ppl = signals
                    .external_people
                    .iter()
                    .any(|p| p.to_lowercase() == anc.normalized_value);
                if in_ppl || lower_text.contains(&anc.normalized_value) {
                    Some(format!("命中客户联系人 {}", anc.anchor_value))
                } else {
                    None
                }
            }
            AnchorType::FilePrefix => {
                let in_pref = signals
                    .file_prefixes
                    .iter()
                    .any(|p| p == &anc.normalized_value);
                if in_pref || lower_text.contains(&anc.normalized_value) {
                    Some(format!("命中交付文件标识 {}", anc.anchor_value))
                } else {
                    None
                }
            }
            AnchorType::CompanyName => {
                if lower_text.contains(&anc.normalized_value) {
                    Some(format!("命中客户名「{}」", anc.anchor_value))
                } else {
                    None
                }
            }
            AnchorType::Domain | AnchorType::KeywordPhrase => None,
        };
        if let Some(r) = hit_reason {
            let replace = match &best {
                None => true,
                Some((prev, _)) => anc.weight > prev.weight,
            };
            if replace {
                best = Some((anc, r));
            }
        }
    }

    if let Some((anc, reason)) = best {
        return (
            Some(EntitySig::KnownChannel(anc.channel_id.clone())),
            Some(reason),
        );
    }

    (None, None)
}

fn span_dominant_sig(span: &[AnnotatedMsg]) -> Option<EntitySig> {
    // 域名与已知频道硬锚点优先
    for a in span {
        if matches!(a.sig, Some(EntitySig::KnownChannel(_))) {
            return a.sig.clone();
        }
    }
    for a in span {
        if matches!(a.sig, Some(EntitySig::NewDomain(_))) {
            return a.sig.clone();
        }
    }
    None
}

fn summarize_chunk_headline(msgs: &[NormalizedMessage]) -> String {
    for m in msgs {
        let trimmed = m.display_text.trim();
        if !trimmed.is_empty()
            && !trimmed.starts_with("[通话")
            && !trimmed.starts_with("[图片消息")
            && trimmed.chars().count() >= 4
        {
            return format!("{}：{}", m.sender_name, truncate_str(trimmed, 42));
        }
    }
    msgs.first()
        .map(|m| format!("{}：{}", m.sender_name, truncate_str(&m.display_text, 42)))
        .unwrap_or_else(|| "会话片段".to_string())
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else {
        let p: String = s.chars().take(max_chars).collect();
        format!("{}…", p)
    }
}

/// 家庭隐私硬锁校验：禁止将家人私密话轮归入任何商业频道，亦禁止将商业话轮混入家人频道。
pub fn ensure_channel_binding_allowed(
    store: &HybridStore,
    span: &MessageSpan,
    target_channel_id: &str,
) -> Result<()> {
    let source_is_family = span.channel_id == FAMILY_PRIVATE_CHANNEL_ID
        || store
            .get_session(&span.session_id)?
            .map(|s| s.circle == CircleTier::FamilyInner)
            .unwrap_or(false);
    let target_is_family = target_channel_id == FAMILY_PRIVATE_CHANNEL_ID
        || store
            .get_virtual_channel(target_channel_id)?
            .map(|c| c.kind == ChannelKind::FamilyPrivate || c.circle == CircleTier::FamilyInner)
            .unwrap_or(false);

    if source_is_family && !target_is_family {
        return Err(WeSlackError::InvalidInput(
            "家人与至亲圈层受本机隐私硬锁保护，禁止归入任何商业频道".to_string(),
        ));
    }
    if !source_is_family && target_is_family {
        return Err(WeSlackError::InvalidInput(
            "商业会话话轮禁止混入家人与至亲私密频道".to_string(),
        ));
    }
    Ok(())
}

/// 决策 2.B 核心动作：在 `#待归属收件箱` 一键确认建档新客户频道，写入硬锚点、归位当前话轮并自动重扫吸附兄弟话轮。
pub fn confirm_proposed_channel(
    store: &mut HybridStore,
    span_id: &str,
    display_name: &str,
    primary_domain: Option<&str>,
    bind_people: &[String],
    extra_aliases: &[String],
) -> Result<(VirtualChannel, ChannelBindOp)> {
    let span = store
        .get_message_span(span_id)?
        .ok_or_else(|| WeSlackError::InvalidInput(format!("未找到话轮 {}", span_id)))?;
    if store
        .get_session(&span.session_id)?
        .map(|s| s.circle == CircleTier::FamilyInner)
        .unwrap_or(false)
    {
        return Err(WeSlackError::InvalidInput(
            "家人与至亲会话不可建档为商业客户频道".to_string(),
        ));
    }

    let clean_name = display_name.trim();
    if clean_name.is_empty() {
        return Err(WeSlackError::InvalidInput("频道名称不能为空".to_string()));
    }
    let now_ts = chrono::Utc::now().timestamp();
    let norm_dom = primary_domain.and_then(normalize_customer_domain);
    let seed = norm_dom
        .as_deref()
        .unwrap_or(clean_name);
    let channel_id = make_stable_id("ch-deal", &format!("{}-{}", seed, now_ts));
    let slug = format!(
        "{}-{}",
        slugify_channel(clean_name),
        &channel_id[channel_id.len().saturating_sub(4)..]
    );

    let channel = store.upsert_virtual_channel(&VirtualChannel {
        channel_id: channel_id.clone(),
        slug,
        display_name: clean_name.to_string(),
        kind: ChannelKind::CustomerDeal,
        circle: CircleTier::ProspectFollowup,
        primary_domain: norm_dom.clone(),
        crm_account_hint: Some(clean_name.to_string()),
        summary_snapshot: span.topic_headline.clone(),
        pinned: false,
        archived: false,
        span_count: 0,
        unread_span_count: 0,
        last_active_ts: span.end_ts,
        anchors: Vec::new(),
        created_at: now_ts,
        updated_at: now_ts,
    })?;

    let mut learned_ids = Vec::new();
    // 1. 公司名锚点
    let name_norm = clean_name.to_lowercase();
    if name_norm.chars().count() >= 2 {
        let a = store.upsert_channel_anchor(&ChannelAnchor {
            anchor_id: make_stable_id("anc", &format!("{}:company:{}", channel_id, name_norm)),
            channel_id: channel_id.clone(),
            anchor_type: AnchorType::CompanyName,
            anchor_value: clean_name.to_string(),
            normalized_value: name_norm,
            weight: AnchorType::CompanyName.default_weight(),
            is_mutex: true,
            source: "user_confirmed".to_string(),
            hit_count: 1,
            created_at: now_ts,
        })?;
        learned_ids.push(a.anchor_id);
    }

    // 2. 主域名硬锚点
    if let Some(dom) = norm_dom {
        let a = store.upsert_channel_anchor(&ChannelAnchor {
            anchor_id: make_stable_id("anc", &format!("{}:domain:{}", channel_id, dom)),
            channel_id: channel_id.clone(),
            anchor_type: AnchorType::Domain,
            anchor_value: dom.clone(),
            normalized_value: dom,
            weight: AnchorType::Domain.default_weight(),
            is_mutex: true,
            source: "user_confirmed".to_string(),
            hit_count: 1,
            created_at: now_ts,
        })?;
        learned_ids.push(a.anchor_id);
    }

    // 3. 客户方联系人硬锚点（如 Grace Qian）
    for person in bind_people {
        let cleaned = clean_person_name(person);
        if cleaned.chars().count() >= 2 {
            let norm = cleaned.to_lowercase();
            let a = store.upsert_channel_anchor(&ChannelAnchor {
                anchor_id: make_stable_id("anc", &format!("{}:person:{}", channel_id, norm)),
                channel_id: channel_id.clone(),
                anchor_type: AnchorType::ExternalPerson,
                anchor_value: cleaned,
                normalized_value: norm,
                weight: AnchorType::ExternalPerson.default_weight(),
                is_mutex: true,
                source: "user_confirmed".to_string(),
                hit_count: 1,
                created_at: now_ts,
            })?;
            learned_ids.push(a.anchor_id);
        }
    }

    // 4. 额外简称/别名（如「德晟」「军创」）
    for alias in extra_aliases {
        let trimmed = alias.trim();
        if trimmed.chars().count() >= 2 {
            let norm = trimmed.to_lowercase();
            let a = store.upsert_channel_anchor(&ChannelAnchor {
                anchor_id: make_stable_id("anc", &format!("{}:alias:{}", channel_id, norm)),
                channel_id: channel_id.clone(),
                anchor_type: AnchorType::CompanyName,
                anchor_value: trimmed.to_string(),
                normalized_value: norm,
                weight: AnchorType::CompanyName.default_weight(),
                is_mutex: true,
                source: "user_confirmed".to_string(),
                hit_count: 1,
                created_at: now_ts,
            })?;
            learned_ids.push(a.anchor_id);
        }
    }

    let prev_channel = span.channel_id.clone();
    let prev_locked = span.manually_locked;
    let _ = store.update_span_channel(
        span_id,
        &channel_id,
        &format!("一键建档并归入 #{}", clean_name),
        true,
        true,
    )?;

    let op = store.record_channel_bind_op(
        "create_channel",
        span_id,
        &prev_channel,
        &channel_id,
        Some(&channel_id),
        prev_locked,
        &learned_ids,
        None,
    )?;

    // 立即重扫收件箱与未锁定话轮，把提及同一域名或联系人（如 Grace Qian）的兄弟话轮自动吸附归位！
    let _ = rebuild_virtual_channels(store)?;
    let refreshed = store.get_virtual_channel(&channel_id)?.unwrap_or(channel);
    Ok((refreshed, op))
}

/// 将话轮归入/改绑至已有频道，可选顺带学习该话轮中的新联系人或域名，并自动重扫收件箱。
pub fn assign_span_to_channel(
    store: &mut HybridStore,
    span_id: &str,
    target_channel_id: &str,
    learn_people: &[String],
    learn_domains: &[String],
) -> Result<(MessageSpan, ChannelBindOp)> {
    let span = store
        .get_message_span(span_id)?
        .ok_or_else(|| WeSlackError::InvalidInput(format!("未找到话轮 {}", span_id)))?;
    let target_ch = store
        .get_virtual_channel(target_channel_id)?
        .ok_or_else(|| WeSlackError::InvalidInput(format!("未找到频道 {}", target_channel_id)))?;
    ensure_channel_binding_allowed(store, &span, target_channel_id)?;

    let now_ts = chrono::Utc::now().timestamp();
    let mut learned_ids = Vec::new();
    if target_ch.kind != ChannelKind::TriageInbox && target_ch.kind != ChannelKind::FamilyPrivate {
        for p in learn_people {
            let cleaned = clean_person_name(p);
            if cleaned.chars().count() >= 2 {
                let norm = cleaned.to_lowercase();
                let a = store.upsert_channel_anchor(&ChannelAnchor {
                    anchor_id: make_stable_id("anc", &format!("{}:person:{}", target_channel_id, norm)),
                    channel_id: target_channel_id.to_string(),
                    anchor_type: AnchorType::ExternalPerson,
                    anchor_value: cleaned,
                    normalized_value: norm,
                    weight: AnchorType::ExternalPerson.default_weight(),
                    is_mutex: true,
                    source: "user_confirmed".to_string(),
                    hit_count: 1,
                    created_at: now_ts,
                })?;
                learned_ids.push(a.anchor_id);
            }
        }
        for d in learn_domains {
            if let Some(norm) = normalize_customer_domain(d) {
                let a = store.upsert_channel_anchor(&ChannelAnchor {
                    anchor_id: make_stable_id("anc", &format!("{}:domain:{}", target_channel_id, norm)),
                    channel_id: target_channel_id.to_string(),
                    anchor_type: AnchorType::Domain,
                    anchor_value: norm.clone(),
                    normalized_value: norm,
                    weight: AnchorType::Domain.default_weight(),
                    is_mutex: true,
                    source: "user_confirmed".to_string(),
                    hit_count: 1,
                    created_at: now_ts,
                })?;
                learned_ids.push(a.anchor_id);
            }
        }
    }

    let prev_ch = span.channel_id.clone();
    let prev_locked = span.manually_locked;
    let updated = store.update_span_channel(
        span_id,
        target_channel_id,
        &format!("人工指定归入 #{}", target_ch.display_name),
        target_channel_id != TRIAGE_INBOX_CHANNEL_ID,
        target_channel_id != TRIAGE_INBOX_CHANNEL_ID,
    )?;

    let op = store.record_channel_bind_op(
        "assign_span",
        span_id,
        &prev_ch,
        target_channel_id,
        None,
        prev_locked,
        &learned_ids,
        None,
    )?;

    if !learned_ids.is_empty() {
        let _ = rebuild_virtual_channels(store)?;
    }

    let final_span = store.get_message_span(span_id)?.unwrap_or(updated);
    Ok((final_span, op))
}
