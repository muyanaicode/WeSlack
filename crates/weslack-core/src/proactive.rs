//! 主动认知分诊、关注订阅机会雷达、随手资料秒找秒发与抗休眠反打扰调度引擎。
//! 严格遵守三条红线：零模拟写微信、零内存注入、零原始记录上云、严格白名单隔离、生产代码错误一律显式传播。

use crate::error::{Result, WeSlackError};
use crate::models::{
    ChatSession, CircleTier, DegradationKind, MaterialAsset, MaterialKind, NormalizedMessage,
    ProactiveItem, ProactiveKind, ProactivePriority, ProactiveStatus, WatchSubscription,
};
use crate::storage::{compute_local_embedding, segment_for_fts, HybridStore};
use crate::temporal::{
    is_in_daily_brief_window, is_within_quiet_hours, local_calendar_date,
    parse_temporal_expression,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NotificationPayload {
    pub title: String,
    pub subtitle: String,
    pub body: String,
    pub item_ids: Vec<String>,
    pub coalesced: bool,
    pub urgent: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MaterialStageResult {
    pub asset: MaterialAsset,
    pub mode: String,
    pub staged_text: String,
    pub native_applied: bool,
    pub hint: String,
}

fn sha256_short(input: &str) -> String {
    let digest = Sha256::digest(input.as_bytes());
    digest[..12].iter().map(|b| format!("{:02x}", b)).collect()
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        let prefix: String = text.chars().take(max_chars).collect();
        format!("{}…", prefix)
    }
}

fn cosine_sim(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    a.iter().zip(b.iter()).map(|(x, y)| x * y).sum()
}

fn is_self_message(
    msg: &NormalizedMessage,
    owner_identities: &std::collections::HashSet<String>,
) -> bool {
    crate::personal_brain::is_owner_speaker(&msg.sender_id, &msg.sender_name, owner_identities)
}

fn score_subscription_match(
    sub: &WatchSubscription,
    session_circle: CircleTier,
    text: &str,
    dim: usize,
) -> f32 {
    if !sub.enabled {
        return 0.0;
    }
    if !sub.scope_circles.is_empty() && !sub.scope_circles.contains(&session_circle) {
        return 0.0;
    }
    let lower = text.to_lowercase();
    for excl in sub
        .exclude_keywords
        .split(|c: char| c.is_whitespace() || c == ',' || c == '，' || c == ';' || c == '；')
    {
        let e = excl.trim().to_lowercase();
        if !e.is_empty() && lower.contains(&e) {
            return 0.0;
        }
    }

    let mut kw_hits = 0.0_f32;
    let query_tokens: Vec<String> = sub
        .intent_query
        .split(|c: char| c.is_whitespace() || c == ',' || c == '，' || c == ';' || c == '；' || c == '/')
        .map(|s| s.trim().to_lowercase())
        .filter(|s| s.chars().count() >= 2)
        .collect();
    for tok in &query_tokens {
        if lower.contains(tok.as_str()) {
            kw_hits += 0.36;
        }
    }

    // 补充 jieba 分词重合度，防止连续短语漏召回
    let seg_q = segment_for_fts(&sub.intent_query);
    let seg_m = segment_for_fts(text);
    for tok in seg_q.split_whitespace() {
        if tok.chars().count() >= 2 && seg_m.contains(tok) {
            kw_hits += 0.14;
        }
    }

    let opportunity_boost_terms = [
        "求推荐", "找团队", "谁家能做", "有没有做", "求对接", "寻源", "合作", "询价", "预算",
        "靠谱", "供应商", "渠道", "接单", "外包", "招代理", "需求",
    ];
    let intent_boost = if opportunity_boost_terms.iter().any(|k| lower.contains(k)) {
        0.22
    } else {
        0.0
    };

    let q_vec = compute_local_embedding(&sub.intent_query, dim);
    let m_vec = compute_local_embedding(text, dim);
    let sim = cosine_sim(&q_vec, &m_vec).max(0.0);

    // 至少要有一定关键词重合或极高语义匹配，避免社区群噪声误触发
    if kw_hits < 0.25 && sim < 0.62 {
        return 0.0;
    }
    (kw_hits.min(0.75) + sim * 0.35 + intent_boost).min(1.0)
}

fn has_non_negated_hint(text: &str, hints: &[&str]) -> bool {
    let lower = text.to_lowercase();
    for h in hints {
        let needle = h.to_lowercase();
        let mut search_from = 0usize;
        while let Some(rel) = lower.get(search_from..).and_then(|s| s.find(&needle)) {
            let abs = search_from + rel;
            if !crate::intel_reasoner::has_chinese_negation_before(&lower, abs) {
                return true;
            }
            search_from = abs + needle.len().max(1);
        }
    }
    false
}

fn needs_material_hint(text: &str) -> bool {
    let hints = [
        "发一下", "发份", "发个", "资料", "案例", "手册", "介绍", "报价单", "报价", "方案",
        "产品册", "规格", "参数", "证书", "合同", "pdf", "ppt", "简历", "清单",
    ];
    has_non_negated_hint(text, &hints)
}

fn is_quote_or_order_signal(text: &str) -> bool {
    let hints = [
        "报价", "单价", "多少钱", "预算", "下单", "接单", "合同", "尾款", "定金", "锁价",
        "fob", "cif", "usd", "rmb", "含税", "总包", "合作方案", "截关",
    ];
    if has_non_negated_hint(text, &hints) {
        return true;
    }
    crate::intel_reasoner::scan_negation_guarded_intents(text)
        .iter()
        .any(|(kind, _)| *kind == "quote_request")
}

fn is_family_urgent_signal(text: &str) -> bool {
    let hints = [
        "急", "医院", "生病", "发烧", "接孩子", "接我", "钥匙", "航班", "高铁", "买药",
        "回来吃饭", "几点回来", "帮我带", "纪念日", "生日", "体检", "?", "？",
    ];
    has_non_negated_hint(text, &hints)
}

fn is_question_or_request(text: &str) -> bool {
    // 若整句本质是否定结束语（如「不用报价了，谢谢」「先不用发了」「取消吧」），绝不触发未回 SLA
    if is_negated_closing(text) {
        return false;
    }
    let hints = [
        "?", "？", "请", "能否", "可以吗", "什么时候", "多久", "多少钱", "帮我", "麻烦",
        "确认", "怎么", "发一下", "发个", "@",
    ];
    has_non_negated_hint(text, &hints)
}

fn is_negated_closing(text: &str) -> bool {
    let trimmed = text.trim();
    const NEG_CLOSERS: &[&str] = &[
        "不用报价", "先不报价", "不用发", "先不用", "不用回", "不用了", "不需要了",
        "取消吧", "算了", "已搞定", "不用麻烦", "先不处理",
    ];
    NEG_CLOSERS.iter().any(|c| trimmed.contains(c))
        && crate::intel_reasoner::scan_negation_guarded_intents(trimmed).is_empty()
}

fn normalize_manual_reminder_key(title: &str) -> String {
    let cleaned: String = title
        .trim()
        .to_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '，' | '。' | '！' | '!' | '？' | '?' | ':' | '：' | ',' | '.'))
        .take(36)
        .collect();
    if cleaned.is_empty() {
        title.trim().to_lowercase()
    } else {
        cleaned
    }
}

fn demote_priority(prio: ProactivePriority) -> ProactivePriority {
    match prio {
        ProactivePriority::P0Urgent => ProactivePriority::P1Important,
        ProactivePriority::P1Important => ProactivePriority::P2Digest,
        ProactivePriority::P2Digest => ProactivePriority::P2Digest,
    }
}

fn build_circle_reply(
    store: &HybridStore,
    voice: &crate::models::OwnerVoiceProfile,
    session: Option<&ChatSession>,
    circle: CircleTier,
    kind: ProactiveKind,
    sender_name: Option<&str>,
    text_hint: &str,
    matched_title: Option<&str>,
) -> String {
    let sep = if voice.uses_space_clauses { " " } else { "，" };
    let clean_hint = truncate_chars(text_hint.trim(), 26);
    let is_group = session.map(|s| s.is_group).unwrap_or(false);
    let group_prefix = if is_group {
        sender_name
            .map(str::trim)
            .filter(|n| !n.is_empty() && *n != "群成员" && *n != "我")
            .map(|n| format!("@{n} "))
            .unwrap_or_default()
    } else {
        String::new()
    };

    let raw = if circle == CircleTier::FamilyInner {
        if clean_hint.chars().count() >= 4 {
            format!("收到啦{sep}「{clean_hint}」我记着呢 手头这点事收个尾马上回你")
        } else {
            voice.draft_natural_reply(circle, kind, text_hint, matched_title)
        }
    } else if clean_hint.chars().count() >= 5
        && !matches!(kind, ProactiveKind::FriendNurture | ProactiveKind::DailyBrief)
    {
        let lower = text_hint.to_lowercase();
        if let Some(mat) = matched_title {
            format!("{group_prefix}关于「{clean_hint}」{sep}我先把《{mat}》发你 看完有要调整的直接说")
        } else if lower.contains("报价") || lower.contains("单价") || lower.contains("预算") {
            format!("{group_prefix}「{clean_hint}」我核对下具体口径{sep}马上发你确认")
        } else if lower.contains("合同") || lower.contains("发票") || lower.contains("申报") || lower.contains("个税") {
            format!("{group_prefix}收到{sep}「{clean_hint}」我核完细节把确认点发你")
        } else if lower.contains("开会") || lower.contains("约") || lower.contains("几点") || lower.contains("时间") {
            format!("{group_prefix}「{clean_hint}」我看了下时间{sep}你把方便的时段发我")
        } else if lower.contains("看房") || lower.contains("楼层") || lower.contains("房子") {
            format!("{group_prefix}好{sep}「{clean_hint}」没问题 你把具体位置和楼层发我下")
        } else if kind == ProactiveKind::ScheduledReminder {
            format!("{group_prefix}跟进一下「{clean_hint}」{sep}我这边按进度确认好发你")
        } else if kind == ProactiveKind::FollowupNudge {
            format!("{group_prefix}上次提到的「{clean_hint}」进展怎么样了{sep}有需要我补充的随时说")
        } else {
            format!("{group_prefix}刚看到「{clean_hint}」{sep}我看下细节马上给你准信")
        }
    } else {
        voice.draft_natural_reply(circle, kind, text_hint, matched_title)
    };
    let bans = crate::ops_engine::list_learned_banned_phrases(store.raw_conn());
    crate::ops_engine::humanize_reply_draft_with_bans(&raw, voice.uses_space_clauses, &bans)
}

/// 对单个白名单会话执行增量主动事件扫描，严格只消费游标之后的新消息并推进水位线。
pub fn evaluate_session_proactive_events(
    store: &HybridStore,
    session: &ChatSession,
    now_ts: i64,
    rescan_all: bool,
) -> Result<usize> {
    if !session.whitelisted || session.blacklisted || session.session_id == "filehelper" {
        return Ok(0);
    }
    let cursor = store.get_ingestion_cursor(&session.session_id)?;
    let since_ts = if rescan_all {
        0
    } else {
        cursor.as_ref().map(|(ts, _)| *ts).unwrap_or(0)
    };
    let messages = store.get_session_messages_since(&session.session_id, since_ts, 200)?;
    if messages.is_empty() {
        return Ok(0);
    }

    let settings = store.load_settings()?;
    let owner_identities = crate::personal_brain::resolve_owner_identities(store);
    crate::ops_engine::cache_detected_owner_identities(store.raw_conn(), &owner_identities);
    let owner_voice = crate::personal_brain::learn_owner_voice_profile(store);
    // 顺手执行双向承诺自动抽取与履约对账（严格同会话增量窗口、零额外 DB 扫描）
    let _ = crate::ops_engine::extract_and_reconcile_commitments(
        store,
        session,
        &messages,
        &owner_identities,
        now_ts,
    );
    let latest_owner_ts = store
        .latest_owner_reply_ts(&session.session_id, &owner_identities)
        .ok()
        .flatten()
        .unwrap_or(0);
    if latest_owner_ts > 0 {
        let _ = store.auto_resolve_session_items_before(&session.session_id, latest_owner_ts);
    }
    let subscriptions = store.list_subscriptions()?;
    let dim = store.locked_embedding_dim().unwrap_or(64);
    let mut created = 0usize;
    let mut max_ts = since_ts;
    let mut max_id = cursor.map(|(_, id)| id).unwrap_or_default();

    for msg in &messages {
        if msg.timestamp > max_ts {
            max_ts = msg.timestamp;
            max_id = msg.message_id.clone();
        }
        if msg.degradation != DegradationKind::None {
            continue;
        }
        // 历史回填只入索引，不为旧消息生成主动提醒（实时分诊只看 24 小时内）。
        if !rescan_all && now_ts - msg.timestamp > 86400 {
            continue;
        }
        let text = msg.display_text.trim();
        if text.is_empty() {
            continue;
        }

        // 1. 若是我方发出的后续消息，自动将此前该会话未回复/待办项静默消警为 auto_resolved
        let is_self = is_self_message(msg, &owner_identities);
        if is_self {
            let _ = store.auto_resolve_session_items_before(&session.session_id, msg.timestamp)?;
            // 仍检查我方是否发出了新的明确时间承诺（经中文否定词守卫，如「我下午3点发你方案」）
            if let Some(span) = parse_temporal_expression(text, msg.timestamp) {
                let promise_cues = ["发你", "发群里", "给你", "我来", "安排", "看房", "确认"];
                let has_promise = has_non_negated_hint(text, &promise_cues);
                if has_promise {
                    let dedup_key = sha256_short(&format!(
                        "self_commit|{}|{}",
                        session.session_id, msg.message_id
                    ));
                    let item = ProactiveItem {
                        item_id: format!("pi-{}", &dedup_key[..12]),
                        dedup_key,
                        kind: ProactiveKind::ScheduledReminder,
                        circle: session.circle,
                        priority: ProactivePriority::P0Urgent,
                        status: ProactiveStatus::Pending,
                        session_id: session.session_id.clone(),
                        session_title: session.title.clone(),
                        title: format!("待履约承诺（{}）", span.label),
                        summary: format!("你在「{}」中约定：{}", session.title, truncate_chars(text, 72)),
                        evidence_excerpt: truncate_chars(text, 140),
                        suggested_reply: build_circle_reply(
                            store,
                            &owner_voice,
                            Some(session),
                            session.circle,
                            ProactiveKind::ScheduledReminder,
                            None,
                            text,
                            None,
                        ),
                        matched_materials: Vec::new(),
                        subscription_id: None,
                        due_at_ts: Some(span.due_at_ts),
                        remind_at_ts: Some(span.remind_at_ts),
                        notified_at_ts: None,
                        created_at_ts: msg.timestamp,
                        updated_at_ts: now_ts,
                        waiting_on: "owner".to_string(),
                    };
                    if store.upsert_proactive_item(&item, &[])? {
                        let _ = crate::ops_engine::record_entity_link(
                            store.raw_conn(),
                            "wechat_msg",
                            &msg.message_id,
                            "proactive_item",
                            &item.item_id,
                            "triggered",
                            now_ts,
                        );
                        created += 1;
                    }
                }
            }
            continue;
        }

        // 若主理人在此消息之后已经回复过该会话，则跳过为旧来信重复建待回复卡
        if latest_owner_ts > msg.timestamp {
            continue;
        }

        // 2. 关注订阅与合作机会雷达（覆盖社群大群与所有订阅圈层）
        let mut best_sub: Option<(&WatchSubscription, f32)> = None;
        for sub in &subscriptions {
            let score = score_subscription_match(sub, session.circle, text, dim);
            if score >= 0.56 {
                if best_sub.map(|(_, s)| score > s).unwrap_or(true) {
                    best_sub = Some((sub, score));
                }
            }
        }
        if let Some((sub, score)) = best_sub {
            let matched = store.match_materials_for_context(text, 2)?;
            let mat_ids: Vec<String> = matched.iter().map(|m| m.asset_id.clone()).collect();
            let first_mat_title = matched.first().map(|m| m.title.as_str());
            let dedup_key = sha256_short(&format!(
                "sub|{}|{}|{}",
                sub.sub_id, session.session_id, msg.message_id
            ));
            let prio = ProactivePriority::from_str_lossy(&sub.notify_level);
            let item = ProactiveItem {
                item_id: format!("pi-{}", &dedup_key[..12]),
                dedup_key,
                kind: ProactiveKind::OpportunityRadar,
                circle: session.circle,
                priority: prio,
                status: ProactiveStatus::Pending,
                session_id: session.session_id.clone(),
                session_title: session.title.clone(),
                title: format!("命中订阅「{}」（相关度 {}%）", sub.name, (score * 100.0).round() as i32),
                summary: format!(
                    "{} 在「{}」提到高相关机会或诉求，已为您备好关联资料与破冰话术。",
                    msg.sender_name, session.title
                ),
                evidence_excerpt: format!("{}：{}", msg.sender_name, truncate_chars(text, 140)),
                suggested_reply: build_circle_reply(
                    store,
                    &owner_voice,
                    Some(session),
                    session.circle,
                    ProactiveKind::OpportunityRadar,
                    Some(&msg.sender_name),
                    text,
                    first_mat_title,
                ),
                matched_materials: Vec::new(),
                subscription_id: Some(sub.sub_id.clone()),
                due_at_ts: None,
                remind_at_ts: if prio == ProactivePriority::P0Urgent {
                    Some(now_ts)
                } else {
                    None
                },
                notified_at_ts: None,
                created_at_ts: msg.timestamp,
                updated_at_ts: now_ts,
                waiting_on: "owner".to_string(),
            };
            if store.upsert_proactive_item(&item, &mat_ids)? {
                let _ = store.increment_subscription_hit(&sub.sub_id);
                created += 1;
            }
            if session.circle == CircleTier::CommunityRadar {
                // 社群机会雷达圈层只按订阅发声，不叠加工单/SLA 提醒
                continue;
            }
        }

        // 社群雷达若未命中订阅，直接静默，零打扰
        if session.circle == CircleTier::CommunityRadar {
            continue;
        }

        // 3. 家人与至亲圈层：高优温情关怀（严禁商业味，严禁外发）
        if session.circle == CircleTier::FamilyInner {
            let temporal = parse_temporal_expression(text, msg.timestamp);
            if is_family_urgent_signal(text) || temporal.is_some() {
                let dedup_key = sha256_short(&format!(
                    "family|{}|{}",
                    session.session_id, msg.message_id
                ));
                let item = ProactiveItem {
                    item_id: format!("pi-{}", &dedup_key[..12]),
                    dedup_key,
                    kind: ProactiveKind::FamilyCare,
                    circle: CircleTier::FamilyInner,
                    priority: ProactivePriority::P0Urgent,
                    status: ProactiveStatus::Pending,
                    session_id: session.session_id.clone(),
                    session_title: session.title.clone(),
                    title: match &temporal {
                        Some(t) => format!("家人消息待关注（{}）", t.label),
                        None => format!("{} 发来待回复消息", msg.sender_name),
                    },
                    summary: format!(
                        "来自「{}」的家庭沟通，仅本机私密提醒，不进入任何外部业务系统。",
                        session.title
                    ),
                    evidence_excerpt: format!("{}：{}", msg.sender_name, truncate_chars(text, 140)),
                    suggested_reply: build_circle_reply(
                        store,
                        &owner_voice,
                        Some(session),
                        CircleTier::FamilyInner,
                        ProactiveKind::FamilyCare,
                        Some(&msg.sender_name),
                        text,
                        None,
                    ),
                    matched_materials: Vec::new(),
                    subscription_id: None,
                    due_at_ts: temporal.as_ref().map(|t| t.due_at_ts),
                    remind_at_ts: temporal.as_ref().map(|t| t.remind_at_ts).or(Some(now_ts)),
                    notified_at_ts: None,
                    created_at_ts: msg.timestamp,
                    updated_at_ts: now_ts,
                    waiting_on: "owner".to_string(),
                };
                if store.upsert_proactive_item(&item, &[])? {
                    created += 1;
                }
            }
            continue;
        }

        // 4. 接单交付 / 商机跟进 / 好友维护：过滤单向广告、结束客套与明确否定语句后再识别真实诉求
        if crate::personal_brain::is_noise_or_closing_text(text) || is_negated_closing(text) {
            continue;
        }
        let mentioned_me = settings
            .current_user_aliases
            .iter()
            .any(|a| !a.is_empty() && text.contains(a))
            || (!owner_voice.detected_owner_name.is_empty()
                && owner_voice.detected_owner_name != "我"
                && text.contains(&format!("@{}", owner_voice.detected_owner_name)));
        let temporal = parse_temporal_expression(text, msg.timestamp);
        let wants_material = needs_material_hint(text);
        let quote_order = is_quote_or_order_signal(text);

        if mentioned_me || quote_order || wants_material || temporal.is_some() {
            let matched = if wants_material || quote_order {
                store.match_materials_for_context(text, 2)?
            } else {
                Vec::new()
            };
            let mat_ids: Vec<String> = matched.iter().map(|m| m.asset_id.clone()).collect();
            let first_mat = matched.first().map(|m| m.title.as_str());

            let (kind, mut priority, title) = if mentioned_me {
                (
                    ProactiveKind::OrderOrService,
                    ProactivePriority::P0Urgent,
                    match &temporal {
                        Some(t) => format!("点名需处理（{}）", t.label),
                        None => format!("{} 在群里点名需要你确认", msg.sender_name),
                    },
                )
            } else if quote_order {
                (
                    ProactiveKind::OrderOrService,
                    ProactivePriority::P0Urgent,
                    match &temporal {
                        Some(t) => format!("报价/接单关键节点（{}）", t.label),
                        None => format!("检测到报价或接单诉求 · {}", session.title),
                    },
                )
            } else if wants_material {
                (
                    ProactiveKind::OrderOrService,
                    ProactivePriority::P1Important,
                    format!("{} 需要发送资料或说明", msg.sender_name),
                )
            } else {
                let label = temporal
                    .as_ref()
                    .map(|t| t.label.as_str())
                    .unwrap_or("待定时间");
                (
                    ProactiveKind::ScheduledReminder,
                    ProactivePriority::P1Important,
                    format!("约定时间节点提醒（{}）", label),
                )
            };

            // 闭环反馈学习守卫：若用户连续忽略同类提醒已形成自动静默/降权规则，严格遵从
            if crate::ops_engine::is_suppressed_by_feedback(
                store.raw_conn(),
                &session.session_id,
                kind.as_str(),
                &msg.sender_id,
            )
            .unwrap_or(false)
            {
                continue;
            }
            if crate::ops_engine::is_demoted_by_feedback(
                store.raw_conn(),
                &session.session_id,
                kind.as_str(),
            )
            .unwrap_or(false)
            {
                priority = demote_priority(priority);
            }

            let summary = if let Some(mat) = first_mat {
                format!(
                    "已从随手资料库自动匹配《{}》，支持一键装填粘贴发送并附建议回复。",
                    mat
                )
            } else if quote_order {
                format!("「{}」出现明确商务价格或交付节点，建议尽快核对确认。", session.title)
            } else {
                format!("{} 在「{}」提出明确时间或行动诉求。", msg.sender_name, session.title)
            };

            let dedup_key = sha256_short(&format!(
                "signal|{}|{}|{}",
                session.session_id,
                kind.as_str(),
                msg.message_id
            ));
            let item = ProactiveItem {
                item_id: format!("pi-{}", &dedup_key[..12]),
                dedup_key,
                kind,
                circle: session.circle,
                priority,
                status: ProactiveStatus::Pending,
                session_id: session.session_id.clone(),
                session_title: session.title.clone(),
                title,
                summary,
                evidence_excerpt: format!("{}：{}", msg.sender_name, truncate_chars(text, 140)),
                suggested_reply: build_circle_reply(
                    store,
                    &owner_voice,
                    Some(session),
                    session.circle,
                    kind,
                    Some(&msg.sender_name),
                    text,
                    first_mat,
                ),
                matched_materials: Vec::new(),
                subscription_id: None,
                due_at_ts: temporal.as_ref().map(|t| t.due_at_ts),
                remind_at_ts: temporal
                    .as_ref()
                    .map(|t| t.remind_at_ts)
                    .or(if priority == ProactivePriority::P0Urgent {
                        Some(now_ts)
                    } else {
                        None
                    }),
                notified_at_ts: None,
                created_at_ts: msg.timestamp,
                updated_at_ts: now_ts,
                waiting_on: "owner".to_string(),
            };
            if store.upsert_proactive_item(&item, &mat_ids)? {
                let _ = crate::ops_engine::record_entity_link(
                    store.raw_conn(),
                    "wechat_msg",
                    &msg.message_id,
                    "proactive_item",
                    &item.item_id,
                    "triggered",
                    now_ts,
                );
                created += 1;
            }
        }
    }

    if max_ts > since_ts {
        store.set_ingestion_cursor(&session.session_id, "local_store", max_ts, &max_id)?;
    }
    Ok(created)
}

/// 巡检所有白名单会话的双向 SLA（未回复提问、商机 48h 跟进、好友 30 天保温维护）。
pub fn evaluate_ambient_watchdogs(store: &HybridStore, now_ts: i64) -> Result<usize> {
    let p_cfg = store.load_proactive_settings()?;
    let owner_identities = crate::personal_brain::resolve_owner_identities(store);
    crate::ops_engine::cache_detected_owner_identities(store.raw_conn(), &owner_identities);
    let owner_voice = crate::personal_brain::learn_owner_voice_profile(store);
    let sessions = store.list_sessions()?;
    let mut created = 0usize;
    let mut friend_nurture_created = 0usize;
    let session_map: std::collections::HashMap<String, ChatSession> = sessions
        .iter()
        .map(|s| (s.session_id.clone(), s.clone()))
        .collect();

    for session in &sessions {
        if !session.whitelisted
            || session.blacklisted
            || session.session_id == "filehelper"
            || session.circle == CircleTier::CommunityRadar
            || session.agent_paused_until > now_ts
        {
            continue;
        }
        // 若该会话当前有等待对方/外部的生效约定或开放事项，跳过 SLA 催办
        let waiting_external = crate::ops_engine::list_commitments(
            store.raw_conn(),
            None,
            Some(&session.session_id),
            Some("active"),
            true,
        )
        .map(|list| {
            list.iter()
                .any(|c| matches!(c.waiting_on.as_str(), "counterparty" | "external"))
        })
        .unwrap_or(false)
            || store
                .list_proactive_items(None, false, 200)
                .map(|items| {
                    items.iter().any(|i| {
                        i.session_id == session.session_id
                            && matches!(i.waiting_on.as_str(), "counterparty" | "external")
                    })
                })
                .unwrap_or(false);
        if waiting_external {
            continue;
        }
        let msgs = store.get_session_messages(&session.session_id, 50)?;
        let Some(last_msg) = msgs.last() else {
            continue;
        };
        let elapsed_secs = now_ts.saturating_sub(last_msg.timestamp);
        let last_is_self = is_self_message(last_msg, &owner_identities);
        if last_is_self {
            // 若主理人已在微信发出了最新回复，自动消警该会话早于该回复的未回卡片
            let _ = store.auto_resolve_session_items_before(&session.session_id, last_msg.timestamp);
        }
        if crate::personal_brain::is_noise_or_closing_text(&last_msg.display_text) {
            continue;
        }

        // A. 家人与至亲 / 接单客户服务 / 一对一私聊：对方提问或明确求助超时未回防漏单
        let direct_personal_chat = !session.is_group && session.circle == CircleTier::NetworkNurture;
        if !last_is_self
            && (matches!(
                session.circle,
                CircleTier::FamilyInner | CircleTier::CustomerDelivery
            ) || direct_personal_chat)
            && is_question_or_request(&last_msg.display_text)
        {
            let sla_secs = if session.circle == CircleTier::FamilyInner {
                20 * 60
            } else {
                (p_cfg.customer_sla_minutes.max(5) as i64) * 60
            };
            // 只在合理活跃窗口内（超过 SLA 且小于 3 天）触发未回提醒
            if elapsed_secs >= sla_secs && elapsed_secs <= 3 * 86400 {
                let dedup_key = sha256_short(&format!(
                    "sla_unanswered|{}|{}",
                    session.session_id, last_msg.message_id
                ));
                let matched = if session.circle == CircleTier::FamilyInner {
                    Vec::new()
                } else {
                    store.match_materials_for_context(&last_msg.display_text, 1)?
                };
                let mat_ids: Vec<String> = matched.iter().map(|m| m.asset_id.clone()).collect();
                let mins = (elapsed_secs / 60).max(1);
                let kind = if session.circle == CircleTier::FamilyInner {
                    ProactiveKind::FamilyCare
                } else {
                    ProactiveKind::OrderOrService
                };
                if crate::ops_engine::is_suppressed_by_feedback(
                    store.raw_conn(),
                    &session.session_id,
                    kind.as_str(),
                    &last_msg.sender_id,
                )
                .unwrap_or(false)
                {
                    continue;
                }
                let mut priority = ProactivePriority::P0Urgent;
                if crate::ops_engine::is_demoted_by_feedback(
                    store.raw_conn(),
                    &session.session_id,
                    kind.as_str(),
                )
                .unwrap_or(false)
                {
                    priority = demote_priority(priority);
                }
                let item = ProactiveItem {
                    item_id: format!("pi-{}", &dedup_key[..12]),
                    dedup_key,
                    kind,
                    circle: session.circle,
                    priority,
                    status: ProactiveStatus::Pending,
                    session_id: session.session_id.clone(),
                    session_title: session.title.clone(),
                    title: format!("超 {} 分钟未回复 · {}", mins, session.title),
                    summary: format!(
                        "{} 发出明确提问尚未收到回复，分身已按你的日常微信口吻备好拟复。",
                        last_msg.sender_name
                    ),
                    evidence_excerpt: format!(
                        "{}：{}",
                        last_msg.sender_name,
                        truncate_chars(&last_msg.display_text, 140)
                    ),
                    suggested_reply: build_circle_reply(
                        store,
                        &owner_voice,
                        Some(session),
                        session.circle,
                        kind,
                        Some(&last_msg.sender_name),
                        &last_msg.display_text,
                        matched.first().map(|m| m.title.as_str()),
                    ),
                    matched_materials: Vec::new(),
                    subscription_id: None,
                    due_at_ts: None,
                    remind_at_ts: Some(now_ts),
                    notified_at_ts: None,
                    created_at_ts: last_msg.timestamp,
                    updated_at_ts: now_ts,
                    waiting_on: "owner".to_string(),
                };
                if store.upsert_proactive_item(&item, &mat_ids)? {
                    created += 1;
                }
            }
        }

        // B. 商机推进与潜客跟进：沉默超 48 小时温和推进
        if session.circle == CircleTier::ProspectFollowup {
            let followup_secs = (p_cfg.prospect_followup_hours.max(12) as i64) * 3600;
            if elapsed_secs >= followup_secs && elapsed_secs <= 30 * 86400 {
                let cycle_bucket = elapsed_secs / followup_secs;
                let dedup_key = sha256_short(&format!(
                    "prospect_followup|{}|{}|{}",
                    session.session_id, last_msg.message_id, cycle_bucket
                ));
                let matched = store.match_materials_for_context(&last_msg.display_text, 1)?;
                let mat_ids: Vec<String> = matched.iter().map(|m| m.asset_id.clone()).collect();
                let hours = elapsed_secs / 3600;
                let item = ProactiveItem {
                    item_id: format!("pi-{}", &dedup_key[..12]),
                    dedup_key,
                    kind: ProactiveKind::FollowupNudge,
                    circle: CircleTier::ProspectFollowup,
                    priority: ProactivePriority::P1Important,
                    status: ProactiveStatus::Pending,
                    session_id: session.session_id.clone(),
                    session_title: session.title.clone(),
                    title: format!("商机跟进窗（已静默 {} 小时）· {}", hours, session.title),
                    summary: "上次推进后尚未收到进一步反馈，建议附带价值资料做一次温和回访。".to_string(),
                    evidence_excerpt: format!(
                        "{}：{}",
                        last_msg.sender_name,
                        truncate_chars(&last_msg.display_text, 120)
                    ),
                    suggested_reply: build_circle_reply(
                        store,
                        &owner_voice,
                        Some(session),
                        CircleTier::ProspectFollowup,
                        ProactiveKind::FollowupNudge,
                        Some(&last_msg.sender_name),
                        &last_msg.display_text,
                        matched.first().map(|m| m.title.as_str()),
                    ),
                    matched_materials: Vec::new(),
                    subscription_id: None,
                    due_at_ts: None,
                    remind_at_ts: Some(now_ts),
                    notified_at_ts: None,
                    created_at_ts: now_ts,
                    updated_at_ts: now_ts,
                    waiting_on: "owner".to_string(),
                };
                if store.upsert_proactive_item(&item, &mat_ids)? {
                    created += 1;
                }
            }
        }

        // C. 好友与人脉维护：超 30 天未互动生成低打扰保温建议（单轮封顶 2 条且要求有真实深聊历史）
        if session.circle == CircleTier::NetworkNurture
            && !session.is_group
            && msgs.len() >= 6
            && friend_nurture_created < 2
        {
            let nurture_secs = (p_cfg.friend_nurture_days.max(7) as i64) * 86400;
            if elapsed_secs >= nurture_secs && elapsed_secs <= 90 * 86400 {
                let month_bucket = local_calendar_date(now_ts).chars().take(7).collect::<String>();
                let dedup_key = sha256_short(&format!(
                    "friend_nurture|{}|{}",
                    session.session_id, month_bucket
                ));
                let days = elapsed_secs / 86400;
                let matched = store.match_materials_for_context(&last_msg.display_text, 1)?;
                let mat_ids: Vec<String> = matched.iter().map(|m| m.asset_id.clone()).collect();
                let item = ProactiveItem {
                    item_id: format!("pi-{}", &dedup_key[..12]),
                    dedup_key,
                    kind: ProactiveKind::FriendNurture,
                    circle: CircleTier::NetworkNurture,
                    priority: ProactivePriority::P2Digest,
                    status: ProactiveStatus::Pending,
                    session_id: session.session_id.clone(),
                    session_title: session.title.clone(),
                    title: format!("好友关系保温 · 已 {} 天未互动", days),
                    summary: format!(
                        "上次与「{}」聊到：{}，适合借分享新资料顺手问候近况。",
                        session.title,
                        truncate_chars(&last_msg.display_text, 60)
                    ),
                    evidence_excerpt: format!(
                        "{}：{}",
                        last_msg.sender_name,
                        truncate_chars(&last_msg.display_text, 120)
                    ),
                    suggested_reply: build_circle_reply(
                        store,
                        &owner_voice,
                        Some(session),
                        CircleTier::NetworkNurture,
                        ProactiveKind::FriendNurture,
                        Some(&last_msg.sender_name),
                        &last_msg.display_text,
                        matched.first().map(|m| m.title.as_str()),
                    ),
                    matched_materials: Vec::new(),
                    subscription_id: None,
                    due_at_ts: None,
                    remind_at_ts: None,
                    notified_at_ts: None,
                    created_at_ts: now_ts,
                    updated_at_ts: now_ts,
                    waiting_on: "owner".to_string(),
                };
                if store.upsert_proactive_item(&item, &mat_ids)? {
                    created += 1;
                    friend_nurture_created += 1;
                }
            }
        }
    }

    // D. 双向承诺临期/超期雷达：我方临期 2h 内升 P0 提醒，对方超期 >24h 温和催办
    let today = local_calendar_date(now_ts);
    if let Ok(active_cmts) =
        crate::ops_engine::list_commitments(store.raw_conn(), None, None, Some("active"), true)
    {
        for cmt in active_cmts {
            let Some(due_ts) = cmt.due_at_ts else {
                continue;
            };
            let sess_opt = session_map.get(&cmt.scope_id);
            if let Some(s) = sess_opt {
                if !s.whitelisted || s.blacklisted || s.agent_paused_until > now_ts {
                    continue;
                }
            }
            let stitle = sess_opt
                .map(|s| s.title.clone())
                .unwrap_or_else(|| cmt.scope_id.clone());
            let circle = CircleTier::from_str_lossy(&cmt.circle);

            if cmt.waiting_on == "owner" && due_ts <= now_ts + 2 * 3600 {
                let dedup_key = format!("cmt-due:{}:{}", cmt.commitment_id, today);
                let overdue = due_ts < now_ts;
                let item = ProactiveItem {
                    item_id: format!("pi-{}", &sha256_short(&dedup_key)[..12]),
                    dedup_key,
                    kind: ProactiveKind::ScheduledReminder,
                    circle,
                    priority: ProactivePriority::P0Urgent,
                    status: ProactiveStatus::Pending,
                    session_id: cmt.scope_id.clone(),
                    session_title: stitle,
                    title: if overdue {
                        format!("我答应的事项已超期：{}", truncate_chars(&cmt.text, 26))
                    } else {
                        format!("我答应的事项即将到期：{}", truncate_chars(&cmt.text, 24))
                    },
                    summary: format!("承诺内容：{}", truncate_chars(&cmt.text, 100)),
                    evidence_excerpt: truncate_chars(&cmt.evidence_excerpt, 140),
                    suggested_reply: build_circle_reply(
                        store,
                        &owner_voice,
                        sess_opt,
                        circle,
                        ProactiveKind::ScheduledReminder,
                        None,
                        &cmt.text,
                        None,
                    ),
                    matched_materials: Vec::new(),
                    subscription_id: None,
                    due_at_ts: Some(due_ts),
                    remind_at_ts: Some(now_ts),
                    notified_at_ts: None,
                    created_at_ts: now_ts,
                    updated_at_ts: now_ts,
                    waiting_on: "owner".to_string(),
                };
                if store.upsert_proactive_item(&item, &[])? {
                    let _ = crate::ops_engine::record_entity_link(
                        store.raw_conn(),
                        "commitment",
                        &cmt.commitment_id,
                        "proactive_item",
                        &item.item_id,
                        "reminded_by",
                        now_ts,
                    );
                    created += 1;
                }
            } else if matches!(cmt.waiting_on.as_str(), "counterparty" | "external")
                && due_ts <= now_ts - 86_400
            {
                let dedup_key = format!("cmt-wait:{}:{}", cmt.commitment_id, today);
                let item = ProactiveItem {
                    item_id: format!("pi-{}", &sha256_short(&dedup_key)[..12]),
                    dedup_key,
                    kind: ProactiveKind::FollowupNudge,
                    circle,
                    priority: ProactivePriority::P1Important,
                    status: ProactiveStatus::Pending,
                    session_id: cmt.scope_id.clone(),
                    session_title: stitle,
                    title: format!("对方承诺已超 24 小时未交付：{}", truncate_chars(&cmt.text, 22)),
                    summary: format!("建议温和跟进一次：{}", truncate_chars(&cmt.text, 96)),
                    evidence_excerpt: truncate_chars(&cmt.evidence_excerpt, 140),
                    suggested_reply: build_circle_reply(
                        store,
                        &owner_voice,
                        sess_opt,
                        circle,
                        ProactiveKind::FollowupNudge,
                        None,
                        &cmt.text,
                        None,
                    ),
                    matched_materials: Vec::new(),
                    subscription_id: None,
                    due_at_ts: Some(due_ts),
                    remind_at_ts: Some(now_ts),
                    notified_at_ts: None,
                    created_at_ts: now_ts,
                    updated_at_ts: now_ts,
                    waiting_on: "owner".to_string(),
                };
                if store.upsert_proactive_item(&item, &[])? {
                    let _ = crate::ops_engine::record_entity_link(
                        store.raw_conn(),
                        "commitment",
                        &cmt.commitment_id,
                        "proactive_item",
                        &item.item_id,
                        "nudged_by",
                        now_ts,
                    );
                    created += 1;
                }
            }
        }
    }

    Ok(created)
}

/// 创建用户自然语言定时提醒（例如「明天下午3点跟进优炜芯报价确认」）。
pub fn create_manual_reminder(
    store: &HybridStore,
    title: &str,
    session_id: Option<&str>,
    when_text: Option<&str>,
    explicit_remind_ts: Option<i64>,
    now_ts: i64,
) -> Result<ProactiveItem> {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return Err(WeSlackError::InvalidInput("提醒内容不能为空".to_string()));
    }
    let parse_src = when_text
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(trimmed);
    let parsed = parse_temporal_expression(parse_src, now_ts);
    let remind_ts = explicit_remind_ts
        .or_else(|| parsed.as_ref().map(|p| p.remind_at_ts))
        .unwrap_or(now_ts + 3600);
    let due_ts = explicit_remind_ts
        .or_else(|| parsed.as_ref().map(|p| p.due_at_ts))
        .unwrap_or(remind_ts);

    let (sid, stitle, circle) = match session_id.filter(|s| !s.trim().is_empty()) {
        Some(id) => match store.get_session(id)? {
            Some(s) => (s.session_id, s.title, s.circle),
            None => ("manual-reminders".to_string(), "个人定时提醒".to_string(), CircleTier::CustomerDelivery),
        },
        None => ("manual-reminders".to_string(), "个人定时提醒".to_string(), CircleTier::CustomerDelivery),
    };

    let matched = if circle == CircleTier::FamilyInner {
        Vec::new()
    } else {
        store.match_materials_for_context(trimmed, 1)?
    };
    let mat_ids: Vec<String> = matched.iter().map(|m| m.asset_id.clone()).collect();
    // 按 (session_id, 规范化提醒主题, 本地日期) 去重合并，根治同主题按秒重复触发导致的 manual-reminders P0 洪泛
    let day_bucket = local_calendar_date(remind_ts);
    let norm_key = normalize_manual_reminder_key(trimmed);
    let dedup_key = sha256_short(&format!("manual|{}|{}|{}", sid, norm_key, day_bucket));
    let label = parsed
        .map(|p| p.label)
        .unwrap_or_else(|| "定时提醒".to_string());

    let owner_voice = crate::personal_brain::learn_owner_voice_profile(store);
    let item = ProactiveItem {
        item_id: format!("pi-{}", &dedup_key[..12]),
        dedup_key: dedup_key.clone(),
        kind: ProactiveKind::ScheduledReminder,
        circle,
        priority: ProactivePriority::P0Urgent,
        status: ProactiveStatus::Pending,
        session_id: sid,
        session_title: stitle,
        title: format!("定时提醒（{}）", label),
        summary: trimmed.to_string(),
        evidence_excerpt: format!("手动设定：{}", trimmed),
        suggested_reply: build_circle_reply(
            store,
            &owner_voice,
            None,
            circle,
            ProactiveKind::ScheduledReminder,
            None,
            trimmed,
            matched.first().map(|m| m.title.as_str()),
        ),
        matched_materials: Vec::new(),
        subscription_id: None,
        due_at_ts: Some(due_ts),
        remind_at_ts: Some(remind_ts),
        notified_at_ts: None,
        created_at_ts: now_ts,
        updated_at_ts: now_ts,
        waiting_on: "owner".to_string(),
    };
    let _ = store.upsert_proactive_item(&item, &mat_ids)?;
    store
        .list_proactive_items(None, true, 200)?
        .into_iter()
        .find(|i| i.dedup_key == dedup_key)
        .ok_or_else(|| WeSlackError::StorageIo("创建定时提醒失败".into()))
}

/// 校验过去 1 小时内离席手机 Webhook 推送是否未达全局上限（仅限制外发推送，绝不影响应用内本地提醒卡片）。
pub fn can_send_mobile_alert(store: &HybridStore, now_ts: i64) -> Result<bool> {
    let cfg = store.load_proactive_settings()?;
    if cfg.max_mobile_alerts_per_hour == 0 {
        return Ok(false);
    }
    let recent = crate::ops_engine::count_recent_mobile_alerts(
        store.raw_conn(),
        now_ts.saturating_sub(3600),
    )?;
    Ok(recent < cfg.max_mobile_alerts_per_hour as usize)
}

/// 评估晨报/晚报（含休眠补发窗口）、反打扰免打扰时段、单会话冷却与合盖唤醒风暴折叠。
pub fn dispatch_due_notifications(
    store: &HybridStore,
    now_ts: i64,
) -> Result<Vec<NotificationPayload>> {
    let cfg = store.load_proactive_settings()?;
    let today = local_calendar_date(now_ts);

    // 1. 晨报（支持休眠唤醒后 225 分钟内补发）与晚间清账简报
    maybe_generate_daily_brief(
        store,
        now_ts,
        &today,
        "last_morning_brief_date",
        &cfg.morning_brief_time,
        225,
        "晨间作战简报",
    )?;
    maybe_generate_daily_brief(
        store,
        now_ts,
        &today,
        "last_evening_brief_date",
        &cfg.evening_brief_time,
        180,
        "晚间承诺清账",
    )?;

    let due = store.due_proactive_items(now_ts)?;
    if due.is_empty() {
        return Ok(Vec::new());
    }

    let in_quiet = is_within_quiet_hours(now_ts, &cfg.quiet_hours_start, &cfg.quiet_hours_end);
    let cooldown_secs = (cfg.session_cooldown_minutes as i64) * 60;

    let mut banner_ready: Vec<ProactiveItem> = Vec::new();
    let mut silent_mark_ids: Vec<String> = Vec::new();

    for item in due {
        let sess_opt = store.get_session(&item.session_id)?;
        let session_muted = sess_opt.as_ref().map(|s| s.proactive_muted).unwrap_or(false);
        if session_muted {
            silent_mark_ids.push(item.item_id.clone());
            continue;
        }
        let is_sla_item = matches!(
            item.kind,
            ProactiveKind::OrderOrService | ProactiveKind::FollowupNudge
        ) && item.session_id != "filehelper";
        let session_paused = sess_opt
            .as_ref()
            .map(|s| s.agent_paused_until > now_ts)
            .unwrap_or(false);
        let waiting_external = matches!(item.waiting_on.as_str(), "counterparty" | "external");
        if is_sla_item && (session_paused || waiting_external) {
            continue;
        }

        let is_manual_timer = item.kind == ProactiveKind::ScheduledReminder
            && item.session_id == "manual-reminders";
        let is_family_bypass =
            item.circle == CircleTier::FamilyInner && cfg.family_bypass_quiet_hours;

        // 免打扰时段内：非紧急家人、非手动定时闹钟暂不弹系统横幅，等次日晨报唤醒
        if in_quiet && !is_manual_timer && !is_family_bypass {
            continue;
        }

        // 单会话冷却（手动定时闹钟与紧急家人不受冷却阻塞）
        if !is_manual_timer && !is_family_bypass && cooldown_secs > 0 {
            if let Some(last_ts) = store.last_session_notified_ts(&item.session_id)? {
                if now_ts.saturating_sub(last_ts) < cooldown_secs {
                    silent_mark_ids.push(item.item_id.clone());
                    continue;
                }
            }
        }

        banner_ready.push(item);
    }

    if !silent_mark_ids.is_empty() {
        store.mark_proactive_items_notified(&silent_mark_ids, now_ts)?;
    }

    if banner_ready.is_empty() {
        return Ok(Vec::new());
    }

    let all_ids: Vec<String> = banner_ready.iter().map(|i| i.item_id.clone()).collect();
    store.mark_proactive_items_notified(&all_ids, now_ts)?;

    // 合盖唤醒防风暴折叠：同一时刻超过 3 条到期提醒自动合并为 1 条汇总通知
    if banner_ready.len() > 3 {
        let urgent = banner_ready
            .iter()
            .any(|i| i.priority == ProactivePriority::P0Urgent);
        let top_titles: Vec<String> = banner_ready
            .iter()
            .take(3)
            .map(|i| truncate_chars(&i.title, 24))
            .collect();
        return Ok(vec![NotificationPayload {
            title: format!("WeSlack · 共有 {} 项到期关注待处理", banner_ready.len()),
            subtitle: "已自动合并多条提醒，避免打扰".to_string(),
            body: format!("优先事项：{}", top_titles.join(" / ")),
            item_ids: all_ids,
            coalesced: true,
            urgent,
        }]);
    }

    let payloads = banner_ready
        .into_iter()
        .map(|item| NotificationPayload {
            title: format!("WeSlack · {}", item.circle.display_label()),
            subtitle: item.title,
            body: truncate_chars(&item.summary, 110),
            item_ids: vec![item.item_id],
            coalesced: false,
            urgent: item.priority == ProactivePriority::P0Urgent,
        })
        .collect();
    Ok(payloads)
}

fn maybe_generate_daily_brief(
    store: &HybridStore,
    now_ts: i64,
    today: &str,
    meta_key: &str,
    target_hhmm: &str,
    window_minutes: u32,
    brief_title: &str,
) -> Result<()> {
    if !is_in_daily_brief_window(now_ts, target_hhmm, window_minutes) {
        return Ok(());
    }
    if store.engine_get(meta_key)?.as_deref() == Some(today) {
        return Ok(());
    }
    let mode = if meta_key.contains("evening") {
        "evening"
    } else {
        "morning"
    };
    let brief = crate::memory::build_daily_rhythm_brief(store, mode, now_ts, true, true)?;
    if brief.must_decide.is_empty()
        && brief.waiting_nudges.is_empty()
        && brief.slipped_today.is_empty()
        && brief.family_care_local.is_empty()
        && brief.fact_conflicts.is_empty()
    {
        store.engine_set(meta_key, today)?;
        return Ok(());
    }

    let dedup_key = sha256_short(&format!("brief|{}|{}", meta_key, today));
    // 自动消警历史旧简报卡片，防止 daily-brief 逐日堆积
    let _ = store.auto_resolve_open_daily_briefs(&dedup_key, now_ts);

    let top_highlights = brief
        .must_decide
        .iter()
        .take(3)
        .map(|i| format!("[{}] {}", i.session_title, truncate_chars(&i.title, 28)))
        .collect::<Vec<_>>()
        .join("；");

    let item = ProactiveItem {
        item_id: format!("pi-{}", &dedup_key[..12]),
        dedup_key,
        kind: ProactiveKind::DailyBrief,
        circle: CircleTier::CustomerDelivery,
        priority: ProactivePriority::P1Important,
        status: ProactiveStatus::Pending,
        session_id: "daily-brief".to_string(),
        session_title: brief_title.to_string(),
        title: format!("{}（{}）", brief_title, today),
        summary: brief.headline,
        evidence_excerpt: if top_highlights.is_empty() {
            format!(
                "待跟进对方 {} 项 · 今日空档 {} 段 · 前后说法核对 {} 处",
                brief.waiting_nudges.len(),
                brief.agenda_slots.len(),
                brief.fact_conflicts.len()
            )
        } else {
            top_highlights
        },
        suggested_reply: String::new(),
        matched_materials: Vec::new(),
        subscription_id: None,
        due_at_ts: Some(now_ts),
        remind_at_ts: Some(now_ts),
        notified_at_ts: None,
        created_at_ts: now_ts,
        updated_at_ts: now_ts,
        waiting_on: "owner".to_string(),
    };
    let _ = store.upsert_proactive_item(&item, &[])?;
    store.engine_set(meta_key, today)?;
    Ok(())
}

/// 随手资料一键装填：绝对零模拟按键（遵守红线 #1），支持复制话术/链接、macOS 文件对象装填剪贴板（直接 Cmd+V 发送）与访达定位。
pub fn stage_material_for_send(
    store: &HybridStore,
    asset_id: &str,
    mode: &str,
) -> Result<MaterialStageResult> {
    let asset = store
        .get_material(asset_id)?
        .ok_or_else(|| WeSlackError::InvalidInput(format!("未找到资料条目 {}", asset_id)))?;
    let updated = store.record_material_used(asset_id)?;
    let skip_native = std::env::var("WESLACK_NO_OSASCRIPT")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    match mode {
        "clipboard_file" => {
            if asset.kind != MaterialKind::File || asset.file_path.trim().is_empty() {
                return Err(WeSlackError::InvalidInput(
                    "该资料为文本/链接类型，请使用一键复制话术功能".to_string(),
                ));
            }
            let p = Path::new(&asset.file_path);
            if !p.exists() || !p.is_file() {
                return Err(WeSlackError::InvalidInput(format!(
                    "本地资料文件不存在或已移动：{}",
                    asset.file_path
                )));
            }
            let canonical = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
            let canonical_str = canonical.to_string_lossy().to_string();
            let mut native_applied = false;
            #[cfg(target_os = "macos")]
            if !skip_native {
                let script = "on run argv\nset the clipboard to (POSIX file (item 1 of argv))\nend run";
                if let Ok(st) = Command::new("osascript")
                    .args(["-e", script, "--", &canonical_str])
                    .status()
                {
                    native_applied = st.success();
                }
            }
            Ok(MaterialStageResult {
                asset: updated,
                mode: "clipboard_file".to_string(),
                staged_text: asset.content_or_url,
                native_applied,
                hint: if native_applied {
                    "文件已装填至系统剪贴板，切回聊天框直接按 Cmd+V 即可发送".to_string()
                } else {
                    format!("已定位文件 {}（当前环境未启用系统剪贴板文件桥接，可改用访达拖放发送）", canonical_str)
                },
            })
        }
        "reveal_finder" => {
            if asset.file_path.trim().is_empty() {
                return Err(WeSlackError::InvalidInput("该资料未绑定本地文件路径".to_string()));
            }
            let p = Path::new(&asset.file_path);
            if !p.exists() {
                return Err(WeSlackError::InvalidInput(format!(
                    "本地资料文件不存在：{}",
                    asset.file_path
                )));
            }
            let canonical = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
            let mut native_applied = false;
            #[cfg(target_os = "macos")]
            if !skip_native {
                if let Ok(st) = Command::new("open").arg("-R").arg(&canonical).status() {
                    native_applied = st.success();
                }
            }
            Ok(MaterialStageResult {
                asset: updated,
                mode: "reveal_finder".to_string(),
                staged_text: canonical.to_string_lossy().to_string(),
                native_applied,
                hint: "已在访达中定位该文件，可直接拖入微信对话框发送".to_string(),
            })
        }
        _ => {
            let staged_text = if asset.content_or_url.trim().is_empty() {
                asset.title.clone()
            } else {
                asset.content_or_url.clone()
            };
            Ok(MaterialStageResult {
                asset: updated,
                mode: "copy_text".to_string(),
                staged_text,
                native_applied: false,
                hint: "资料说明与链接已备妥，可直接粘贴发送".to_string(),
            })
        }
    }
}
