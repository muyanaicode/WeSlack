use crate::error::Result;
use crate::models::{ProactiveItem, ProactiveKind, ProactivePriority, ProactiveStatus};
use crate::storage::HybridStore;
use std::collections::HashMap;

/// 业务事件生命周期：open → waiting → done / archived。
/// 与 ProactiveItem 共用底层表，但语义升级为「可追溯、可执行、跨会话合并」。
pub struct EventRecord {
    pub item: ProactiveItem,
    /// 事件类型：promise / deadline / awaiting_reply / quote / document / risk / custom
    pub event_type: String,
    /// 关联主体（人名/公司名/客户ID）
    pub entity: String,
    /// 事件生命周期
    pub lifecycle: String,
    /// 建议动作（交给智能体 / 回复 / 排日历 / 归档）
    pub suggested_action: String,
    /// 关联的消息 ID 列表
    pub message_ids: Vec<String>,
    /// 跨会话合并键
    pub merge_key: String,
}

impl EventRecord {
    pub fn new(
        item: ProactiveItem,
        event_type: &str,
        entity: &str,
        lifecycle: &str,
        suggested_action: &str,
        message_ids: Vec<String>,
        merge_key: &str,
    ) -> Self {
        Self {
            item,
            event_type: event_type.to_string(),
            entity: entity.to_string(),
            lifecycle: lifecycle.to_string(),
            suggested_action: suggested_action.to_string(),
            message_ids,
            merge_key: merge_key.to_string(),
        }
    }
}

/// 事件扫描窗口：只看最近 30 分钟的新消息。
const SCAN_WINDOW_SECS: i64 = 1800;
/// 每轮最多生成 50 条新事件。
const MAX_EVENTS_PER_TICK: usize = 50;

/// 从白名单会话的新消息中识别业务事件，合并同类，生成待处理事件列表。
pub fn scan_business_events(store: &HybridStore, now_ts: i64) -> Result<Vec<EventRecord>> {
    let sessions = store.list_sessions()?;
    let mut events = Vec::new();

    for session in sessions.iter().filter(|s| s.whitelisted && !s.blacklisted) {
        if events.len() >= MAX_EVENTS_PER_TICK {
            break;
        }
        let cursor = store.get_ingestion_cursor(&session.session_id)?;
        let since_ts = cursor.as_ref().map(|(ts, _)| *ts).unwrap_or(now_ts - SCAN_WINDOW_SECS);
        let messages = store.get_session_messages_since(&session.session_id, since_ts, 200)?;

        if messages.is_empty() {
            continue;
        }

        let settings = store.load_settings()?;
        let user_aliases = &settings.current_user_aliases;
        let mut max_ts = since_ts;
        let mut max_id = cursor.map(|(_, id)| id).unwrap_or_default();

        // 按会话 + 主题聚类消息，识别事件
        let mut groups: HashMap<String, Vec<_>> = HashMap::new();
        for msg in &messages {
            if msg.degradation != crate::models::DegradationKind::None {
                continue;
            }
            let text = msg.display_text.trim();
            if text.is_empty() {
                continue;
            }
            if now_ts - msg.timestamp > 86400 {
                continue;
            }
            if msg.timestamp > max_ts {
                max_ts = msg.timestamp;
                max_id = msg.message_id.clone();
            }
            let is_self = is_self_message(msg, user_aliases);

            // 主题分类：承诺 / 截止 / 待回复 / 报价 / 文档 / 风险
            let (event_type, _priority) = classify_event(text, is_self);
            let Some(event_type) = event_type else {
                continue;
            };
            let key = format!("{}|{}", session.session_id, event_type);
            groups.entry(key).or_default().push(msg.clone());
        }

        for (key, msgs) in groups {
            if events.len() >= MAX_EVENTS_PER_TICK {
                break;
            }
            let parts: Vec<&str> = key.split('|').collect();
            let event_type = parts[1];
            let title = build_event_title(event_type, &msgs);
            let merge_key = format!("ev|{}|{}", session.session_id, event_type);

            let item = ProactiveItem {
                item_id: format!("ev-{}", {
                    use sha2::{Digest, Sha256};
                    let digest = Sha256::digest(merge_key.as_bytes());
                    digest[..6].iter().map(|b| format!("{:02x}", b)).collect::<String>()
                }),
                dedup_key: merge_key.clone(),
                kind: map_event_kind(event_type),
                circle: session.circle,
                priority: map_event_priority(event_type),
                status: ProactiveStatus::Pending,
                session_id: session.session_id.clone(),
                session_title: session.title.clone(),
                title,
                summary: build_event_summary(&msgs),
                evidence_excerpt: msgs.last().map(|m| m.display_text.clone()).unwrap_or_default(),
                suggested_reply: build_suggested_action(event_type, &msgs),
                matched_materials: Vec::new(),
                subscription_id: None,
                due_at_ts: extract_due_time(&msgs),
                remind_at_ts: None,
                notified_at_ts: None,
                created_at_ts: now_ts,
                updated_at_ts: now_ts,
                waiting_on: "owner".to_string(),
            };

            let event = EventRecord::new(
                item,
                event_type,
                &session.title,
                "open",
                &build_suggested_action(event_type, &msgs),
                msgs.iter().map(|m| m.message_id.clone()).collect(),
                &merge_key,
            );
            events.push(event);
        }

        if max_ts > since_ts {
            store.set_ingestion_cursor(&session.session_id, "events", max_ts, &max_id)?;
        }
    }

    Ok(events)
}

fn is_self_message(msg: &crate::models::NormalizedMessage, aliases: &[String]) -> bool {
    let sid_lower = msg.sender_id.trim().to_lowercase();
    let name_trimmed = msg.sender_name.trim();
    if sid_lower == "self" || sid_lower == "me" || name_trimmed == "我" || name_trimmed == "本人" {
        return true;
    }
    aliases.iter().any(|alias| {
        let clean = alias.trim().trim_start_matches('@');
        !clean.is_empty() && clean != "我" && name_trimmed == clean
    })
}

fn classify_event(text: &str, is_self: bool) -> (Option<&str>, ProactivePriority) {
    let t = text.to_lowercase();

    // 承诺：我答应做什么
    if is_self {
        if t.contains("我来") || t.contains("我安排") || t.contains("我给你")
            || t.contains("我发") || t.contains("我确认") || t.contains("我处理")
            || t.contains("我下周") || t.contains("我明天") || t.contains("我今天")
            || t.contains("可以") || t.contains("行") || t.contains("好的")
            || t.contains("没问题") || t.contains("我来定")
        {
            return (Some("promise"), ProactivePriority::P1Important);
        }
    }

    // 截止/到期
    if t.contains("到期") || t.contains("截止") || t.contains("期限")
        || t.contains("最后一天") || t.contains("今天必须") || t.contains("明天必须")
        || t.contains("本周必须") || t.contains("月底前") || t.contains("周五前")
        || t.contains("下周") || t.contains("19号") || t.contains("20号")
    {
        return (Some("deadline"), ProactivePriority::P0Urgent);
    }

    // 待回复：对方在等我
    if !is_self {
        if t.contains("吗") || t.contains("？") || t.contains("?")
            || t.contains("请问") || t.contains("方便吗") || t.contains("怎么样")
            || t.contains("能不能") || t.contains("是否可以") || t.contains("需要吗")
            || t.contains("要不要") || t.contains("可以吗")
        {
            return (Some("awaiting_reply"), ProactivePriority::P1Important);
        }
    }

    // 报价/接单
    if t.contains("报价") || t.contains("价格") || t.contains("多少钱")
        || t.contains("优惠") || t.contains("折扣") || t.contains("定版")
        || t.contains("final") || t.contains("fob") || t.contains("cif")
    {
        return (Some("quote"), ProactivePriority::P0Urgent);
    }

    // 文档/资料
    if t.contains("发你") || t.contains("发群里") || t.contains("资料")
        || t.contains("文件") || t.contains("合同") || t.contains("单证")
        || t.contains("发票") || t.contains("清单") || t.contains("报表")
    {
        return (Some("document"), ProactivePriority::P1Important);
    }

    // 风险/冲突
    if t.contains("风险") || t.contains("冲突") || t.contains("问题")
        || t.contains("错误") || t.contains("异常") || t.contains("失败")
        || t.contains("逾期") || t.contains("未申报") || t.contains("未处理")
    {
        return (Some("risk"), ProactivePriority::P0Urgent);
    }

    (None, ProactivePriority::P2Digest)
}

fn map_event_kind(event_type: &str) -> ProactiveKind {
    match event_type {
        "promise" => ProactiveKind::ScheduledReminder,
        "deadline" => ProactiveKind::ScheduledReminder,
        "awaiting_reply" => ProactiveKind::FollowupNudge,
        "quote" => ProactiveKind::OrderOrService,
        "document" => ProactiveKind::OrderOrService,
        "risk" => ProactiveKind::FactConflict,
        _ => ProactiveKind::OpportunityRadar,
    }
}

fn map_event_priority(event_type: &str) -> ProactivePriority {
    match event_type {
        "deadline" | "quote" | "risk" => ProactivePriority::P0Urgent,
        "promise" | "awaiting_reply" | "document" => ProactivePriority::P1Important,
        _ => ProactivePriority::P2Digest,
    }
}

fn build_event_title(event_type: &str, msgs: &[crate::models::NormalizedMessage]) -> String {
    let count = msgs.len();
    let sample = msgs.last().map(|m| m.display_text.clone()).unwrap_or_default();
    let short = if sample.len() > 40 {
        format!("{}…", &sample[..40])
    } else {
        sample
    };
    match event_type {
        "promise" => format!("承诺待履约（{} 条）", count),
        "deadline" => format!("截止/到期：{}", short),
        "awaiting_reply" => format!("待回复（{} 条）", count),
        "quote" => format!("报价/接单：{}", short),
        "document" => format!("资料/文档（{} 条）", count),
        "risk" => format!("风险/冲突：{}", short),
        _ => format!("业务事件（{} 条）", count),
    }
}

fn build_event_summary(msgs: &[crate::models::NormalizedMessage]) -> String {
    msgs.iter()
        .map(|m| format!("{}：{}", m.sender_name, m.display_text))
        .collect::<Vec<_>>()
        .join("\n")
}

fn build_suggested_action(event_type: &str, msgs: &[crate::models::NormalizedMessage]) -> String {
    let sample = msgs.last().map(|m| m.display_text.clone()).unwrap_or_default();
    match event_type {
        "promise" => format!("我承诺了「{}」，需要跟进履约", sample),
        "deadline" => format!("「{}」有明确时间要求，建议排日历并设提醒", sample),
        "awaiting_reply" => format!("对方在等回复：「{}」", sample),
        "quote" => format!("报价/接单：「{}」，建议交给本地智能体处理", sample),
        "document" => format!("需要准备/发送资料：「{}」", sample),
        "risk" => format!("检测到风险：「{}」，建议立即处理", sample),
        _ => format!("「{}」", sample),
    }
}

fn extract_due_time(msgs: &[crate::models::NormalizedMessage]) -> Option<i64> {
    // 简单提取：如果文本包含「明天」「今天」「下周」等，计算对应时间戳
    let text = msgs.last().map(|m| m.display_text.clone()).unwrap_or_default();
    let now = chrono::Utc::now().timestamp();
    if text.contains("今天") {
        return Some(now + 3600 * 4); // 4小时后
    }
    if text.contains("明天") {
        return Some(now + 86400);
    }
    if text.contains("下周") {
        return Some(now + 86400 * 7);
    }
    None
}

/// 将事件写入 proactive_items 表（复用现有存储）。
pub fn persist_events(store: &HybridStore, events: &[EventRecord]) -> Result<usize> {
    let mut created = 0;
    for event in events {
        if store.upsert_proactive_item(&event.item, &[])? {
            created += 1;
        }
    }
    Ok(created)
}

/// 获取今日需要关注的事件（按优先级排序，限制数量）。
pub fn get_today_events(store: &HybridStore, limit: usize) -> Result<Vec<ProactiveItem>> {
    store.list_proactive_items(None, false, limit)
}
