use crate::error::{Result, WeSlackError};
use crate::models::{ActionTodo, ThreadClusterCard, WebhookDeliveryReceipt};
use chrono::Utc;
use std::time::Duration;

/// 构造飞书多维表格 / 飞书自定义机器人通用 Webhook JSON 载荷。
pub fn build_feishu_todo_payload(todo: &ActionTodo) -> serde_json::Value {
    serde_json::json!({
        "msg_type": "interactive",
        "weslack_schema": "feishu-bitable-bridge/v1",
        "record": {
            "任务标题": todo.title,
            "所属群聊": todo.session_title,
            "事项分类": todo.category,
            "时间节点": todo.due_hint.clone().unwrap_or_else(|| "待排期".to_string()),
            "涉及金额": todo.amount_hint.clone().unwrap_or_else(|| "-".to_string()),
            "责任人": todo.owner_name,
            "完成状态": if todo.completed { "已完成" } else { "待跟进" },
            "原话摘录": todo.source_excerpt,
            "来源消息ID": todo.source_message_id
        },
        "card": {
            "header": {
                "title": { "tag": "plain_text", "content": format!("WeSlack 行动项同步 · {}", todo.session_title) }
            },
            "elements": [
                {
                    "tag": "div",
                    "text": {
                        "tag": "lark_md",
                        "content": format!(
                            "**事项**：{}\n**节点**：{} | **金额**：{}\n**原话**：{}",
                            todo.title,
                            todo.due_hint.as_deref().unwrap_or("未标注"),
                            todo.amount_hint.as_deref().unwrap_or("-"),
                            todo.source_excerpt
                        )
                    }
                }
            ]
        }
    })
}

/// 构造 Notion Database / Webhook 桥接标准属性载荷。
pub fn build_notion_todo_payload(todo: &ActionTodo) -> serde_json::Value {
    serde_json::json!({
        "weslack_schema": "notion-database-bridge/v1",
        "properties": {
            "Name": {
                "title": [{ "text": { "content": todo.title } }]
            },
            "Session": {
                "rich_text": [{ "text": { "content": todo.session_title } }]
            },
            "Category": {
                "select": { "name": format!("{:?}", todo.category) }
            },
            "DueHint": {
                "rich_text": [{ "text": { "content": todo.due_hint.clone().unwrap_or_default() } }]
            },
            "Amount": {
                "rich_text": [{ "text": { "content": todo.amount_hint.clone().unwrap_or_default() } }]
            },
            "Completed": {
                "checkbox": todo.completed
            },
            "SourceExcerpt": {
                "rich_text": [{ "text": { "content": todo.source_excerpt } }]
            }
        }
    })
}

pub fn build_cluster_webhook_payload(target: &str, card: &ThreadClusterCard) -> serde_json::Value {
    serde_json::json!({
        "weslack_schema": "cluster-summary-bridge/v1",
        "target": target,
        "cluster_id": card.cluster_id,
        "topic_title": card.topic_title,
        "conclusion": card.conclusion,
        "participants": card.participants,
        "pending_decisions": card.pending_decisions,
        "message_count": card.message_ids.len()
    })
}

/// 发送标准 HTTP JSON Webhook（支持飞书机器人/多维表格自动化 Webhook、Notion 自动化桥或本机回环校验）。
pub fn deliver_webhook_json(
    target_name: &str,
    webhook_url: &str,
    payload: serde_json::Value,
) -> Result<WebhookDeliveryReceipt> {
    let url = webhook_url.trim();
    if url.is_empty() {
        return Err(WeSlackError::WebhookDeliveryFailed(format!(
            "尚未配置 {} Webhook 地址",
            target_name
        )));
    }
    if !(url.starts_with("https://") || url.starts_with("http://127.0.0.1") || url.starts_with("http://localhost")) {
        return Err(WeSlackError::WebhookDeliveryFailed(
            "Webhook 地址必须使用 https://（仅本机调试允许 http://127.0.0.1）".to_string(),
        ));
    }

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(4))
        .timeout_read(Duration::from_secs(6))
        .build();

    let response = agent
        .post(url)
        .set("Content-Type", "application/json")
        .send_json(payload.clone())
        .map_err(|e| WeSlackError::WebhookDeliveryFailed(e.to_string()))?;

    let status = response.status();
    if !(200..300).contains(&status) {
        return Err(WeSlackError::WebhookDeliveryFailed(format!(
            "远端返回非成功状态码 HTTP {}",
            status
        )));
    }

    Ok(WebhookDeliveryReceipt {
        target: target_name.to_string(),
        status_code: status,
        delivered_at: Utc::now().to_rfc3339(),
        mapped_payload: payload,
    })
}
