//! Beeper/Matrix 只读源适配器：复用 WeSlack 现有清洗、白名单、混合检索与聚类管线。
//!
//! 设计红线（与 ADR-001~005 一致）：
//!   - 只调用本机 Beeper Open 的只读 HTTP 面（/v1/chats、/v1/chats/:id/messages）；
//!   - 绝不发消息、绝不回写任何远端；
//!   - 令牌不落配置文件，只从环境变量读取；
//!   - 会话默认 `whitelisted=false`，显式勾选后才入库。

use crate::error::{Result, WeSlackError};
use crate::models::{AppSettings, RawChatMessage};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveredSession {
    pub session_id: String,
    pub title: String,
    pub is_group: bool,
    pub participant_count: usize,
    pub network: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BeeperSourceStatus {
    pub configured: bool,
    pub api_base: String,
    pub token_env: String,
    pub token_present: bool,
}

pub struct BeeperAdapter {
    api_base: String,
    token: String,
    token_env: String,
}

impl BeeperAdapter {
    pub fn from_settings(settings: &AppSettings) -> Result<Self> {
        let base = settings.beeper_api_base.trim().trim_end_matches('/').to_string();
        let env_name = if settings.beeper_token_env.trim().is_empty() {
            "WESLACK_BEEPER_TOKEN".to_string()
        } else {
            settings.beeper_token_env.trim().to_string()
        };
        let token = std::env::var(&env_name).unwrap_or_default().trim().to_string();
        if token.is_empty() {
            return Err(WeSlackError::McpSourceOffline(format!(
                "环境变量 {} 未设置（令牌不写入配置文件）",
                env_name
            )));
        }
        let authority = base
            .strip_prefix("http://")
            .and_then(|rest| rest.split('/').next())
            .unwrap_or("");
        let host = authority.split('@').last().unwrap_or(authority);
        let bare = if let Some(rest) = host.strip_prefix('[') {
            rest.split(']').next().unwrap_or(host)
        } else {
            host.split(':').next().unwrap_or(host)
        };
        if !matches!(bare, "127.0.0.1" | "localhost" | "::1") {
            return Err(WeSlackError::McpSourceOffline(
                "Beeper 本地 API 只允许 loopback 地址".to_string(),
            ));
        }
        Ok(Self { api_base: base, token, token_env: env_name })
    }

    pub fn status(&self) -> BeeperSourceStatus {
        BeeperSourceStatus {
            configured: true,
            api_base: self.api_base.clone(),
            token_env: self.token_env.clone(),
            token_present: !self.token.is_empty(),
        }
    }

    fn get_json(&self, path: &str) -> Result<Value> {
        let url = format!("{}{}", self.api_base, path);
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(3))
            .timeout_read(Duration::from_secs(8))
            .build();
        let response = agent
            .get(&url)
            .set("Authorization", &format!("Bearer {}", self.token))
            .call()
            .map_err(|e| WeSlackError::McpSourceOffline(format!("Beeper 本地 API 不可用: {}", e)))?;
        let text = response
            .into_string()
            .map_err(|e| WeSlackError::McpSourceOffline(format!("Beeper 响应读取失败: {}", e)))?;
        serde_json::from_str(&text)
            .map_err(|e| WeSlackError::McpSourceOffline(format!("Beeper 响应不是合法 JSON: {}", e)))
    }

    pub fn fetch_sessions(&self, limit: usize) -> Result<Vec<DiscoveredSession>> {
        let value = self.get_json(&format!("/chats?limit={}", limit.min(200)))?;
        let items = value
            .get("items")
            .and_then(|v| v.as_array())
            .ok_or_else(|| WeSlackError::McpSourceOffline("Beeper /chats 缺少 items".to_string()))?;
        Ok(items.iter().map(|c| map_session(c)).collect())
    }

    pub fn fetch_history(&self, session_id: &str, limit: usize) -> Result<Vec<RawChatMessage>> {
        let path = format!(
            "/chats/{}/messages?limit={}",
            urlencode(session_id),
            limit.min(200)
        );
        let value = self.get_json(&path)?;
        let items = value
            .get("items")
            .and_then(|v| v.as_array())
            .ok_or_else(|| WeSlackError::McpSourceOffline("Beeper messages 缺少 items".to_string()))?;
        let chat_id = session_id.strip_prefix("beeper:").unwrap_or(session_id);
        Ok(items
            .iter()
            .map(|m| map_message(chat_id, chat_id, m))
            .collect())
    }
}

pub fn map_session(value: &Value) -> DiscoveredSession {
    let raw_id = value
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown");
    let session_id = format!("beeper:{}", raw_id);
    let participants = value.get("participants").and_then(|p| p.get("total")).and_then(|v| v.as_u64()).unwrap_or(2) as usize;
    DiscoveredSession {
        session_id,
        title: value.get("title").and_then(|v| v.as_str()).unwrap_or("未命名会话").to_string(),
        is_group: value.get("type").and_then(|v| v.as_str()).unwrap_or("single") == "group",
        participant_count: participants.max(1),
        network: value.get("network").and_then(|v| v.as_str()).unwrap_or("Matrix").to_string(),
    }
}

/// 把 Beeper Client API v5 的 Message 形状映射成 WeSlack 的 RawChatMessage。
/// 纯函数，便于离线对拍；不接触网络、不做任何写操作。
pub fn map_message(chat_id: &str, chat_title: &str, value: &Value) -> RawChatMessage {
    let id = value.get("id").and_then(|v| v.as_str()).unwrap_or("unknown");
    let ts_ms = value
        .get("timestamp")
        .and_then(|v| v.as_str())
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.timestamp())
        .unwrap_or_else(|| chrono::Utc::now().timestamp());
    let text = value.get("text").and_then(|v| v.as_str()).unwrap_or("");
    let attachments = value.get("attachments").and_then(|v| v.as_array());
    let (msg_type, content) = match attachments.and_then(|a| a.first()) {
        Some(att) => {
            let kind = att.get("type").and_then(|v| v.as_str()).unwrap_or("file");
            let name = att.get("fileName").and_then(|v| v.as_str()).unwrap_or("附件");
            let msg_type = match kind {
                "image" | "sticker" => "image",
                "video" => "video",
                "audio" | "voice-note" => "audio",
                _ => "file",
            };
            let body = if text.is_empty() {
                format!("[{}]", name)
            } else {
                format!("{} [{}]", text, name)
            };
            (msg_type.to_string(), body)
        }
        None => ("text".to_string(), text.to_string()),
    };
    RawChatMessage {
        message_id: format!("beeper:{}", id),
        session_id: format!("beeper:{}", chat_id),
        session_title: chat_title.to_string(),
        sender_id: value.get("senderID").and_then(|v| v.as_str()).unwrap_or("beeper:unknown").to_string(),
        sender_name: value
            .get("senderName")
            .and_then(|v| v.as_str())
            .or_else(|| value.get("senderID").and_then(|v| v.as_str()))
            .unwrap_or("未知成员")
            .to_string(),
        timestamp: ts_ms,
        msg_type,
        content,
        quoted_sender: None,
        quoted_preview: None,
        transcript: None,
        source_channel: "beeper".to_string(),
    }
}

fn urlencode(input: &str) -> String {
    let mut out = String::new();
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}
