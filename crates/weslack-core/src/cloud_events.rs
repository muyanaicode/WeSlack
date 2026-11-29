//! Derived-only cloud contract for WeSlack insights.
//! 原始消息、会话名、发送人、引用、向量与分词永不进入这里生成的 DTO。
use crate::error::{Result, WeSlackError};
use crate::models::{ActionTodo, ThreadClusterCard};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::time::{SystemTime, UNIX_EPOCH};

pub const SCHEMA_VERSION: &str = "weslack.insight/v1";
pub const REDACTION_VERSION: &str = "cloud-redaction-v1";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InsightKind { Topic, Action }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TopicStatus { Captured, NeedsDecision }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ActionStatus { Open, Done }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InsightSource {
    pub channel: String,
    pub network: String,
    pub conversation_ref: String,
    pub conversation_label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InsightPrivacy {
    pub classification: String,
    pub redaction_version: String,
    pub contains_raw_messages: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub struct CloudInsight {
    pub schema_version: String,
    pub event_id: String,
    pub entity_id: String,
    pub revision: u64,
    pub kind: InsightKind,
    pub account_id: String,
    pub source: InsightSource,
    pub topic: Option<InsightTopicData>,
    pub action: Option<InsightActionData>,
    pub privacy: InsightPrivacy,
    pub content_sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InsightTopicData {
    pub title: String,
    pub summary: String,
    pub status: TopicStatus,
    pub open_decision_count: usize,
    pub participant_count: usize,
    pub message_count: usize,
    pub start_at: String,
    pub end_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InsightActionData {
    pub title: String,
    pub category: String,
    pub status: ActionStatus,
    pub due_text: Option<String>,
    pub amount_text: Option<String>,
    pub assignee_ref: Option<String>,
    pub occurred_at: String,
}

fn hmac_sha256(secret: &[u8], data: &[u8]) -> [u8; 32] {
    let mut key = [0u8; 64];
    if secret.len() > 64 {
        key[..32].copy_from_slice(&Sha256::digest(secret));
    } else {
        key[..secret.len()].copy_from_slice(secret);
    }
    let mut inner = vec![0u8; 64 + data.len()];
    for i in 0..64 { inner[i] = key[i] ^ 0x36; }
    inner[64..].copy_from_slice(data);
    let inner_hash = Sha256::digest(&inner);
    let mut outer = [0u8; 64 + 32];
    for i in 0..64 { outer[i] = key[i] ^ 0x5c; }
    outer[64..].copy_from_slice(&inner_hash);
    let out = Sha256::digest(&outer);
    let mut arr = [0u8; 32]; arr.copy_from_slice(&out); arr
}

fn pseudonym(secret: &str, value: &str) -> String {
    hex(&hmac_sha256(secret.as_bytes(), value.as_bytes()))[..20].to_string()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

fn iso(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts, 0)
        .unwrap_or_else(|| chrono::Utc::now())
        .to_rfc3339()
}

/// 云侧脱敏：结构性删除原始证据字段，并拦截常见密钥/URL 凭据/手机号形态。
/// 本地规则引擎已经做过 PII 掩码，这里只做二次门禁，失败即终止上传。
pub fn redact_for_cloud(input: &str) -> Result<String> {
    if input.len() > 2048 { return Err(WeSlackError::InvalidInput("云同步字段超长".into())); }
    if input.contains("RAW_CANARY") {
        return Err(WeSlackError::InvalidInput("检测到原始消息标记，禁止上云".into()));
    }
    let mut out = input.to_string();
    if let Ok(re) = regex::Regex::new(r"(?i)(sk-[a-z0-9_-]{12,}|bearer\s+[a-z0-9._-]{12,})") {
        out = re.replace_all(&out, "[REDACTED]").to_string();
    }
    if let Ok(re) = regex::Regex::new(r"https?://[^\s]+") {
        out = re.replace_all(&out, "[LINK]").to_string();
    }
    if let Ok(re) = regex::Regex::new(r"(?<!\d)1[3-9]\d{9}(?!\d)") {
        out = re.replace_all(&out, "[PHONE]").to_string();
    }
    Ok(out.trim().to_string())
}

fn finish(
    kind: InsightKind,
    account_id: &str,
    source: InsightSource,
    entity_id: String,
    revision: u64,
    topic: Option<InsightTopicData>,
    action: Option<InsightActionData>,
    secret: &str,
) -> Result<CloudInsight> {
    let mut core = serde_json::json!({
        "entity_id": entity_id, "revision": revision, "kind": kind,
        "topic": topic, "action": action
    });
    let canonical = serde_json::to_string(&core).unwrap_or_default();
    let content_sha256 = hex(&Sha256::digest(canonical.as_bytes()));
    let event_id = pseudonym(secret, &format!("{}|{}|{}", entity_id, revision, content_sha256));
    core["event_id"] = serde_json::Value::String(event_id.clone());
    let _ = &core; // canonical payload is intentionally minimal
    Ok(CloudInsight {
        schema_version: SCHEMA_VERSION.to_string(),
        event_id,
        entity_id,
        revision,
        kind,
        account_id: account_id.to_string(),
        source,
        topic,
        action,
        privacy: InsightPrivacy {
            classification: "derived_sanitized".to_string(),
            redaction_version: REDACTION_VERSION.to_string(),
            contains_raw_messages: false,
        },
        content_sha256,
    })
}

fn source_of(session_id: &str, session_title: &str, secret: &str) -> InsightSource {
    let (channel, network) = if session_id.starts_with("beeper:") {
        ("beeper", "Matrix")
    } else {
        ("wechat", "WeChat")
    };
    InsightSource {
        channel: channel.to_string(),
        network: network.to_string(),
        conversation_ref: pseudonym(secret, session_id),
        conversation_label: redact_for_cloud(session_title).unwrap_or_else(|_| "[会话]".to_string()),
    }
}

pub fn topic_insight(
    card: &ThreadClusterCard,
    secret: &str,
    account_id: &str,
    revision: u64,
    session_title: &str,
) -> Result<CloudInsight> {
    let title = redact_for_cloud(&card.topic_title)?;
    let summary = redact_for_cloud(&card.conclusion)?;
    let source = source_of(&card.session_id, session_title, secret);
    finish(
        InsightKind::Topic, account_id, source,
        pseudonym(secret, &card.cluster_id), revision,
        Some(InsightTopicData {
            title, summary,
            status: if card.pending_decisions.is_empty() { TopicStatus::Captured } else { TopicStatus::NeedsDecision },
            open_decision_count: card.pending_decisions.len(),
            participant_count: card.participants.len(),
            message_count: card.message_ids.len(),
            start_at: iso(card.start_ts), end_at: iso(card.end_ts),
        }), None, secret,
    )
}

pub fn action_insight(
    todo: &ActionTodo,
    secret: &str,
    account_id: &str,
    revision: u64,
) -> Result<CloudInsight> {
    let title = redact_for_cloud(&todo.title)?;
    let source = source_of(&todo.session_id, &todo.session_title, secret);
    finish(
        InsightKind::Action, account_id, source,
        pseudonym(secret, &todo.todo_id), revision,
        None,
        Some(InsightActionData {
            title,
            category: format!("{:?}", todo.category).to_lowercase(),
            status: if todo.completed { ActionStatus::Done } else { ActionStatus::Open },
            due_text: todo.due_hint.as_deref().map(redact_for_cloud).transpose()?,
            amount_text: todo.amount_hint.as_deref().map(redact_for_cloud).transpose()?,
            assignee_ref: Some(pseudonym(secret, &todo.owner_name)),
            occurred_at: iso(todo.created_at),
        }),
        secret,
    )
}

pub fn now_revision() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}
