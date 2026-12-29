use crate::error::{Result, WeSlackError};
use crate::models::{
    ActionTodo, AnalysisEntry, CrmQuoteDeliveryReceipt, CrmQuoteSummary, ThreadClusterCard,
    WebhookDeliveryReceipt,
};
use crate::net_guard::{normalized_url_origin, safe_post_json};
use crate::security::{is_loopback_url, redact_sensitive_for_llm};
use chrono::Utc;

const MAX_WEBHOOK_RESP_BYTES: usize = 1024 * 1024;
const MAX_CRM_RESP_BYTES: usize = 2 * 1024 * 1024;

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

/// 构造企业微信群机器人 Markdown Webhook 载荷（本地脱敏）。
pub fn build_wecom_todo_payload(todo: &ActionTodo) -> serde_json::Value {
    let content = format!(
        "### WeSlack 行动项同步 · {}\n> **事项**：{}\n> **节点**：{} | **金额**：{}\n> **责任人**：{} | **状态**：{}\n> **摘录**：{}",
        redact_sensitive_for_llm(&todo.session_title),
        redact_sensitive_for_llm(&todo.title),
        todo.due_hint.as_deref().unwrap_or("待排期"),
        todo.amount_hint.as_deref().unwrap_or("-"),
        redact_sensitive_for_llm(&todo.owner_name),
        if todo.completed { "已完成" } else { "待跟进" },
        redact_sensitive_for_llm(&todo.source_excerpt)
    );
    serde_json::json!({
        "weslack_schema": "wecom-bot-bridge/v1",
        "msgtype": "markdown",
        "markdown": {
            "content": content
        }
    })
}

/// 构造钉钉自定义机器人 Markdown Webhook 载荷（本地脱敏）。
pub fn build_dingtalk_todo_payload(todo: &ActionTodo) -> serde_json::Value {
    let title = format!("WeSlack 行动项 · {}", redact_sensitive_for_llm(&todo.session_title));
    let text = format!(
        "### {}\n- **事项**：{}\n- **节点**：{}\n- **金额**：{}\n- **责任人**：{}\n- **摘录**：{}",
        title,
        redact_sensitive_for_llm(&todo.title),
        todo.due_hint.as_deref().unwrap_or("待排期"),
        todo.amount_hint.as_deref().unwrap_or("-"),
        redact_sensitive_for_llm(&todo.owner_name),
        redact_sensitive_for_llm(&todo.source_excerpt)
    );
    serde_json::json!({
        "weslack_schema": "dingtalk-bot-bridge/v1",
        "msgtype": "markdown",
        "markdown": {
            "title": title,
            "text": text
        }
    })
}

/// 构造「今日分身晨晚报」推送载荷（支持飞书 / 企业微信 / 钉钉，出站前再次本地脱敏）。
pub fn build_im_brief_payload(target: &str, headline: &str, brief_markdown: &str) -> serde_json::Value {
    let safe_head = redact_sensitive_for_llm(headline);
    let safe_md = redact_sensitive_for_llm(brief_markdown);
    match target {
        "wecom" => serde_json::json!({
            "weslack_schema": "wecom-brief-bridge/v1",
            "msgtype": "markdown",
            "markdown": { "content": safe_md }
        }),
        "dingtalk" => serde_json::json!({
            "weslack_schema": "dingtalk-brief-bridge/v1",
            "msgtype": "markdown",
            "markdown": {
                "title": safe_head,
                "text": safe_md
            }
        }),
        _ => serde_json::json!({
            "weslack_schema": "feishu-brief-bridge/v1",
            "msg_type": "interactive",
            "card": {
                "header": {
                    "title": { "tag": "plain_text", "content": safe_head }
                },
                "elements": [
                    {
                        "tag": "div",
                        "text": { "tag": "lark_md", "content": safe_md }
                    }
                ]
            }
        }),
    }
}

/// 按 Webhook 目标域名自动适配企微 / 飞书 / Lark / 钉钉官方机器人载荷格式（出站前本地脱敏）；
/// 自定义或本机测试回调地址保留原 `fallback_json` 不变。
pub fn format_im_webhook_payload_for_url(
    url: &str,
    title: &str,
    body: &str,
    fallback_json: serde_json::Value,
) -> serde_json::Value {
    let trimmed = url.trim();
    let Some((_, host, _)) = normalized_url_origin(trimmed) else {
        return fallback_json;
    };
    let host_lower = host.to_ascii_lowercase();
    let clean_title = title.trim();
    let clean_body = body.trim();
    if host_lower == "qyapi.weixin.qq.com" || host_lower.ends_with(".qyapi.weixin.qq.com") {
        let md = if clean_title.is_empty() {
            clean_body.to_string()
        } else if clean_body.is_empty() {
            format!("### {clean_title}")
        } else {
            format!("### {clean_title}\n{clean_body}")
        };
        return build_im_brief_payload("wecom", clean_title, &md);
    }
    if host_lower == "open.feishu.cn"
        || host_lower.ends_with(".feishu.cn")
        || host_lower == "open.larksuite.com"
        || host_lower.ends_with(".larksuite.com")
    {
        return build_im_brief_payload("feishu", clean_title, clean_body);
    }
    if host_lower == "oapi.dingtalk.com" || host_lower.ends_with(".dingtalk.com") {
        let md = if clean_title.is_empty() {
            clean_body.to_string()
        } else if clean_body.is_empty() {
            format!("### {clean_title}")
        } else {
            format!("### {clean_title}\n{clean_body}")
        };
        return build_im_brief_payload("dingtalk", clean_title, &md);
    }
    fallback_json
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
    let Some((scheme, _, _)) = normalized_url_origin(url) else {
        return Err(WeSlackError::WebhookDeliveryFailed(
            "Webhook 地址格式非法（拒绝 userinfo、反斜杠、控制字符或非 http/https 协议）"
                .to_string(),
        ));
    };
    let allow_loopback = is_loopback_url(url, false);
    if scheme != "https" && !allow_loopback {
        return Err(WeSlackError::WebhookDeliveryFailed(
            "Webhook 地址必须使用 https://（仅本机调试允许 http://127.0.0.1 或 http://localhost）"
                .to_string(),
        ));
    }

    let body_json = serde_json::to_string(&payload)
        .map_err(|e| WeSlackError::WebhookDeliveryFailed(format!("序列化 Webhook 载荷失败: {}", e)))?;
    let response = safe_post_json(
        url,
        &[("Content-Type", "application/json")],
        &body_json,
        6,
        MAX_WEBHOOK_RESP_BYTES,
        allow_loopback,
    )
    .map_err(|e| WeSlackError::WebhookDeliveryFailed(e.to_string()))?;

    let status = response.status;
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

/// 构造脱敏后的 WeSlack → CRM 自动报价事件载荷（严禁包含 raw / 原始聊天字段）。
pub fn build_crm_quote_event_payload(
    entry: &AnalysisEntry,
    tenant_id: &str,
    customer_company: Option<&str>,
    contact_name: Option<&str>,
    domain: Option<&str>,
    ad_budget_amount: Option<f64>,
    no_discount: Option<bool>,
) -> serde_json::Value {
    let safe_chat = redact_sensitive_for_llm(entry.chat.trim());
    let safe_summary = redact_sensitive_for_llm(entry.summary.trim());
    let safe_facts: Vec<String> = entry
        .deep
        .facts
        .iter()
        .map(|f| redact_sensitive_for_llm(f.trim()))
        .filter(|f| !f.is_empty())
        .collect();
    let safe_decisions: Vec<serde_json::Value> = entry
        .deep
        .decisions
        .iter()
        .map(|d| {
            serde_json::json!({
                "decision": redact_sensitive_for_llm(d.decision.trim()),
                "reason": redact_sensitive_for_llm(d.reason.trim())
            })
        })
        .collect();
    let safe_problems: Vec<serde_json::Value> = entry
        .deep
        .problems
        .iter()
        .map(|p| {
            serde_json::json!({
                "issue": redact_sensitive_for_llm(p.issue.trim()),
                "cause": redact_sensitive_for_llm(p.cause.trim())
            })
        })
        .collect();
    let safe_risks: Vec<String> = entry
        .deep
        .risks
        .iter()
        .map(|r| redact_sensitive_for_llm(r.trim()))
        .filter(|r| !r.is_empty())
        .collect();
    let safe_people: Vec<serde_json::Value> = entry
        .deep
        .people
        .iter()
        .map(|p| {
            serde_json::json!({
                "name": redact_sensitive_for_llm(p.name.trim()),
                "role": redact_sensitive_for_llm(p.role.trim())
            })
        })
        .collect();
    let safe_todos: Vec<serde_json::Value> = entry
        .todos
        .iter()
        .map(|t| {
            serde_json::json!({
                "task": redact_sensitive_for_llm(t.task.trim()),
                "who": redact_sensitive_for_llm(t.who.trim()),
                "due": redact_sensitive_for_llm(t.due.trim())
            })
        })
        .collect();

    let company = customer_company
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(redact_sensitive_for_llm)
        .unwrap_or_else(|| {
            if safe_chat.is_empty() {
                "WeSlack 客户线索".to_string()
            } else {
                safe_chat.clone()
            }
        });

    let mut customer = serde_json::Map::new();
    customer.insert("company".to_string(), serde_json::Value::String(company));
    if let Some(c) = contact_name.map(str::trim).filter(|s| !s.is_empty()) {
        customer.insert(
            "contact_name".to_string(),
            serde_json::Value::String(redact_sensitive_for_llm(c)),
        );
    }
    if let Some(d) = domain.map(str::trim).filter(|s| !s.is_empty()) {
        customer.insert("domain".to_string(), serde_json::Value::String(d.to_string()));
    }

    let mut commercial = serde_json::Map::new();
    if let Some(flag) = no_discount {
        commercial.insert("no_discount".to_string(), serde_json::Value::Bool(flag));
    }
    if let Some(ad) = ad_budget_amount {
        if ad.is_finite() && ad >= 0.0 {
            commercial.insert("ad_budget_amount".to_string(), serde_json::json!(ad.round()));
        }
    }

    let mut root = serde_json::json!({
        "weslack_schema": "weslack.quote_event/v1",
        "source_event_id": format!("weslack:entry:{}:{}", entry.id, entry.created_at),
        "chat": safe_chat,
        "summary": safe_summary,
        "customer": serde_json::Value::Object(customer),
        "people": safe_people,
        "facts": safe_facts,
        "decisions": safe_decisions,
        "problems": safe_problems,
        "risks": safe_risks,
        "todos": safe_todos,
        "commercial": serde_json::Value::Object(commercial),
        "privacy": {
            "contains_raw_messages": false,
            "redacted_locally": true
        }
    });
    if !tenant_id.trim().is_empty() {
        if let Some(obj) = root.as_object_mut() {
            obj.insert(
                "tenant_id".to_string(),
                serde_json::Value::String(tenant_id.trim().to_string()),
            );
        }
    }
    root
}

/// 将脱敏后的事件载荷 POST 至 Console/CRM 自动报价接口并解析回执。
pub fn deliver_crm_quote_event(
    endpoint_url: &str,
    bearer_auth: Option<&str>,
    payload: serde_json::Value,
) -> Result<CrmQuoteDeliveryReceipt> {
    let url = endpoint_url.trim();
    if url.is_empty() {
        return Err(WeSlackError::WebhookDeliveryFailed(
            "尚未配置 CRM 自动报价连接器地址，请在「设置 → CRM 自动报价连接器」中填写".to_string(),
        ));
    }
    let Some((scheme, _, _)) = normalized_url_origin(url) else {
        return Err(WeSlackError::WebhookDeliveryFailed(
            "CRM 连接器地址格式非法（拒绝 userinfo、反斜杠、控制字符或非 http/https 协议）"
                .to_string(),
        ));
    };
    let allow_loopback = is_loopback_url(url, false);
    if scheme != "https" && !allow_loopback {
        return Err(WeSlackError::WebhookDeliveryFailed(
            "CRM 连接器地址必须使用 https://（仅本机调试允许 http://127.0.0.1 或 http://localhost）"
                .to_string(),
        ));
    }

    let body_json = serde_json::to_string(&payload)
        .map_err(|e| WeSlackError::WebhookDeliveryFailed(format!("序列化 CRM 载荷失败: {}", e)))?;
    let auth_header = bearer_auth
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|cred| format!("Bearer {}", cred));
    let mut headers: Vec<(&str, &str)> = vec![("Content-Type", "application/json")];
    if let Some(ref auth) = auth_header {
        headers.push(("Authorization", auth.as_str()));
    }

    let response = safe_post_json(
        url,
        &headers,
        &body_json,
        25,
        MAX_CRM_RESP_BYTES,
        allow_loopback,
    )
    .map_err(|e| WeSlackError::WebhookDeliveryFailed(format!("CRM 自动报价投递失败: {}", e)))?;

    let status = response.status;
    let resp_json: serde_json::Value =
        serde_json::from_str(&response.body).unwrap_or_else(|_| serde_json::json!({}));

    if !(200..300).contains(&status) {
        let msg = resp_json
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("远端返回非成功状态");
        return Err(WeSlackError::WebhookDeliveryFailed(format!(
            "CRM 返回 HTTP {}：{}",
            status, msg
        )));
    }

    let delivered_at = Utc::now().to_rfc3339();
    let quote = resp_json
        .get("quoteNo")
        .and_then(|v| v.as_str())
        .map(|qno| CrmQuoteSummary {
            quote_no: qno.to_string(),
            currency: resp_json
                .get("currency")
                .and_then(|v| v.as_str())
                .unwrap_or("CNY")
                .to_string(),
            final_total: resp_json
                .get("finalTotal")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0),
            infrastructure_and_service_total: resp_json
                .get("infrastructureAndServiceTotal")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0),
            ad_budget_total: resp_json
                .get("adBudgetTotal")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0),
            no_discount: resp_json
                .get("noDiscount")
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
            crm_synced: resp_json
                .get("crmSynced")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            crm_lead_id: resp_json
                .get("crmLeadId")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            crm_record_url: resp_json
                .get("crmRecordUrl")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            quotes_url: resp_json
                .get("quotesUrl")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            delivered_at: delivered_at.clone(),
        });

    Ok(CrmQuoteDeliveryReceipt {
        target: "CRM 自动报价".to_string(),
        status_code: status,
        delivered_at,
        mode: "live_delivered".to_string(),
        quote,
        mapped_payload: payload,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webhook_rejects_loopback_lookalike_and_userinfo() {
        for bad in [
            "http://127.0.0.1.evil.com/hook",
            "http://127.0.0.1@evil.com/hook",
            "http://localhost.evil.com/hook",
            "https://user:pass@example.com/hook",
        ] {
            assert!(deliver_webhook_json("test", bad, serde_json::json!({})).is_err());
        }
    }

    #[test]
    fn format_im_webhook_payload_detects_im_vendors_and_preserves_custom_fallback() {
        let fallback = serde_json::json!({ "weslack_schema": "custom/v1", "ok": true });

        let wecom = format_im_webhook_payload_for_url(
            "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=abc",
            "分身提醒",
            "客户手机13812345678请回电",
            fallback.clone(),
        );
        assert_eq!(wecom["msgtype"], "markdown");
        let wecom_md = wecom["markdown"]["content"].as_str().unwrap_or("");
        assert!(wecom_md.contains("138****5678"));
        assert!(!wecom_md.contains("13812345678"));

        let feishu = format_im_webhook_payload_for_url(
            "https://open.feishu.cn/open-apis/bot/v2/hook/xyz",
            "今日简报",
            "共有 2 项待拍板",
            fallback.clone(),
        );
        assert_eq!(feishu["msg_type"], "interactive");
        assert_eq!(feishu["card"]["header"]["title"]["content"], "今日简报");

        let lark = format_im_webhook_payload_for_url(
            "https://open.larksuite.com/open-apis/bot/v2/hook/xyz",
            "Daily Brief",
            "2 items pending",
            fallback.clone(),
        );
        assert_eq!(lark["msg_type"], "interactive");

        let ding = format_im_webhook_payload_for_url(
            "https://oapi.dingtalk.com/robot/send?access_token=tok",
            "离席提醒",
            "宁波港报价确认",
            fallback.clone(),
        );
        assert_eq!(ding["msgtype"], "markdown");
        assert_eq!(ding["markdown"]["title"], "离席提醒");

        let custom = format_im_webhook_payload_for_url(
            "http://127.0.0.1:9999/hook",
            "提醒",
            "内容",
            fallback.clone(),
        );
        assert_eq!(custom, fallback);
    }
}
