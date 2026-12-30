//! 持久「人物 & 事项」长期记忆合成、检索与隐私隔离模块。
//!
//! - 100% 本地确定性合成（零外部模型依赖，支持离线与云端增强）；
//! - 严格保留用户手工编辑的 `manual_notes` 与 `pinned` 状态；
//! - `CircleTier::FamilyInner` 启用本机硬隐私锁：绝不注入非家庭商业智能体上下文，绝不经外部 MCP 泄露。

use crate::error::Result;
use crate::models::{
    BriefActionItem, ChannelKind, CircleTier, DailyRhythmBrief, MemoryEntityKind, MemoryFactClaim,
    MemoryProfile, PersonalAgentPersona, PersonalBriefReport, ProactiveItem, ProactiveKind,
    ProactivePriority, ProactiveStatus, TRIAGE_INBOX_CHANNEL_ID,
};
use crate::security::redact_sensitive_for_llm;
use crate::storage::{segment_for_fts, HybridStore};
use crate::workspace_binding::find_binding_for_session;
use regex::Regex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::OnceLock;

fn slug_hash(prefix: &str, seed: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(seed.trim().to_lowercase().as_bytes());
    let d = hasher.finalize();
    format!(
        "{}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        prefix, d[0], d[1], d[2], d[3], d[4], d[5]
    )
}

fn push_unique_bounded(target: &mut Vec<String>, item: &str, max_len: usize) {
    let cleaned = item.trim();
    if cleaned.is_empty() || target.len() >= max_len {
        return;
    }
    if !target.iter().any(|existing| existing == cleaned) {
        target.push(cleaned.to_string());
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(max_chars).collect();
    out.push('…');
    out
}

fn is_self_name(
    name: &str,
    aliases: &[String],
    owners: &HashSet<String>,
) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed == "我" || trimmed == "self" || trimmed == "群成员" {
        return true;
    }
    let lower = trimmed.to_lowercase();
    if owners.contains(&lower) {
        return true;
    }
    aliases.iter().any(|a| !a.trim().is_empty() && a.trim() == trimmed)
}

fn is_placeholder_sender_id(sender_id: &str) -> bool {
    let lower = sender_id.trim().to_lowercase();
    lower.is_empty()
        || matches!(
            lower.as_str(),
            "self" | "me" | "unknown" | "anonymous" | "anon" | "system" | "群成员" | "我" | "本人"
        )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PersonScopeTier {
    FamilyPrivate,
    PersonalOneToOne,
    ChannelOrGroup,
    DirectoryOnly,
}

impl PersonScopeTier {
    fn from_session(circle: CircleTier, is_group: bool) -> Self {
        if circle == CircleTier::FamilyInner {
            Self::FamilyPrivate
        } else if is_group {
            Self::ChannelOrGroup
        } else {
            Self::PersonalOneToOne
        }
    }

    fn can_absorb(self, incoming: Self) -> bool {
        match (self, incoming) {
            (Self::DirectoryOnly, _) | (_, Self::DirectoryOnly) => true,
            (a, b) if a == b => true,
            // 单调性硬闸：1:1 私聊档案绝不静默吸收群聊会话；群聊档案绝不混入 1:1 私聊；家人圈独立隔离。
            (Self::PersonalOneToOne, Self::ChannelOrGroup)
            | (Self::ChannelOrGroup, Self::PersonalOneToOne)
            | (Self::FamilyPrivate, _)
            | (_, Self::FamilyPrivate) => false,
            _ => false,
        }
    }

    fn absorb(&mut self, incoming: Self) {
        if *self == Self::DirectoryOnly && incoming != Self::DirectoryOnly {
            *self = incoming;
        }
    }
}

/// 作用域单调性守卫：判定既有记忆档案是否允许吸收指定会话（严禁 PersonalOneToOne 静默吸收群聊）。
pub fn can_profile_absorb_session(
    existing_scope: MemoryAudienceScope,
    existing_circle: CircleTier,
    incoming_is_group: bool,
    incoming_circle: CircleTier,
) -> bool {
    if existing_circle == CircleTier::FamilyInner || incoming_circle == CircleTier::FamilyInner {
        return existing_circle == incoming_circle;
    }
    if existing_scope == MemoryAudienceScope::PersonalOneToOne && incoming_is_group {
        return false;
    }
    if existing_scope == MemoryAudienceScope::ChannelOrGroup && !incoming_is_group {
        return false;
    }
    true
}

/// 在写入/更新记忆档案前校验作用域单调性，阻断 `PersonalOneToOne` 档案静默吸收 `ChannelOrGroup` 会话。
pub fn upsert_memory_profile_guarded(
    store: &HybridStore,
    incoming: &MemoryProfile,
    preserve_manual: bool,
) -> Result<MemoryProfile> {
    if let Some(prev) = store.get_memory_profile(&incoming.memory_id)? {
        let prev_scope = classify_profile_audience_scope(store, &prev);
        if prev_scope == MemoryAudienceScope::PersonalOneToOne {
            let mut sanitized = incoming.clone();
            let mut kept_sessions = Vec::new();
            for sid in &incoming.linked_session_ids {
                if let Some(sess) = store.get_session(sid)? {
                    if can_profile_absorb_session(prev_scope, prev.circle, sess.is_group, sess.circle) {
                        kept_sessions.push(sid.clone());
                    }
                } else if prev.linked_session_ids.iter().any(|p| p == sid) {
                    kept_sessions.push(sid.clone());
                }
            }
            sanitized.linked_session_ids = kept_sessions;
            if prev.linked_channel_id.is_none() {
                sanitized.linked_channel_id = None;
            }
            if prev.workspace_path.is_none() {
                sanitized.workspace_path = None;
            }
            return store.upsert_memory_profile(&sanitized, preserve_manual);
        }
    }
    store.upsert_memory_profile(incoming, preserve_manual)
}

fn extract_filenames_from_text(text: &str) -> Vec<String> {
    let mut files = Vec::new();
    for ext in [".docx", ".doc", ".pdf", ".xlsx", ".xls", ".pptx", ".csv", ".zip"] {
        for token in text.split_whitespace() {
            let cleaned = token.trim_matches(|c: char| {
                matches!(c, '[' | ']' | '(' | ')' | '（' | '）' | ',' | '，' | '。' | ':' | '：')
            });
            if cleaned.to_ascii_lowercase().ends_with(ext) && !files.iter().any(|f| f == cleaned) {
                files.push(cleaned.to_string());
            }
        }
    }
    files
}

fn is_superseding_fact_update(text: &str) -> bool {
    const UPDATE_CUES: &[&str] = &[
        "改为", "改成", "最新", "最终定版", "最终按", "确认按", "调整为", "更新为", "按新的", "重报",
    ];
    UPDATE_CUES.iter().any(|c| text.contains(c))
}

/// 从文本中抽取并归一化后的金额条目（统一处理 `2w`/`4w`/`20万`/`5k`/`1.5万`/`¥`/`$` 等中英文写法）。
#[derive(Debug, Clone, PartialEq)]
pub struct ExtractedAmount {
    pub raw: String,
    pub currency: String,
    pub unit_value: f64,
    pub normalized_key: String,
    pub display_normalized: String,
}

fn format_numeric_canon(val: f64) -> String {
    let rounded = (val * 100.0).round() / 100.0;
    if (rounded - rounded.round()).abs() < 1e-6 {
        format!("{}", rounded.round() as i64)
    } else {
        let s = format!("{rounded:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn parse_normalized_amount(raw_slice: &str) -> Option<ExtractedAmount> {
    let compact: String = raw_slice.split_whitespace().collect::<Vec<_>>().join("");
    if compact.is_empty() {
        return None;
    }
    let lower = compact.to_ascii_lowercase();
    let currency = if lower.starts_with("usd")
        || lower.starts_with("us$")
        || lower.starts_with('$')
        || lower.ends_with("美元")
        || lower.ends_with("美金")
    {
        "USD"
    } else {
        "CNY"
    };
    let multiplier = if lower.ends_with("万元") || lower.ends_with('万') || lower.ends_with('w') {
        10_000.0
    } else if lower.ends_with("千元") || lower.ends_with('千') || lower.ends_with('k') {
        1_000.0
    } else {
        1.0
    };
    let num_str: String = compact
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    if num_str.is_empty() || num_str == "." {
        return None;
    }
    let base: f64 = num_str.parse().ok()?;
    if !base.is_finite() || base <= 0.0 {
        return None;
    }
    let unit_value = base * multiplier;
    let canon_num = format_numeric_canon(unit_value);
    let normalized_key = format!("{currency}:{canon_num}");
    let symbol = if currency == "USD" { "$" } else { "¥" };
    let display_normalized = format!("{symbol}{canon_num}");
    Some(ExtractedAmount {
        raw: compact,
        currency: currency.to_string(),
        unit_value,
        normalized_key,
        display_normalized,
    })
}

/// 抽取单条消息内的全部报价/金额数字（支持 `2w` / `4w` / `20万` / `5k` / `1.5万` / `¥` / `$`），并过滤 `2week`/`5kg` 等非金额词。
pub fn extract_all_amounts(text: &str) -> Vec<ExtractedAmount> {
    static AMOUNT_ALL_RE: OnceLock<Option<Regex>> = OnceLock::new();
    let Some(re) = AMOUNT_ALL_RE.get_or_init(|| {
        Regex::new(
            r"(?i)(?:(?:¥|￥|RMB\s*|CNY\s*|USD\s*|US\$\s*|\$)\s*\d[\d,]*(?:\.\d+)?(?:\s*(?:万元|万|千元|千|[wk]))?|\d[\d,]*(?:\.\d+)?\s*(?:万元|万|千元|千|美元|美金|元|块|[wk]))",
        )
        .ok()
    }) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for m in re.find_iter(text) {
        let matched = m.as_str();
        let starts_digit = matched
            .chars()
            .next()
            .map(|c| c.is_ascii_digit())
            .unwrap_or(false);
        if starts_digit {
            let prev_blocked = text[..m.start()]
                .chars()
                .next_back()
                .map(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
                .unwrap_or(false);
            if prev_blocked {
                continue;
            }
        }
        let ends_ascii_letter = matched
            .chars()
            .next_back()
            .map(|c| c.is_ascii_alphabetic())
            .unwrap_or(false);
        if ends_ascii_letter {
            let next_blocked = text[m.end()..]
                .chars()
                .next()
                .map(|c| c.is_ascii_alphanumeric() || c == '_')
                .unwrap_or(false);
            if next_blocked {
                continue;
            }
        }
        if let Some(parsed) = parse_normalized_amount(matched) {
            out.push(parsed);
        }
    }
    out
}

fn extract_provenance_facts(
    memory_id: &str,
    session_id: &str,
    msg_id: &str,
    msg_ts: i64,
    text: &str,
    now_ts: i64,
) -> Vec<(MemoryFactClaim, bool)> {
    static DEADLINE_RE: OnceLock<Option<Regex>> = OnceLock::new();
    let deadline_re = DEADLINE_RE.get_or_init(|| {
        Regex::new(r"(?:\d{1,2}月\d{1,2}[日号]|本月\d{1,2}[日号]|周[一二三四五六日天]\d{1,2}:\d{2})").ok()
    });
    let supersedes = is_superseding_fact_update(text);
    let mut out = Vec::new();
    let mut seen_price_keys: BTreeSet<String> = BTreeSet::new();
    for amt in extract_all_amounts(text) {
        if !seen_price_keys.insert(amt.normalized_key.clone()) {
            continue;
        }
        out.push((
            MemoryFactClaim {
                fact_id: slug_hash(
                    "fact-price",
                    &format!("{memory_id}|{msg_id}|{}", amt.normalized_key),
                ),
                memory_id: memory_id.to_string(),
                category: "price".to_string(),
                claim_text: truncate_chars(text, 100),
                normalized_val: amt.display_normalized,
                source_msg_id: msg_id.to_string(),
                source_session_id: session_id.to_string(),
                source_ts: msg_ts,
                status: "active".to_string(),
                superseded_by: None,
                updated_at_ts: now_ts,
            },
            supersedes,
        ));
    }
    if let Some(re) = deadline_re.as_ref() {
        let mut seen_ddls: BTreeSet<String> = BTreeSet::new();
        for m in re.find_iter(text) {
            let norm = m.as_str().to_string();
            if !seen_ddls.insert(norm.clone()) {
                continue;
            }
            out.push((
                MemoryFactClaim {
                    fact_id: slug_hash("fact-ddl", &format!("{memory_id}|{msg_id}|{norm}")),
                    memory_id: memory_id.to_string(),
                    category: "deadline".to_string(),
                    claim_text: truncate_chars(text, 100),
                    normalized_val: norm,
                    source_msg_id: msg_id.to_string(),
                    source_session_id: session_id.to_string(),
                    source_ts: msg_ts,
                    status: "active".to_string(),
                    superseded_by: None,
                    updated_at_ts: now_ts,
                },
                supersedes,
            ));
        }
    }
    out
}

fn sync_profile_provenance_facts(
    store: &HybridStore,
    profile: &MemoryProfile,
    raw_claims: &[(String, String, i64, String)],
    now_ts: i64,
) -> Result<Vec<String>> {
    let mut ordered = raw_claims.to_vec();
    ordered.sort_by_key(|(_, _, ts, _)| *ts);
    for (sid, mid, ts, text) in ordered {
        for (claim, supersedes) in
            extract_provenance_facts(&profile.memory_id, &sid, &mid, ts, &text, now_ts)
        {
            store.upsert_memory_fact(&claim)?;
            if supersedes {
                let _ = store.supersede_memory_facts_in_category(
                    &profile.memory_id,
                    &claim.category,
                    &claim.fact_id,
                    Some(ts),
                    now_ts,
                );
            }
        }
    }

    let active_facts = store.list_memory_facts(&profile.memory_id, false)?;
    let alerts = if !active_facts.is_empty() {
        let mut by_cat: BTreeMap<String, Vec<MemoryFactClaim>> = BTreeMap::new();
        for f in active_facts {
            by_cat.entry(f.category.clone()).or_default().push(f);
        }
        let mut computed = Vec::new();
        for (cat, claims) in &by_cat {
            let mut vals: BTreeSet<String> = BTreeSet::new();
            let mut msg_ids: BTreeSet<String> = BTreeSet::new();
            for c in claims {
                if !c.normalized_val.trim().is_empty() {
                    vals.insert(c.normalized_val.clone());
                }
                if !c.source_msg_id.trim().is_empty() {
                    msg_ids.insert(c.source_msg_id.clone());
                }
            }
            if vals.len() >= 2 {
                let preview: Vec<String> = vals.iter().take(4).cloned().collect();
                let label = if cat == "price" {
                    format!("检测到多版本金额口径（{}），请核对最新定版", preview.join(" / "))
                } else {
                    format!("检测到多处不同时间节点（{}），请确认最新排期", preview.join(" / "))
                };
                computed.push(label.clone());

                if msg_ids.len() >= 2 {
                    let dedup_key = format!(
                        "fact-conflict:{}:{}:{}",
                        profile.memory_id,
                        cat,
                        slug_hash("fc", &preview.join("|"))
                    );
                    let primary_sid = profile
                        .linked_session_ids
                        .first()
                        .cloned()
                        .unwrap_or_default();
                    let evidence = claims
                        .iter()
                        .take(2)
                        .map(|c| truncate_chars(&c.claim_text, 64))
                        .collect::<Vec<_>>()
                        .join(" ｜ ");
                    let item = ProactiveItem {
                        item_id: format!("pi-{}", &slug_hash("fc", &dedup_key)[3..15]),
                        dedup_key,
                        kind: ProactiveKind::FactConflict,
                        circle: profile.circle,
                        priority: ProactivePriority::P1Important,
                        status: ProactiveStatus::Pending,
                        session_id: primary_sid,
                        session_title: profile.title.clone(),
                        title: format!("前后说法不一致 · {}", truncate_chars(&profile.title, 20)),
                        summary: label,
                        evidence_excerpt: evidence,
                        suggested_reply: String::new(),
                        matched_materials: Vec::new(),
                        subscription_id: None,
                        due_at_ts: None,
                        remind_at_ts: None,
                        notified_at_ts: None,
                        created_at_ts: now_ts,
                        updated_at_ts: now_ts,
                        waiting_on: "owner".to_string(),
                    };
                    let _ = store.upsert_proactive_item(&item, &[]);
                }
            }
        }
        computed
    } else {
        detect_fact_conflicts(&profile.key_facts)
    };
    let _ = store.update_memory_conflict_alerts(&profile.memory_id, &alerts);
    Ok(alerts)
}

fn looks_like_fact_sentence(text: &str) -> bool {
    let t = text.trim();
    if t.chars().count() < 8 {
        return false;
    }
    let markers = [
        "报价", "单价", "总价", "预算", "定版", "确认", "方案", "合同", "违约", "交期", "截关",
        "腾房", "申报", "报税", "发票", "底价", "USD", "RMB", "¥", "万", "元",
    ];
    markers.iter().any(|m| t.contains(m))
}

/// 从微信会话、联系人名录、虚拟频道、粘贴深析、行动待办与主动提醒中增量合成「人物 & 事项」长期记忆档案。
pub fn synthesize_memories(store: &HybridStore, now_ts: i64) -> Result<usize> {
    let sessions = store.list_sessions()?;
    let contacts = store.list_contacts()?;
    let todos = store.list_todos(None)?;
    let proactive = store.list_proactive_items(None, false, 120)?;
    let entries = store.list_analysis_entries("", 60)?;
    let channels = store.list_virtual_channels()?;
    let tasks = store.list_agent_tasks(40)?;
    let settings = store.load_settings()?;
    let owners = crate::personal_brain::resolve_owner_identities(store);

    let mut written = 0usize;

    // 1. 人物档案合成（Person：规范化身份主键，彻底杜绝同名联系人串档）
    struct PersonAcc {
        key: String,
        title: String,
        subtitle: String,
        circle: CircleTier,
        scope_tier: PersonScopeTier,
        key_facts: Vec<String>,
        commitments: Vec<String>,
        preferences: Vec<String>,
        linked_sessions: Vec<String>,
        workspace_path: Option<String>,
        recent_files: Vec<String>,
        raw_fact_msgs: Vec<(String, String, i64, String)>,
        source_count: usize,
    }
    let mut people: BTreeMap<String, PersonAcc> = BTreeMap::new();
    let mut session_is_group_map: BTreeMap<String, bool> = BTreeMap::new();
    let mut session_circle_map: BTreeMap<String, CircleTier> = BTreeMap::new();
    for s in &sessions {
        session_circle_map.insert(s.session_id.clone(), s.circle);
        session_is_group_map.insert(s.session_id.clone(), s.is_group);
    }

    // 1a. 已登记联系人名录（主键：contact:{contact_id}，无 contact_id 时用带序号目录键）
    let mut contact_idx = 0usize;
    for c in &contacts {
        let name = c.display_name.trim();
        if name.is_empty()
            || is_self_name(name, &settings.current_user_aliases, &owners)
            || !crate::personal_brain::is_plausible_person_name(name)
        {
            continue;
        }
        let cid = c.contact_id.trim();
        let key = if !cid.is_empty() {
            format!("contact:{cid}")
        } else {
            contact_idx += 1;
            format!("contact-dir:{contact_idx}:{}", name.to_lowercase())
        };
        let subtitle = match (&c.role_hint, &c.organization_hint) {
            (Some(r), Some(o)) if !r.is_empty() && !o.is_empty() => format!("{} · {}", r, o),
            (Some(r), _) if !r.is_empty() => r.clone(),
            (_, Some(o)) if !o.is_empty() => o.clone(),
            _ => "联系人".to_string(),
        };
        let acc = people.entry(key.clone()).or_insert_with(|| PersonAcc {
            key,
            title: name.to_string(),
            subtitle: subtitle.clone(),
            circle: CircleTier::NetworkNurture,
            scope_tier: PersonScopeTier::DirectoryOnly,
            key_facts: Vec::new(),
            commitments: Vec::new(),
            preferences: Vec::new(),
            linked_sessions: Vec::new(),
            workspace_path: None,
            recent_files: Vec::new(),
            raw_fact_msgs: Vec::new(),
            source_count: 1,
        });
        if acc.subtitle == "联系人" && subtitle != "联系人" {
            acc.subtitle = subtitle;
        }
        if !cid.is_empty() {
            push_unique_bounded(&mut acc.linked_sessions, cid, 8);
        }
    }

    // 1b. 白名单会话（1:1 对话主键 dm:{session_id}，群发言人主键 grp:{session_id}:{sender_id}）
    for s in &sessions {
        if !s.whitelisted
            || s.blacklisted
            || s.session_id == "filehelper"
            || s.session_id == "paste-archive"
            || s.circle == CircleTier::CommunityRadar
        {
            continue;
        }
        let msgs = store.get_recent_session_messages(&s.session_id, 60).unwrap_or_default();
        let binding = find_binding_for_session(&s.session_id, &s.title);
        let ws_path = binding.map(|b| b.workspace_path.to_string_lossy().to_string());
        let incoming_scope = PersonScopeTier::from_session(s.circle, s.is_group);

        if !s.is_group && !s.title.trim().is_empty() {
            if !crate::personal_brain::is_plausible_person_name(&s.title) {
                continue;
            }
            let exact_contact_key = format!("contact:{}", s.session_id.trim());
            let key = if people
                .get(&exact_contact_key)
                .map(|acc| acc.scope_tier.can_absorb(incoming_scope))
                .unwrap_or(false)
            {
                exact_contact_key
            } else {
                format!("dm:{}", s.session_id.trim())
            };
            let acc = people.entry(key.clone()).or_insert_with(|| PersonAcc {
                key,
                title: s.title.trim().to_string(),
                subtitle: s.circle.display_label().to_string(),
                circle: s.circle,
                scope_tier: incoming_scope,
                key_facts: Vec::new(),
                commitments: Vec::new(),
                preferences: Vec::new(),
                linked_sessions: Vec::new(),
                workspace_path: ws_path.clone(),
                recent_files: Vec::new(),
                raw_fact_msgs: Vec::new(),
                source_count: 0,
            });
            acc.scope_tier.absorb(incoming_scope);
            if s.circle == CircleTier::FamilyInner {
                acc.circle = CircleTier::FamilyInner;
                acc.scope_tier = PersonScopeTier::FamilyPrivate;
            } else if acc.circle == CircleTier::NetworkNurture {
                acc.circle = s.circle;
            }
            if acc.workspace_path.is_none() {
                acc.workspace_path = ws_path.clone();
            }
            push_unique_bounded(&mut acc.linked_sessions, &s.session_id, 8);
            acc.source_count += msgs.len().max(1);
            for m in msgs.iter().rev() {
                if looks_like_fact_sentence(&m.display_text) {
                    push_unique_bounded(
                        &mut acc.key_facts,
                        &truncate_chars(&m.display_text, 96),
                        8,
                    );
                    if acc.raw_fact_msgs.len() < 16 {
                        acc.raw_fact_msgs.push((
                            s.session_id.clone(),
                            m.message_id.clone(),
                            m.timestamp,
                            m.display_text.clone(),
                        ));
                    }
                }
                for f in extract_filenames_from_text(&m.display_text) {
                    push_unique_bounded(&mut acc.recent_files, &f, 8);
                }
            }
        } else {
            // 群聊中的活跃非己方关键发言人（按 (session_id, sender_id) 隔离，绝不用裸姓名做主键）
            for m in msgs.iter().rev() {
                if is_self_name(&m.sender_name, &settings.current_user_aliases, &owners)
                    || !crate::personal_brain::is_plausible_person_name(&m.sender_name)
                {
                    continue;
                }
                let sid_clean = s.session_id.trim();
                let sender_clean = m.sender_id.trim();
                let key = if !is_placeholder_sender_id(sender_clean) {
                    let exact_contact_key = format!("contact:{sender_clean}");
                    if people
                        .get(&exact_contact_key)
                        .map(|acc| acc.scope_tier.can_absorb(incoming_scope))
                        .unwrap_or(false)
                    {
                        exact_contact_key
                    } else {
                        format!("grp:{sid_clean}:{sender_clean}")
                    }
                } else {
                    format!("grp:{sid_clean}:anon:{}", m.sender_name.trim().to_lowercase())
                };
                let acc = people.entry(key.clone()).or_insert_with(|| PersonAcc {
                    key,
                    title: m.sender_name.trim().to_string(),
                    subtitle: format!("{} · {}", s.circle.display_label(), truncate_chars(&s.title, 18)),
                    circle: s.circle,
                    scope_tier: incoming_scope,
                    key_facts: Vec::new(),
                    commitments: Vec::new(),
                    preferences: Vec::new(),
                    linked_sessions: Vec::new(),
                    workspace_path: ws_path.clone(),
                    recent_files: Vec::new(),
                    raw_fact_msgs: Vec::new(),
                    source_count: 0,
                });
                acc.scope_tier.absorb(incoming_scope);
                if s.circle == CircleTier::FamilyInner {
                    acc.circle = CircleTier::FamilyInner;
                    acc.scope_tier = PersonScopeTier::FamilyPrivate;
                }
                if acc.workspace_path.is_none() {
                    acc.workspace_path = ws_path.clone();
                }
                push_unique_bounded(&mut acc.linked_sessions, &s.session_id, 8);
                acc.source_count += 1;
                if looks_like_fact_sentence(&m.display_text) {
                    push_unique_bounded(
                        &mut acc.key_facts,
                        &truncate_chars(&m.display_text, 96),
                        8,
                    );
                    if acc.raw_fact_msgs.len() < 16 {
                        acc.raw_fact_msgs.push((
                            s.session_id.clone(),
                            m.message_id.clone(),
                            m.timestamp,
                            m.display_text.clone(),
                        ));
                    }
                }
                for f in extract_filenames_from_text(&m.display_text) {
                    push_unique_bounded(&mut acc.recent_files, &f, 8);
                }
            }
        }
    }

    // 1c. 从粘贴深析台账补充人物角色与定版事实（仅在兼容作用域内唯一匹配 1 条档案时才合并，同名冲突留空不猜测）
    for e in &entries {
        let is_family_entry = sessions.iter().any(|s| {
            s.circle == CircleTier::FamilyInner
                && !s.title.is_empty()
                && (e.chat.contains(&s.title) || s.title.contains(&e.chat))
        });
        let entry_scope = if is_family_entry {
            PersonScopeTier::FamilyPrivate
        } else {
            PersonScopeTier::ChannelOrGroup
        };
        for person in &e.deep.people {
            let name = person.name.trim();
            if name.is_empty()
                || is_self_name(name, &settings.current_user_aliases, &owners)
                || !crate::personal_brain::is_plausible_person_name(name)
            {
                continue;
            }
            let norm_name = name.to_lowercase();
            let matching_keys: Vec<String> = people
                .iter()
                .filter(|(_, acc)| {
                    acc.title.trim().to_lowercase() == norm_name
                        && acc.scope_tier.can_absorb(entry_scope)
                })
                .map(|(k, _)| k.clone())
                .collect();

            let target_key = if matching_keys.len() == 1 {
                Some(matching_keys[0].clone())
            } else if matching_keys.is_empty() {
                // 若存在同名不兼容档案（如纯 1:1 私聊同名人物），新建独立作用域键绝不串档
                let new_key = format!(
                    "entry:{}:{}",
                    if is_family_entry { "family" } else { "deep" },
                    norm_name
                );
                people.entry(new_key.clone()).or_insert_with(|| PersonAcc {
                    key: new_key.clone(),
                    title: name.to_string(),
                    subtitle: if person.role.trim().is_empty() {
                        "深析台账联系人".to_string()
                    } else {
                        person.role.trim().to_string()
                    },
                    circle: if is_family_entry {
                        CircleTier::FamilyInner
                    } else {
                        CircleTier::CustomerDelivery
                    },
                    scope_tier: entry_scope,
                    key_facts: Vec::new(),
                    commitments: Vec::new(),
                    preferences: Vec::new(),
                    linked_sessions: Vec::new(),
                    workspace_path: None,
                    recent_files: Vec::new(),
                    raw_fact_msgs: Vec::new(),
                    source_count: 1,
                });
                Some(new_key)
            } else {
                // 同名歧义（>= 2 条兼容档案）：保持未关联，绝不误挂
                None
            };

            if let Some(tkey) = target_key {
                if let Some(acc) = people.get_mut(&tkey) {
                    acc.scope_tier.absorb(entry_scope);
                    if is_family_entry {
                        acc.circle = CircleTier::FamilyInner;
                        acc.scope_tier = PersonScopeTier::FamilyPrivate;
                    }
                    if !person.role.trim().is_empty() && acc.subtitle == "联系人" {
                        acc.subtitle = person.role.trim().to_string();
                    }
                    for f in &e.deep.facts {
                        push_unique_bounded(&mut acc.key_facts, &truncate_chars(f, 96), 8);
                    }
                }
            }
        }
    }

    // 1d. 关联未完成行动待办与主动提醒至人物承诺（严守兼容作用域与唯一匹配原则）
    for todo in &todos {
        if todo.completed {
            continue;
        }
        let owner_key = todo.owner_name.trim().to_lowercase();
        let line = match &todo.due_hint {
            Some(due) if !due.trim().is_empty() => format!("{}（{}）", todo.title, due.trim()),
            _ => todo.title.clone(),
        };
        let todo_circle = session_circle_map
            .get(&todo.session_id)
            .copied()
            .unwrap_or(CircleTier::CustomerDelivery);
        let todo_is_group = session_is_group_map
            .get(&todo.session_id)
            .copied()
            .unwrap_or(true);
        let todo_scope = PersonScopeTier::from_session(todo_circle, todo_is_group);

        let mut matched_key: Option<String> = None;
        if !owner_key.is_empty() {
            let session_scoped: Vec<String> = people
                .iter()
                .filter(|(_, acc)| {
                    acc.title.trim().to_lowercase() == owner_key
                        && acc.linked_sessions.iter().any(|sid| sid == &todo.session_id)
                        && acc.scope_tier.can_absorb(todo_scope)
                })
                .map(|(k, _)| k.clone())
                .collect();
            if session_scoped.len() == 1 {
                matched_key = Some(session_scoped[0].clone());
            } else if session_scoped.is_empty() {
                let global_compat: Vec<String> = people
                    .iter()
                    .filter(|(_, acc)| {
                        acc.title.trim().to_lowercase() == owner_key
                            && acc.scope_tier.can_absorb(todo_scope)
                    })
                    .map(|(k, _)| k.clone())
                    .collect();
                if global_compat.len() == 1 {
                    matched_key = Some(global_compat[0].clone());
                }
            }
        }

        if let Some(mkey) = matched_key {
            if let Some(acc) = people.get_mut(&mkey) {
                push_unique_bounded(&mut acc.commitments, &truncate_chars(&line, 88), 8);
            }
        } else if owner_key.is_empty() {
            for acc in people.values_mut() {
                if acc.linked_sessions.iter().any(|sid| sid == &todo.session_id)
                    && acc.scope_tier.can_absorb(todo_scope)
                {
                    push_unique_bounded(&mut acc.commitments, &truncate_chars(&line, 88), 8);
                }
            }
        }
    }
    for pi in &proactive {
        let pi_is_group = session_is_group_map
            .get(&pi.session_id)
            .copied()
            .unwrap_or(true);
        let pi_scope = PersonScopeTier::from_session(pi.circle, pi_is_group);
        for acc in people.values_mut() {
            if acc.linked_sessions.iter().any(|sid| sid == &pi.session_id)
                && acc.scope_tier.can_absorb(pi_scope)
            {
                push_unique_bounded(&mut acc.commitments, &truncate_chars(&pi.title, 88), 8);
                if pi.circle == CircleTier::FamilyInner {
                    acc.circle = CircleTier::FamilyInner;
                    acc.scope_tier = PersonScopeTier::FamilyPrivate;
                }
            }
        }
    }

    // 解除旧版 48 人硬截断：按承诺、工作区、活跃度排序，保留前 200 位真实活跃联系人
    let mut ranked_people: Vec<PersonAcc> = people.into_values().collect();
    ranked_people.sort_by(|a, b| {
        b.commitments
            .len()
            .cmp(&a.commitments.len())
            .then_with(|| b.workspace_path.is_some().cmp(&a.workspace_path.is_some()))
            .then_with(|| b.source_count.cmp(&a.source_count))
            .then_with(|| a.key.cmp(&b.key))
    });

    for acc in ranked_people.into_iter().take(200) {
        let summary = if !acc.commitments.is_empty() {
            format!(
                "{}（{}），当前有 {} 项待跟进承诺：{}",
                acc.title,
                acc.subtitle,
                acc.commitments.len(),
                truncate_chars(&acc.commitments[0], 64)
            )
        } else if !acc.key_facts.is_empty() {
            format!(
                "{}（{}），最近关键信息：{}",
                acc.title,
                acc.subtitle,
                truncate_chars(&acc.key_facts[0], 68)
            )
        } else {
            format!("{}（{}），已纳入本机长期人物档案。", acc.title, acc.subtitle)
        };
        let profile = MemoryProfile {
            memory_id: slug_hash("mem-person", &acc.key),
            kind: MemoryEntityKind::Person,
            title: acc.title,
            subtitle: acc.subtitle,
            circle: acc.circle,
            summary,
            key_facts: acc.key_facts,
            commitments: acc.commitments,
            preferences: acc.preferences,
            linked_session_ids: acc.linked_sessions,
            linked_channel_id: None,
            workspace_path: acc.workspace_path,
            recent_files: acc.recent_files,
            pinned: false,
            manual_notes: String::new(),
            source_count: acc.source_count.max(1),
            updated_ts: now_ts,
        };
        let saved = upsert_memory_profile_guarded(store, &profile, true)?;
        let _ = sync_profile_provenance_facts(store, &saved, &acc.raw_fact_msgs, now_ts);
        written += 1;
    }

    // 2. 事项/项目档案合成（Matter）
    let mut seen_matters: HashSet<String> = HashSet::new();

    // 2a. 从已建档虚拟 #频道合成事项档案（跳过围观社群与无实质事实/待办的空壳频道）
    let sparse_workspace = channels.len() <= 6;
    for ch in &channels {
        if ch.channel_id == TRIAGE_INBOX_CHANNEL_ID
            || ch.archived
            || ch.circle == CircleTier::CommunityRadar
        {
            continue;
        }
        let spans = store.list_channel_spans(&ch.channel_id, 20).unwrap_or_default();
        let mut linked_sessions = Vec::new();
        let mut key_facts = Vec::new();
        let mut recent_files = Vec::new();
        let mut commitments = Vec::new();
        let mut source_count = 0usize;

        for sp in &spans {
            push_unique_bounded(&mut linked_sessions, &sp.session_id, 10);
            source_count += sp.message_count;
            for f in &sp.extracted_files {
                push_unique_bounded(&mut recent_files, f, 10);
            }
            for m in &sp.messages {
                if looks_like_fact_sentence(&m.display_text) {
                    push_unique_bounded(
                        &mut key_facts,
                        &format!("{}: {}", m.sender_name, truncate_chars(&m.display_text, 84)),
                        8,
                    );
                }
            }
        }
        for todo in &todos {
            if !todo.completed && linked_sessions.iter().any(|sid| sid == &todo.session_id) {
                push_unique_bounded(&mut commitments, &todo.title, 8);
            }
        }
        for task in &tasks {
            if linked_sessions.iter().any(|sid| sid == &task.source_session_id)
                && task.status != "dismissed"
            {
                push_unique_bounded(
                    &mut commitments,
                    &format!("[分身任务·{}] {}", task.status, task.title),
                    8,
                );
            }
        }
        let ws = linked_sessions
            .iter()
            .find_map(|sid| find_binding_for_session(sid, &ch.display_name))
            .map(|b| b.workspace_path.to_string_lossy().to_string());

        if !sparse_workspace
            && !ch.pinned
            && ch.kind != ChannelKind::FamilyPrivate
            && ws.is_none()
            && key_facts.is_empty()
            && commitments.is_empty()
        {
            continue;
        }

        let subtitle = match &ch.primary_domain {
            Some(dom) if !dom.is_empty() => format!("{} · {}", ch.circle.display_label(), dom),
            _ => ch.circle.display_label().to_string(),
        };
        let circle = if ch.kind == ChannelKind::FamilyPrivate {
            CircleTier::FamilyInner
        } else {
            ch.circle
        };
        let summary = if !ch.summary_snapshot.trim().is_empty() {
            truncate_chars(&ch.summary_snapshot, 120)
        } else if !key_facts.is_empty() {
            format!("围绕「{}」累计 {} 条记录：{}", ch.display_name, source_count, key_facts[0])
        } else {
            format!("「{}」跨会话事项档案（已汇聚 {} 个话轮）。", ch.display_name, spans.len())
        };
        let mid = slug_hash("mem-matter", &ch.channel_id);
        seen_matters.insert(mid.clone());
        let profile = MemoryProfile {
            memory_id: mid,
            kind: MemoryEntityKind::Matter,
            title: ch.display_name.clone(),
            subtitle,
            circle,
            summary,
            key_facts,
            commitments,
            preferences: Vec::new(),
            linked_session_ids: linked_sessions,
            linked_channel_id: Some(ch.channel_id.clone()),
            workspace_path: ws,
            recent_files,
            pinned: ch.pinned,
            manual_notes: String::new(),
            source_count: source_count.max(1),
            updated_ts: now_ts,
        };
        store.upsert_memory_profile(&profile, true)?;
        written += 1;
    }

    // 2b. 从粘贴深析台账补充独立事项档案
    for e in &entries {
        let title = if e.chat.trim().is_empty() {
            truncate_chars(&e.summary, 28)
        } else {
            e.chat.trim().to_string()
        };
        if title.is_empty() {
            continue;
        }
        let mid = slug_hash("mem-matter-entry", &title);
        if seen_matters.contains(&mid) {
            continue;
        }
        seen_matters.insert(mid.clone());

        let mut facts = Vec::new();
        for f in &e.deep.facts {
            push_unique_bounded(&mut facts, f, 8);
        }
        for d in &e.deep.decisions {
            push_unique_bounded(&mut facts, &format!("定版：{}（{}）", d.decision, d.reason), 8);
        }
        let mut commitments = Vec::new();
        for t in &e.todos {
            push_unique_bounded(&mut commitments, &format!("{}（{}）", t.task, t.due), 8);
        }
        let is_family = sessions.iter().any(|s| {
            s.circle == CircleTier::FamilyInner
                && !s.title.is_empty()
                && (e.chat.contains(&s.title) || s.title.contains(&e.chat))
        });
        let profile = MemoryProfile {
            memory_id: mid,
            kind: MemoryEntityKind::Matter,
            title,
            subtitle: "深析定版事项".to_string(),
            circle: if is_family {
                CircleTier::FamilyInner
            } else {
                CircleTier::CustomerDelivery
            },
            summary: truncate_chars(&e.summary, 140),
            key_facts: facts,
            commitments,
            preferences: e.deep.risks.iter().take(4).cloned().collect(),
            linked_session_ids: Vec::new(),
            linked_channel_id: None,
            workspace_path: None,
            recent_files: Vec::new(),
            pinned: false,
            manual_notes: String::new(),
            source_count: 1,
            updated_ts: now_ts,
        };
        store.upsert_memory_profile(&profile, true)?;
        written += 1;
    }

    Ok(written)
}

/// 四层受众记忆作用域（OpenWaka 4-Scope Memory 隔离）：
/// - `FamilyPrivate`：家人私密圈，绝对不注入任何非家庭上下文；
/// - `PersonalOneToOne`：仅来自 1v1 私聊、未绑定客户工作区/公共频道的个人记忆，绝不泄漏进外部群聊提示词；
/// - `ChannelOrGroup`：绑定特定群聊/频道的上下文记忆；
/// - `WorkspaceShared`：绑定客户工作区的共享项目记忆。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryAudienceScope {
    FamilyPrivate,
    PersonalOneToOne,
    ChannelOrGroup,
    WorkspaceShared,
}

/// 判定一条长期记忆档案所属的四层受众作用域。
pub fn classify_profile_audience_scope(
    store: &HybridStore,
    prof: &MemoryProfile,
) -> MemoryAudienceScope {
    if prof.circle == CircleTier::FamilyInner {
        return MemoryAudienceScope::FamilyPrivate;
    }
    if prof
        .workspace_path
        .as_deref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
    {
        return MemoryAudienceScope::WorkspaceShared;
    }
    if prof.linked_channel_id.is_some() {
        return MemoryAudienceScope::ChannelOrGroup;
    }
    if !prof.linked_session_ids.is_empty() {
        let mut saw_any_session = false;
        let mut all_one_to_one = true;
        for sid in &prof.linked_session_ids {
            if let Ok(Some(sess)) = store.get_session(sid) {
                saw_any_session = true;
                if sess.is_group {
                    all_one_to_one = false;
                    break;
                }
            }
        }
        if saw_any_session && all_one_to_one {
            return MemoryAudienceScope::PersonalOneToOne;
        }
    }
    MemoryAudienceScope::ChannelOrGroup
}

/// 生成定时/周期任务的受众指纹（用于 Audience-Change Reset：换会话、换圈层、单聊转群聊或群成员变更时自动清空任务笔记）。
pub fn compute_task_audience_fingerprint(
    session_id: &str,
    circle: CircleTier,
    is_group: bool,
    participant_keys: &[String],
) -> String {
    let mut sorted: Vec<String> = participant_keys
        .iter()
        .map(|k| k.trim().to_lowercase())
        .filter(|k| !k.is_empty())
        .collect();
    sorted.sort();
    sorted.dedup();
    let mut hasher = Sha256::new();
    hasher.update(sorted.join(",").as_bytes());
    let digest = hasher.finalize();
    let hash_hex = format!(
        "{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        digest[0], digest[1], digest[2], digest[3], digest[4], digest[5]
    );
    format!(
        "{}|{:?}|{}|{}",
        session_id.trim(),
        circle,
        if is_group { "group" } else { "dm" },
        hash_hex
    )
}

/// 受众指纹变化时原子清空跨轮任务记忆，防止单聊/内部群上下文经定时任务侧信道带出到新受众。
pub fn reconcile_task_notes_for_audience(
    prev_fingerprint: &str,
    next_fingerprint: &str,
    existing_notes: &str,
) -> (String, bool) {
    if !prev_fingerprint.trim().is_empty() && prev_fingerprint.trim() != next_fingerprint.trim() {
        return (String::new(), true);
    }
    (existing_notes.to_string(), false)
}

/// 为当前智能体轮次/后台任务召回相关长期记忆。
/// 隐私硬闸：
/// 1. 非 `FamilyInner` 会话绝对过滤掉全部 `FamilyInner` 记忆档案；
/// 2. 目标会话为多人群聊（`is_group = true`）时，硬过滤纯 1v1 私聊记忆（`PersonalOneToOne`），
///    除非该档案显式关联到当前群会话或当前 `#频道`，防止 1v1 私聊底价/底牌泄露进外部合作或客户群。
pub fn recall_memories_for_agent(
    store: &HybridStore,
    session_id: &str,
    channel_id: &str,
    query: &str,
    limit: usize,
) -> Result<Vec<MemoryProfile>> {
    let target_session = if !session_id.trim().is_empty() {
        store.get_session(session_id)?
    } else {
        None
    };
    let is_family_context = if let Some(ref s) = target_session {
        s.circle == CircleTier::FamilyInner
    } else if !channel_id.trim().is_empty() {
        channel_id == "ch-family-private"
    } else {
        false
    };
    let target_is_group = target_session.as_ref().map(|s| s.is_group).unwrap_or(false);

    let all = store.list_memory_profiles(None, "", is_family_context, 120)?;
    let now_ts = chrono::Utc::now().timestamp();
    let q_lower = query.trim().to_lowercase();
    let mut q_terms: Vec<String> = q_lower
        .split(|c: char| c.is_whitespace() || matches!(c, '，' | '。' | '、' | ',' | '.' | '？' | '?'))
        .filter(|t| t.chars().count() >= 2)
        .map(str::to_string)
        .collect();
    for seg in segment_for_fts(&q_lower).split_whitespace() {
        if seg.chars().count() >= 2 && !q_terms.iter().any(|existing| existing == seg) {
            q_terms.push(seg.to_string());
        }
    }

    let mut scored: Vec<(i32, MemoryProfile)> = Vec::new();
    for prof in all {
        if !is_family_context && prof.circle == CircleTier::FamilyInner {
            continue;
        }
        if target_is_group {
            let scope = classify_profile_audience_scope(store, &prof);
            if scope == MemoryAudienceScope::PersonalOneToOne {
                let explicitly_linked_session =
                    !session_id.is_empty() && prof.linked_session_ids.iter().any(|s| s == session_id);
                let explicitly_linked_channel =
                    !channel_id.is_empty() && prof.linked_channel_id.as_deref() == Some(channel_id);
                if !explicitly_linked_session && !explicitly_linked_channel {
                    continue;
                }
            }
        }
        let mut score = 0i32;
        if !session_id.is_empty() && prof.linked_session_ids.iter().any(|s| s == session_id) {
            score += 100;
        }
        if !channel_id.is_empty() && prof.linked_channel_id.as_deref() == Some(channel_id) {
            score += 90;
        }
        if prof.pinned {
            score += 20;
        }
        if !q_lower.is_empty() {
            let hay = format!(
                "{} {} {} {} {} {}",
                prof.title,
                prof.subtitle,
                prof.summary,
                prof.manual_notes,
                prof.key_facts.join(" "),
                prof.commitments.join(" ")
            )
            .to_lowercase();
            if hay.contains(&q_lower) {
                score += 60;
            }
            for term in &q_terms {
                if hay.contains(term.as_str()) {
                    score += 18;
                }
            }
        }
        if score > 0 {
            if now_ts.saturating_sub(prof.updated_ts) <= 7 * 24 * 3600 {
                score += 12;
            }
            scored.push((score, prof));
        }
    }

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.updated_ts.cmp(&a.1.updated_ts)));
    Ok(scored
        .into_iter()
        .take(limit.clamp(1, 8))
        .map(|(_, p)| p)
        .collect())
}

/// 将召回的长期记忆格式化为可安全注入智能体提示词的只读背景段落（内置敏感信息脱敏）。
pub fn format_memories_for_prompt(profiles: &[MemoryProfile]) -> String {
    if profiles.is_empty() {
        return String::new();
    }
    let mut out = String::from("\n## 长期记忆档案（人物与事项·只读背景）\n");
    for p in profiles {
        let kind_label = match p.kind {
            MemoryEntityKind::Person => "人物",
            MemoryEntityKind::Matter => "事项",
        };
        out.push_str(&format!(
            "- [{}] {}（{}）: {}\n",
            kind_label,
            p.title,
            p.subtitle,
            redact_sensitive_for_llm(&p.summary)
        ));
        if !p.manual_notes.trim().is_empty() {
            out.push_str(&format!(
                "  · 人工备注（高优遵循）：{}\n",
                redact_sensitive_for_llm(&p.manual_notes)
            ));
        }
        if !p.key_facts.is_empty() {
            let joined = p.key_facts.iter().take(4).cloned().collect::<Vec<_>>().join("；");
            out.push_str(&format!("  · 关键定版事实：{}\n", redact_sensitive_for_llm(&joined)));
        }
        if !p.commitments.is_empty() {
            let joined = p.commitments.iter().take(4).cloned().collect::<Vec<_>>().join("；");
            out.push_str(&format!("  · 未完承诺与节点：{}\n", redact_sensitive_for_llm(&joined)));
        }
        if !p.preferences.is_empty() {
            let joined = p.preferences.iter().take(3).cloned().collect::<Vec<_>>().join("；");
            out.push_str(&format!("  · 偏好与风险提示：{}\n", redact_sensitive_for_llm(&joined)));
        }
        if let Some(ws) = p.workspace_path.as_deref().filter(|s| !s.trim().is_empty()) {
            out.push_str(&format!("  · 关联工作区：{}\n", ws));
        }
        let conflicts = detect_fact_conflicts(&p.key_facts);
        if !conflicts.is_empty() {
            out.push_str(&format!(
                "  · 口径变动预警：{}\n",
                redact_sensitive_for_llm(&conflicts.join("；"))
            ));
        }
    }
    out
}

/// 将分身主理人自我人设档案格式化为只读身份设定段，注入每次智能体对话与派单。
pub fn format_persona_for_prompt(persona: &PersonalAgentPersona) -> String {
    let name = persona.owner_name.trim();
    let role = persona.role_title.trim();
    let org = persona.organization.trim();
    let style = persona.reply_style.trim();
    let taboos = persona.taboo_redlines.trim();
    let focus = persona.focus_priorities.trim();
    if name.is_empty() && role.is_empty() && style.is_empty() && taboos.is_empty() {
        return String::new();
    }
    let mut out = String::from("\n## 主理人分身设定（回复风格与行为红线）\n");
    if !name.is_empty() || !role.is_empty() || !org.is_empty() {
        let mut parts = Vec::new();
        if !name.is_empty() {
            parts.push(name.to_string());
        }
        if !role.is_empty() {
            parts.push(role.to_string());
        }
        if !org.is_empty() {
            parts.push(org.to_string());
        }
        out.push_str(&format!("- 身份：{}\n", parts.join(" · ")));
    }
    if !style.is_empty() {
        out.push_str(&format!("- 微信回复口吻：{}\n", style));
    }
    if !taboos.is_empty() {
        out.push_str(&format!("- 绝对红线：{}\n", taboos));
    }
    if !focus.is_empty() {
        out.push_str(&format!("- 当前高优重心：{}\n", focus));
    }
    out
}

/// 检测同一人物或事项的多个事实条目之间是否存在多版本金额或不同截止日期口径变动。
pub fn detect_fact_conflicts(facts: &[String]) -> Vec<String> {
    if facts.len() < 2 {
        return Vec::new();
    }
    static DATE_RE: OnceLock<Option<Regex>> = OnceLock::new();
    let date_re = DATE_RE.get_or_init(|| {
        Regex::new(r"(?:\d{1,2}月\d{1,2}[日号]|本月\d{1,2}[日号]|周[一二三四五六日天]\d{1,2}:\d{2})").ok()
    });

    let mut amounts_by_norm: BTreeMap<String, String> = BTreeMap::new();
    let mut deadlines: BTreeSet<String> = BTreeSet::new();
    for fact in facts {
        for amt in extract_all_amounts(fact) {
            amounts_by_norm.entry(amt.normalized_key).or_insert(amt.raw);
        }
        if let Some(re) = date_re.as_ref() {
            for m in re.find_iter(fact) {
                deadlines.insert(m.as_str().to_string());
            }
        }
    }

    let mut alerts = Vec::new();
    if amounts_by_norm.len() >= 2 {
        let preview: Vec<String> = amounts_by_norm.into_values().take(4).collect();
        alerts.push(format!(
            "检测到多版本金额口径（{}），请核对最新定版",
            preview.join(" / ")
        ));
    }
    if deadlines.len() >= 2 {
        let preview: Vec<String> = deadlines.into_iter().take(4).collect();
        alerts.push(format!(
            "检测到多处不同时间节点（{}），请确认最新排期",
            preview.join(" / ")
        ));
    }
    alerts
}

/// 收集指定非家人人物档案对应的近期朋友圈动态摘要（严守 FamilyInner 硬隐私锁）。
pub fn collect_profile_recent_moments(store: &HybridStore, prof: &MemoryProfile) -> Vec<String> {
    if prof.circle == CircleTier::FamilyInner || prof.kind != MemoryEntityKind::Person {
        return Vec::new();
    }
    let mut out = Vec::new();
    for sid in &prof.linked_session_ids {
        if let Ok(items) = store.list_contact_moments(Some(sid), 3) {
            for item in items {
                if item.circle == CircleTier::FamilyInner {
                    continue;
                }
                let line = if item.time_str.is_empty() {
                    truncate_chars(&item.content, 80)
                } else {
                    format!("[{}] {}", item.time_str, truncate_chars(&item.content, 72))
                };
                if !out.iter().any(|x| x == &line) && out.len() < 4 {
                    out.push(line);
                }
            }
        }
    }
    out
}

/// 将长期记忆档案序列化为面向前端的 JSON，并动态附带溯源口径变动提示与非家人朋友圈动态。
pub fn enrich_memory_profile_json(store: &HybridStore, prof: &MemoryProfile) -> Value {
    let mut val = serde_json::to_value(prof).unwrap_or_else(|_| json!({}));
    let active_facts = store.list_memory_facts(&prof.memory_id, false).unwrap_or_default();
    let conflicts = if !active_facts.is_empty() {
        store
            .get_memory_conflict_alerts_stored(&prof.memory_id)
            .unwrap_or_default()
    } else {
        detect_fact_conflicts(&prof.key_facts)
    };
    let moments = collect_profile_recent_moments(store, prof);
    if let Some(obj) = val.as_object_mut() {
        obj.insert("conflict_alerts".to_string(), json!(conflicts));
        obj.insert("recent_moments".to_string(), json!(moments));
        obj.insert("fact_claims".to_string(), json!(active_facts));
    }
    val
}

/// 批量将长期记忆档案序列化为前端 JSON，用单次批量查询拉取非家人朋友圈动态，彻底消除 N+1。
pub fn enrich_memory_profiles_batch(store: &HybridStore, profiles: &[MemoryProfile]) -> Vec<Value> {
    if profiles.is_empty() {
        return Vec::new();
    }
    let mut contact_ids: Vec<String> = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    for prof in profiles {
        if prof.circle == CircleTier::FamilyInner || prof.kind != MemoryEntityKind::Person {
            continue;
        }
        for sid in &prof.linked_session_ids {
            let trimmed = sid.trim();
            if !trimmed.is_empty() && seen_ids.insert(trimmed.to_string()) {
                contact_ids.push(trimmed.to_string());
            }
        }
    }

    let moments_by_contact = store
        .list_contact_moments_for_contacts(&contact_ids, 3)
        .unwrap_or_default();

    let mut stored_conflicts: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut fact_backed_ids: HashSet<String> = HashSet::new();
    if let Ok(mut stmt) = store
        .raw_conn()
        .prepare("SELECT DISTINCT memory_id FROM memory_facts")
    {
        if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
            for mid in rows.flatten() {
                fact_backed_ids.insert(mid);
            }
        }
    }
    if !fact_backed_ids.is_empty() {
        if let Ok(mut stmt) = store
            .raw_conn()
            .prepare("SELECT memory_id, conflict_alerts_json FROM memory_profiles WHERE conflict_alerts_json != '[]'")
        {
            if let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) {
                for (mid, raw) in rows.flatten() {
                    if let Ok(parsed) = serde_json::from_str::<Vec<String>>(&raw) {
                        stored_conflicts.insert(mid, parsed);
                    }
                }
            }
        }
    }

    profiles
        .iter()
        .map(|prof| {
            let mut val = serde_json::to_value(prof).unwrap_or_else(|_| json!({}));
            let conflicts = if fact_backed_ids.contains(&prof.memory_id) {
                stored_conflicts
                    .get(&prof.memory_id)
                    .cloned()
                    .unwrap_or_default()
            } else {
                detect_fact_conflicts(&prof.key_facts)
            };
            let mut moments = Vec::new();
            if prof.circle != CircleTier::FamilyInner && prof.kind == MemoryEntityKind::Person {
                for sid in &prof.linked_session_ids {
                    if let Some(items) = moments_by_contact.get(sid) {
                        for item in items {
                            if item.circle == CircleTier::FamilyInner {
                                continue;
                            }
                            let line = if item.time_str.is_empty() {
                                truncate_chars(&item.content, 80)
                            } else {
                                format!("[{}] {}", item.time_str, truncate_chars(&item.content, 72))
                            };
                            if !moments.iter().any(|x| x == &line) && moments.len() < 4 {
                                moments.push(line);
                            }
                        }
                    }
                }
            }
            if let Some(obj) = val.as_object_mut() {
                obj.insert("conflict_alerts".to_string(), json!(conflicts));
                obj.insert("recent_moments".to_string(), json!(moments));
            }
            val
        })
        .collect()
}

/// 裁决一条长期记忆的前后说法冲突（`resolve_fact_conflict` RPC 权威实现）：
/// 保留胜出口径并将同类别旧冲突条目置 `superseded`，刷新档案并写入哈希链审计。
pub fn resolve_fact_conflict(
    store: &HybridStore,
    memory_id: &str,
    fact_id: Option<&str>,
    winning_claim: &str,
    now_ts: i64,
) -> Result<Value> {
    let mid = memory_id.trim();
    let claim = winning_claim.trim();
    if mid.is_empty() || claim.is_empty() {
        return Err(crate::error::WeSlackError::InvalidInput(
            "memory_id 与 winning_claim 均不能为空".to_string(),
        ));
    }
    let mut prof = store
        .get_memory_profile(mid)?
        .ok_or_else(|| crate::error::WeSlackError::InvalidInput(format!("未找到记忆档案 {mid}")))?;

    let existing_facts = store.list_memory_facts(mid, true)?;
    let chosen_cat = fact_id
        .and_then(|fid| existing_facts.iter().find(|f| f.fact_id == fid))
        .map(|f| f.category.clone())
        .unwrap_or_else(|| {
            if claim.contains('月') || claim.contains('日') || claim.contains('号') || claim.contains('周') {
                "deadline".to_string()
            } else {
                "price".to_string()
            }
        });
    let keep_fid = fact_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| slug_hash("fact-manual", &format!("{mid}|{chosen_cat}|{claim}")));

    let authoritative = MemoryFactClaim {
        fact_id: keep_fid.clone(),
        memory_id: mid.to_string(),
        category: chosen_cat.clone(),
        claim_text: truncate_chars(claim, 120),
        normalized_val: truncate_chars(claim, 48),
        source_msg_id: "manual_resolution".to_string(),
        source_session_id: prof.linked_session_ids.first().cloned().unwrap_or_default(),
        source_ts: now_ts,
        status: "active".to_string(),
        superseded_by: None,
        updated_at_ts: now_ts,
    };
    store.upsert_memory_fact(&authoritative)?;
    let _ = store.supersede_memory_facts_in_category(mid, &chosen_cat, &keep_fid, None, now_ts)?;

    let mut next_facts: Vec<String> = vec![format!("已核定：{}", truncate_chars(claim, 96))];
    for f in &prof.key_facts {
        let keep_old = detect_fact_conflicts(&[claim.to_string(), f.clone()]).is_empty();
        if keep_old && !next_facts.iter().any(|x| x == f) && next_facts.len() < 12 {
            next_facts.push(f.clone());
        }
    }
    prof.key_facts = next_facts;
    prof.updated_ts = now_ts;
    let _ = store.upsert_memory_profile(&prof, false)?;

    let remaining_active = store.list_memory_facts(mid, false)?;
    let mut by_cat: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for f in remaining_active {
        if !f.normalized_val.trim().is_empty() {
            by_cat.entry(f.category).or_default().insert(f.normalized_val);
        }
    }
    let mut remaining_alerts = Vec::new();
    for (cat, vals) in by_cat {
        if vals.len() >= 2 {
            let preview: Vec<String> = vals.into_iter().take(4).collect();
            if cat == "price" {
                remaining_alerts.push(format!("检测到多版本金额口径（{}），请核对最新定版", preview.join(" / ")));
            } else {
                remaining_alerts.push(format!("检测到多处不同时间节点（{}），请确认最新排期", preview.join(" / ")));
            }
        }
    }
    let _ = store.update_memory_conflict_alerts(mid, &remaining_alerts);

    let _ = store.raw_conn().execute(
        "UPDATE proactive_items
         SET status = 'done', updated_at_ts = ?1
         WHERE kind = 'fact_conflict'
           AND status IN ('pending', 'notified', 'snoozed')
           AND dedup_key LIKE ?2",
        rusqlite::params![now_ts, format!("fact-conflict:{mid}:%")],
    );
    let _ = store.bump_proactive_rev();

    let is_family = prof.circle == CircleTier::FamilyInner;
    let _ = crate::ops_engine::append_audit_event(
        store.raw_conn(),
        now_ts,
        "owner",
        "fact_conflict.resolved",
        "memory_profile",
        mid,
        "{}",
        &json!({ "category": chosen_cat, "fact_id": keep_fid, "winning_claim": claim }).to_string(),
        "{}",
        is_family,
    );

    Ok(json!({
        "ok": true,
        "memory_id": mid,
        "remaining_conflicts": remaining_alerts
    }))
}

/// 统一主分身每日晨报 / 晚间复盘结构化节奏简报（`get_daily_rhythm_brief` 权威实现）。
/// - `include_family_local == false` 时严格清空 `family_care_local` 且绝不泄露家人记录；
/// - 本地视图按 `(date_key, mode, proactive_rev)` 缓存至 `daily_briefs` 表（热读 <2ms）。
pub fn build_daily_rhythm_brief(
    store: &HybridStore,
    mode: &str,
    now_ts: i64,
    include_family_local: bool,
    force_refresh: bool,
) -> Result<DailyRhythmBrief> {
    let local_dt = chrono::TimeZone::timestamp_opt(&chrono::Local, now_ts, 0)
        .single()
        .unwrap_or_else(chrono::Local::now);
    let date_key = local_dt.format("%Y-%m-%d").to_string();
    let resolved_mode = match mode.trim().to_ascii_lowercase().as_str() {
        "morning" => "morning",
        "evening" => "evening",
        _ => {
            if chrono::Timelike::hour(&local_dt) >= 17 {
                "evening"
            } else {
                "morning"
            }
        }
    };
    let rev = store.current_proactive_rev().unwrap_or(0);

    if include_family_local && !force_refresh {
        if let Ok(Some((cached_rev, payload_json, _))) =
            store.get_cached_daily_brief(&date_key, resolved_mode)
        {
            if cached_rev == rev {
                if let Ok(parsed) = serde_json::from_str::<DailyRhythmBrief>(&payload_json) {
                    return Ok(parsed);
                }
            }
        }
    }

    let (day_start_ts, day_end_ts) = crate::temporal::local_day_bounds_ts(local_dt.date_naive(), None);
    let sessions = store.list_sessions().unwrap_or_default();
    let family_sids: HashSet<String> = sessions
        .iter()
        .filter(|s| s.circle == CircleTier::FamilyInner)
        .map(|s| s.session_id.clone())
        .collect();
    let session_titles: BTreeMap<String, String> = sessions
        .iter()
        .map(|s| (s.session_id.clone(), s.title.clone()))
        .collect();

    let mut must_decide: Vec<BriefActionItem> = Vec::new();
    let mut family_care_local: Vec<BriefActionItem> = Vec::new();
    let mut slipped_today: Vec<BriefActionItem> = Vec::new();
    let mut closed_today: Vec<String> = Vec::new();

    for task in store.list_agent_tasks(40).unwrap_or_default() {
        if family_sids.contains(&task.source_session_id) {
            continue;
        }
        if task.status == "needs_confirmation" && must_decide.len() < 5 {
            must_decide.push(BriefActionItem {
                id: task.task_id,
                title: truncate_chars(&task.title, 44),
                summary: "分身已准备就绪，等你拍板回传".to_string(),
                priority: "p0_urgent".to_string(),
                kind: "agent_task".to_string(),
                session_id: task.source_session_id,
                session_title: task.source_session_title,
                memory_id: None,
                due_at_ts: None,
                waiting_on: "owner".to_string(),
            });
        } else if task.status == "done" && task.updated_at_or_created() >= day_start_ts && closed_today.len() < 8 {
            closed_today.push(format!("完成分身任务：{}", truncate_chars(&task.title, 36)));
        }
    }

    let active_cmts = crate::ops_engine::list_commitments(
        store.raw_conn(),
        None,
        None,
        Some("active"),
        include_family_local,
    )
    .unwrap_or_default();
    let mut waiting_nudges: Vec<BriefActionItem> = Vec::new();
    for cmt in &active_cmts {
        let is_fam = cmt.circle == "family_inner";
        if is_fam && !include_family_local {
            continue;
        }
        let stitle = session_titles
            .get(&cmt.scope_id)
            .cloned()
            .unwrap_or_else(|| cmt.scope_id.clone());
        let is_overdue = cmt.due_at_ts.map(|d| d < now_ts).unwrap_or(false);
        let due_today = cmt
            .due_at_ts
            .map(|d| d >= day_start_ts && d < day_end_ts)
            .unwrap_or(false);
        let entry = BriefActionItem {
            id: cmt.commitment_id.clone(),
            title: truncate_chars(&cmt.text, 44),
            summary: if is_overdue {
                "已超期，建议优先处理".to_string()
            } else if due_today {
                "今日到期".to_string()
            } else {
                truncate_chars(&cmt.evidence_excerpt, 72)
            },
            priority: if is_overdue {
                "p0_urgent".to_string()
            } else {
                "p1_important".to_string()
            },
            kind: "commitment".to_string(),
            session_id: if cmt.scope_kind == "session" {
                cmt.scope_id.clone()
            } else {
                String::new()
            },
            session_title: stitle,
            memory_id: None,
            due_at_ts: cmt.due_at_ts,
            waiting_on: cmt.waiting_on.clone(),
        };
        if is_fam {
            if family_care_local.len() < 5 {
                family_care_local.push(entry);
            }
            continue;
        }
        if matches!(cmt.waiting_on.as_str(), "counterparty" | "external") {
            if waiting_nudges.len() < 6 {
                waiting_nudges.push(entry);
            }
        } else {
            if is_overdue && slipped_today.len() < 6 {
                slipped_today.push(entry.clone());
            }
            if (is_overdue || due_today || cmt.pinned) && must_decide.len() < 5 {
                must_decide.push(entry);
            }
        }
    }

    for fc in crate::ops_engine::list_commitments(
        store.raw_conn(),
        None,
        None,
        Some("fulfilled"),
        include_family_local,
    )
    .unwrap_or_default()
    {
        if fc.updated_at_ts >= day_start_ts && closed_today.len() < 10 {
            closed_today.push(format!("已履约：{}", truncate_chars(&fc.text, 40)));
        }
    }

    let all_proactive = store.list_proactive_items(None, true, 160).unwrap_or_default();
    for item in &all_proactive {
        if item.session_id == "daily-brief" {
            continue;
        }
        if item.circle == CircleTier::FamilyInner {
            if include_family_local && item.status.is_open() && family_care_local.len() < 5 {
                family_care_local.push(BriefActionItem {
                    id: item.item_id.clone(),
                    title: truncate_chars(&item.title, 44),
                    summary: truncate_chars(&item.summary, 84),
                    priority: item.priority.as_str().to_string(),
                    kind: item.kind.as_str().to_string(),
                    session_id: item.session_id.clone(),
                    session_title: item.session_title.clone(),
                    memory_id: None,
                    due_at_ts: item.due_at_ts,
                    waiting_on: item.waiting_on.clone(),
                });
            }
            continue;
        }
        if !item.status.is_open() {
            if matches!(item.status, ProactiveStatus::Done | ProactiveStatus::AutoResolved)
                && item.updated_at_ts >= day_start_ts
                && closed_today.len() < 10
            {
                closed_today.push(format!(
                    "{}：{}",
                    truncate_chars(&item.session_title, 16),
                    truncate_chars(&item.title, 30)
                ));
            }
            continue;
        }
        if matches!(item.priority, ProactivePriority::P0Urgent | ProactivePriority::P1Important) {
            let entry = BriefActionItem {
                id: item.item_id.clone(),
                title: truncate_chars(&item.title, 44),
                summary: truncate_chars(&item.summary, 84),
                priority: item.priority.as_str().to_string(),
                kind: item.kind.as_str().to_string(),
                session_id: item.session_id.clone(),
                session_title: item.session_title.clone(),
                memory_id: None,
                due_at_ts: item.due_at_ts,
                waiting_on: item.waiting_on.clone(),
            };
            if must_decide.len() < 5
                && !must_decide.iter().any(|x| x.session_id == entry.session_id && !entry.session_id.is_empty())
            {
                must_decide.push(entry.clone());
            }
            if item.priority == ProactivePriority::P0Urgent
                && now_ts.saturating_sub(item.created_at_ts) >= 2 * 3600
                && slipped_today.len() < 6
            {
                slipped_today.push(entry);
            }
        }
    }

    let mut fact_conflicts: Vec<BriefActionItem> = Vec::new();
    for prof in store.list_memory_profiles(None, "", false, 80).unwrap_or_default() {
        if prof.circle == CircleTier::FamilyInner {
            continue;
        }
        let stored = store
            .get_memory_conflict_alerts_stored(&prof.memory_id)
            .unwrap_or_default();
        let alerts = if !stored.is_empty() {
            stored
        } else {
            detect_fact_conflicts(&prof.key_facts)
        };
        if let Some(first_alert) = alerts.first() {
            if fact_conflicts.len() < 5 {
                fact_conflicts.push(BriefActionItem {
                    id: format!("fc-{}", prof.memory_id),
                    title: format!("{} · 前后说法待核对", truncate_chars(&prof.title, 18)),
                    summary: redact_sensitive_for_llm(first_alert),
                    priority: "p1_important".to_string(),
                    kind: "fact_conflict".to_string(),
                    session_id: prof.linked_session_ids.first().cloned().unwrap_or_default(),
                    session_title: prof.title.clone(),
                    memory_id: Some(prof.memory_id.clone()),
                    due_at_ts: None,
                    waiting_on: "owner".to_string(),
                });
            }
        }
    }

    let agenda_slots = crate::ops_engine::query_agenda_availability(
        store.raw_conn(),
        &date_key,
        30,
        "09:00",
        "18:00",
        None,
    )
    .unwrap_or_default();
    let mut conflicts = Vec::new();
    let mut seen_conflict_ids: HashSet<String> = HashSet::new();
    for cmt in &active_cmts {
        if let Some(due_ts) = cmt.due_at_ts {
            if due_ts >= day_start_ts && due_ts < day_end_ts {
                if let Ok(hits) = crate::ops_engine::query_agenda_conflicts(store.raw_conn(), due_ts, 30) {
                    if hits.len() >= 2 {
                        for h in hits {
                            if seen_conflict_ids.insert(h.id.clone()) {
                                conflicts.push(h);
                            }
                        }
                    }
                }
            }
        }
    }

    let mode_label = if resolved_mode == "evening" {
        "晚间复盘简报"
    } else {
        "晨间聚焦简报"
    };
    let headline = if resolved_mode == "evening" {
        format!(
            "{}（{}）：今日办妥 {} 项 · 待收尾 {} 项 · 等对方回复 {} 项 · 说法待核对 {} 处",
            mode_label,
            date_key,
            closed_today.len(),
            slipped_today.len().max(must_decide.len()),
            waiting_nudges.len(),
            fact_conflicts.len()
        )
    } else {
        format!(
            "{}（{}）：今日最需拍板 {} 项 · 等对方回复 {} 项 · 可用专注空档 {} 段 · 说法待核对 {} 处",
            mode_label,
            date_key,
            must_decide.len(),
            waiting_nudges.len(),
            agenda_slots.len(),
            fact_conflicts.len()
        )
    };

    let brief = DailyRhythmBrief {
        brief_id: format!("brief-{resolved_mode}-{date_key}"),
        date_key: date_key.clone(),
        mode: resolved_mode.to_string(),
        generated_at_ts: now_ts,
        headline,
        must_decide,
        agenda_slots,
        conflicts,
        waiting_nudges,
        fact_conflicts,
        closed_today,
        slipped_today,
        family_care_local: if include_family_local {
            family_care_local
        } else {
            Vec::new()
        },
    };

    if include_family_local {
        if let Ok(raw_json) = serde_json::to_string(&brief) {
            let _ = store.save_daily_brief(
                &brief.brief_id,
                &date_key,
                resolved_mode,
                rev,
                &raw_json,
                now_ts,
            );
        }
    }

    Ok(brief)
}

trait AgentTaskTsExt {
    fn updated_at_or_created(&self) -> i64;
}

impl AgentTaskTsExt for crate::models::AgentTask {
    fn updated_at_or_created(&self) -> i64 {
        if self.updated_ts > 0 {
            self.updated_ts
        } else {
            self.created_ts
        }
    }
}

/// 一键生成「今日分身晨晚报」（外发 markdown_digest 强制过滤全部 FamilyInner 条目，并做本地脱敏）。
pub fn generate_personal_brief(store: &HybridStore) -> Result<PersonalBriefReport> {
    let now_str = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
    let tasks = store.list_agent_tasks(40)?;
    let sessions = store.list_sessions()?;
    let family_sessions: HashSet<String> = sessions
        .iter()
        .filter(|s| s.circle == CircleTier::FamilyInner)
        .map(|s| s.session_id.clone())
        .collect();

    let mut pending_confirmations = Vec::new();
    for t in &tasks {
        if family_sessions.contains(&t.source_session_id) {
            continue;
        }
        if t.status == "needs_confirmation" {
            let reply = crate::handoff::extract_suggested_reply(&t.result);
            let line = if reply.is_empty() {
                format!("【{}】{}（待你拍板）", t.source_session_title, t.title)
            } else {
                format!(
                    "【{}】{} — 建议回复：{}",
                    t.source_session_title,
                    t.title,
                    truncate_chars(&reply, 56)
                )
            };
            pending_confirmations.push(redact_sensitive_for_llm(&line));
        }
    }

    let proactive = store.list_proactive_items(None, false, 80)?;
    let mut urgent_commitments = Vec::new();
    let mut relationship_signals = Vec::new();
    for item in &proactive {
        if item.circle == CircleTier::FamilyInner || !item.status.is_open() {
            continue;
        }
        if matches!(item.priority, ProactivePriority::P0Urgent | ProactivePriority::P1Important)
            && urgent_commitments.len() < 8
        {
            urgent_commitments.push(redact_sensitive_for_llm(&format!(
                "[{}] {}：{}",
                item.session_title,
                item.title,
                truncate_chars(&item.summary, 64)
            )));
        } else if relationship_signals.len() < 6 {
            relationship_signals.push(redact_sensitive_for_llm(&format!(
                "[{}] {}",
                item.session_title, item.title
            )));
        }
    }

    // 补充非家人联系人近期朋友圈破冰动态
    if let Ok(moments) = store.list_contact_moments(None, 8) {
        for m in moments {
            if m.circle == CircleTier::FamilyInner {
                continue;
            }
            if relationship_signals.len() >= 8 {
                break;
            }
            relationship_signals.push(redact_sensitive_for_llm(&format!(
                "[朋友圈动态·{}] {}",
                m.contact_name,
                truncate_chars(&m.content, 64)
            )));
        }
    }

    // 汇总非家人长期记忆中的口径冲突预警
    let profiles = store.list_memory_profiles(None, "", false, 80)?;
    let mut conflict_warnings = Vec::new();
    for p in &profiles {
        if p.circle == CircleTier::FamilyInner {
            continue;
        }
        for alert in detect_fact_conflicts(&p.key_facts) {
            if conflict_warnings.len() < 6 {
                conflict_warnings.push(redact_sensitive_for_llm(&format!(
                    "【{}】{}",
                    p.title, alert
                )));
            }
        }
    }

    let headline = format!(
        "今日分身简报（{}）：{} 项待拍板成果 · {} 项高优承诺 · {} 条人脉动态 · {} 处口径预警",
        now_str,
        pending_confirmations.len(),
        urgent_commitments.len(),
        relationship_signals.len(),
        conflict_warnings.len()
    );

    let mut md = format!("### {}\n", headline);
    md.push_str("\n#### 1. 待你拍板的分身成果\n");
    if pending_confirmations.is_empty() {
        md.push_str("- 暂无待拍板任务\n");
    } else {
        for line in &pending_confirmations {
            md.push_str(&format!("- {}\n", line));
        }
    }
    md.push_str("\n#### 2. 高优承诺与未回客户\n");
    if urgent_commitments.is_empty() {
        md.push_str("- 暂无超期未回高优事项\n");
    } else {
        for line in &urgent_commitments {
            md.push_str(&format!("- {}\n", line));
        }
    }
    md.push_str("\n#### 3. 商机与人脉破冰信号\n");
    if relationship_signals.is_empty() {
        md.push_str("- 暂无新增人脉与朋友圈动态\n");
    } else {
        for line in &relationship_signals {
            md.push_str(&format!("- {}\n", line));
        }
    }
    if !conflict_warnings.is_empty() {
        md.push_str("\n#### 4. 多版本口径变动预警\n");
        for line in &conflict_warnings {
            md.push_str(&format!("- {}\n", line));
        }
    }

    Ok(PersonalBriefReport {
        generated_at: now_str,
        headline,
        pending_confirmations,
        urgent_commitments,
        relationship_signals,
        conflict_warnings,
        markdown_digest: md,
    })
}

/// 把一条粘贴深析台账沉淀为长期事项记忆档案。
pub fn promote_analysis_entry_to_memory(store: &HybridStore, entry_id: i64, now_ts: i64) -> Result<MemoryProfile> {
    let entries = store.list_analysis_entries("", 200)?;
    let entry = entries
        .into_iter()
        .find(|e| e.id == entry_id)
        .ok_or_else(|| crate::error::WeSlackError::InvalidInput(format!("未找到深析台账 #{}", entry_id)))?;

    let title = if entry.chat.trim().is_empty() {
        truncate_chars(&entry.summary, 28)
    } else {
        entry.chat.trim().to_string()
    };
    let mut facts = entry.deep.facts.clone();
    for d in &entry.deep.decisions {
        push_unique_bounded(&mut facts, &format!("拍板：{}（{}）", d.decision, d.reason), 10);
    }
    let commitments: Vec<String> = entry
        .todos
        .iter()
        .map(|t| format!("{}（{} · {}）", t.task, t.who, t.due))
        .collect();
    let sessions = store.list_sessions()?;
    let is_family = sessions.iter().any(|s| {
        s.circle == CircleTier::FamilyInner
            && !s.title.is_empty()
            && (entry.chat.contains(&s.title) || s.title.contains(&entry.chat))
    });

    let profile = MemoryProfile {
        memory_id: slug_hash("mem-matter-entry", &title),
        kind: MemoryEntityKind::Matter,
        title,
        subtitle: "深析沉淀事项".to_string(),
        circle: if is_family {
            CircleTier::FamilyInner
        } else {
            CircleTier::CustomerDelivery
        },
        summary: truncate_chars(&entry.summary, 160),
        key_facts: facts,
        commitments,
        preferences: entry.deep.risks,
        linked_session_ids: Vec::new(),
        linked_channel_id: None,
        workspace_path: None,
        recent_files: Vec::new(),
        pinned: true,
        manual_notes: String::new(),
        source_count: 1,
        updated_ts: now_ts,
    };
    store.upsert_memory_profile(&profile, true)
}

#[cfg(test)]
mod homonym_isolation_tests {
    use super::*;
    use crate::models::{ActionTodo, ContactEntry, RawChatMessage, TodoCategory};
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_db(tag: &str) -> std::path::PathBuf {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir()
            .join(format!("weslack-homonym-{tag}-{}-{n}", std::process::id()))
            .join("weslack.db")
    }

    #[test]
    fn two_distinct_wang_zong_stay_isolated_and_unique_bruno_links() {
        let db = temp_db("wang");
        let _ = std::fs::remove_file(&db);
        let mut store = HybridStore::open(&db).unwrap();
        let now = 1_800_500_000i64;

        store
            .upsert_contact(&ContactEntry {
                contact_id: "c-bruno".into(),
                display_name: "Bruno Único".into(),
                organization_hint: Some("ACME".into()),
                role_hint: Some("采购总监".into()),
            })
            .unwrap();
        store
            .upsert_session("dm-wang-secret", "王总", false, 2, true, false)
            .unwrap();
        store
            .upsert_session("grp-external", "外部客户交付群", true, 6, true, false)
            .unwrap();
        store
            .ingest_raw_message(
                &RawChatMessage {
                    message_id: "m-dm-1".into(),
                    session_id: "dm-wang-secret".into(),
                    session_title: "王总".into(),
                    sender_id: "u-wang-dm".into(),
                    sender_name: "王总".into(),
                    timestamp: now - 120,
                    msg_type: "text".into(),
                    content: "私聊底价确认 18万RMB，切勿外传".into(),
                    quoted_sender: None,
                    quoted_preview: None,
                    transcript: None,
                    source_channel: "wechat_vault".into(),
                },
                None,
            )
            .unwrap();
        store
            .ingest_raw_message(
                &RawChatMessage {
                    message_id: "m-grp-1".into(),
                    session_id: "grp-external".into(),
                    session_title: "外部客户交付群".into(),
                    sender_id: "u-wang-ext".into(),
                    sender_name: "王总".into(),
                    timestamp: now - 60,
                    msg_type: "text".into(),
                    content: "标准公开报价确认 26万RMB".into(),
                    quoted_sender: None,
                    quoted_preview: None,
                    transcript: None,
                    source_channel: "wechat_vault".into(),
                },
                None,
            )
            .unwrap();
        store
            .upsert_todo(&ActionTodo {
                todo_id: "t-bruno".into(),
                session_id: "grp-external".into(),
                session_title: "外部客户交付群".into(),
                title: "向 Bruno Único 寄送样板".into(),
                category: TodoCategory::Commitment,
                due_hint: Some("周五".into()),
                amount_hint: None,
                owner_name: "Bruno Único".into(),
                completed: false,
                source_message_id: "m-grp-1".into(),
                source_excerpt: "寄送样板".into(),
                pushed_targets: vec![],
                created_at: now - 30,
            })
            .unwrap();

        let _ = synthesize_memories(&store, now).unwrap();
        let all = store.list_memory_profiles(Some(MemoryEntityKind::Person), "", true, 50).unwrap();
        let wangs: Vec<&MemoryProfile> = all.iter().filter(|m| m.title == "王总").collect();
        assert_eq!(wangs.len(), 2, "two distinct 王总 must produce two distinct profiles");
        assert_ne!(wangs[0].memory_id, wangs[1].memory_id);

        // External group recall MUST NOT include 1:1 DM secret fact
        let recalled_grp = recall_memories_for_agent(&store, "grp-external", "", "王总 底价 报价", 8).unwrap();
        assert!(
            recalled_grp.iter().all(|m| !m.summary.contains("18万") && !m.key_facts.iter().any(|f| f.contains("18万"))),
            "1:1 DM secret leaked into external group recall: {recalled_grp:?}"
        );

        // Unique unlinked Bruno Único receives the todo commitment
        let bruno = all
            .iter()
            .find(|m| m.title == "Bruno Único")
            .expect("bruno profile");
        assert!(bruno.commitments.iter().any(|c| c.contains("寄送样板")));

        // Scope monotonicity guard blocks PersonalOneToOne absorbing ChannelOrGroup session
        let dm_prof = wangs
            .iter()
            .find(|m| m.linked_session_ids.iter().any(|s| s == "dm-wang-secret"))
            .expect("dm wang");
        let mut attempted = (*dm_prof).clone();
        attempted.linked_session_ids.push("grp-external".into());
        let saved = upsert_memory_profile_guarded(&store, &attempted, true).unwrap();
        assert!(
            !saved.linked_session_ids.iter().any(|s| s == "grp-external"),
            "PersonalOneToOne profile must not absorb ChannelOrGroup session"
        );

        let _ = std::fs::remove_file(&db);
    }
}
