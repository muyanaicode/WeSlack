use crate::error::Result;
use crate::models::{
    ActionTodo, AppSettings, DegradationKind, NormalizedMessage, ThreadClusterCard, TodoCategory,
};
use crate::security::redact_sensitive_for_llm;
use regex::Regex;
use std::collections::BTreeSet;
use std::sync::OnceLock;
use std::time::Duration;

/// 认知加工输出：3–5 张结构化话题聚类卡片 + 可勾选行动项列表。
pub struct CognitiveOutput {
    pub clusters: Vec<ThreadClusterCard>,
    pub todos: Vec<ActionTodo>,
    pub fallback_notice: Option<String>,
}

pub fn analyze_session_messages(
    session_id: &str,
    messages: &[NormalizedMessage],
    settings: &AppSettings,
) -> Result<CognitiveOutput> {
    if messages.is_empty() {
        return Ok(CognitiveOutput {
            clusters: Vec::new(),
            todos: Vec::new(),
            fallback_notice: None,
        });
    }

    let todos = extract_todos_deterministic(messages, &settings.current_user_aliases);

    // 若用户配置了环境变量中的 API Key，优先尝试 OpenAI 兼容云端聚类（绝不启动本地模型）
    if !settings.llm_api_key_env.trim().is_empty() && !settings.llm_base_url.trim().is_empty() {
        if let Ok(api_key) = std::env::var(settings.llm_api_key_env.trim()) {
            if !api_key.trim().is_empty() {
                match call_openai_compatible_clusters(session_id, messages, settings, api_key.trim()) {
                    Ok(cards) if !cards.is_empty() => {
                        return Ok(CognitiveOutput {
                            clusters: cards,
                            todos,
                            fallback_notice: None,
                        });
                    }
                    Err(err_msg) => {
                        let local_cards = cluster_messages_deterministic(session_id, messages);
                        return Ok(CognitiveOutput {
                            clusters: local_cards,
                            todos,
                            fallback_notice: Some(format!(
                                "ERR_LLM_ENDPOINT_UNREACHABLE: {}（已自动启用端侧语境规则聚类）",
                                err_msg
                            )),
                        });
                    }
                    _ => {}
                }
            }
        }
    }

    let clusters = cluster_messages_deterministic(session_id, messages);
    Ok(CognitiveOutput {
        clusters,
        todos,
        fallback_notice: None,
    })
}

fn call_openai_compatible_clusters(
    session_id: &str,
    messages: &[NormalizedMessage],
    settings: &AppSettings,
    api_key: &str,
) -> std::result::Result<Vec<ThreadClusterCard>, String> {
    let transcript_lines: Vec<String> = messages
        .iter()
        .map(|m| {
            let clean = redact_sensitive_for_llm(&m.display_text);
            format!("[{}] {}: {}", m.message_id, m.sender_name, clean)
        })
        .collect();

    let prompt = format!(
        "请将以下工作群过去24小时消息按讨论主题折叠为3至5张结构化JSON卡片，严格输出JSON对象 {{\"clusters\":[{{\"topic_title\":\"...\",\"conclusion\":\"...\",\"participants\":[\"...\"],\"pending_decisions\":[\"...\"],\"message_ids\":[\"...\"]}}]}}：\n{}",
        transcript_lines.join("\n")
    );

    let endpoint = format!("{}/chat/completions", settings.llm_base_url.trim_end_matches('/'));
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(4))
        .timeout_read(Duration::from_secs(8))
        .build();

    let resp = agent
        .post(&endpoint)
        .set("Authorization", &format!("Bearer {}", api_key))
        .set("Content-Type", "application/json")
        .send_json(ureq::json!({
            "model": settings.llm_model,
            "temperature": 0.1,
            "response_format": { "type": "json_object" },
            "messages": [
                { "role": "system", "content": "你是严谨的中文职场群聊话题聚类引擎，只输出合法 JSON。" },
                { "role": "user", "content": prompt }
            ]
        }))
        .map_err(|e| e.to_string())?;

    let val: serde_json::Value = resp.into_json().map_err(|e| e.to_string())?;
    let content = val["choices"][0]["message"]["content"]
        .as_str()
        .ok_or_else(|| "响应缺少 choices[0].message.content".to_string())?;
    let parsed: serde_json::Value = serde_json::from_str(content).map_err(|e| e.to_string())?;
    let arr = parsed["clusters"]
        .as_array()
        .ok_or_else(|| "JSON 缺少 clusters 数组".to_string())?;

    let min_ts = messages.first().map(|m| m.timestamp).unwrap_or(0);
    let max_ts = messages.last().map(|m| m.timestamp).unwrap_or(0);
    let mut out = Vec::new();
    for (idx, item) in arr.iter().take(5).enumerate() {
        out.push(ThreadClusterCard {
            cluster_id: format!("cls-{}-{}", session_id, idx + 1),
            session_id: session_id.to_string(),
            topic_title: item["topic_title"]
                .as_str()
                .unwrap_or("群聊讨论主题")
                .to_string(),
            conclusion: item["conclusion"]
                .as_str()
                .unwrap_or("已完成上下文聚合")
                .to_string(),
            participants: item["participants"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
            pending_decisions: item["pending_decisions"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
            message_ids: item["message_ids"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
            start_ts: min_ts,
            end_ts: max_ts,
            engine_source: format!("cloud:{}", settings.llm_model),
        });
    }
    Ok(out)
}

/// 针对中国职场微信“一句一发”语境的确定性本地话题聚类引擎（断网或未配 Key 时保证 3–5 张高质量主题卡）。
pub fn cluster_messages_deterministic(
    session_id: &str,
    messages: &[NormalizedMessage],
) -> Vec<ThreadClusterCard> {
    struct BucketDef {
        key: &'static str,
        title: &'static str,
        keywords: &'static [&'static str],
    }

    const BUCKETS: &[BucketDef] = &[
        BucketDef {
            key: "pricing",
            title: "价格核算与商务条款确认",
            keywords: &["报价", "单价", "usd", "rmb", "含税", "fob", "cif", "付款", "定金", "水单", "合同", "年包", "薪资"],
        },
        BucketDef {
            key: "schedule",
            title: "交付排期与关键时间节点",
            keywords: &["交期", "船期", "截关", "发货", "周三", "周五", "下周", "明天", "排期", "面试", "截止", "几点"],
        },
        BucketDef {
            key: "spec",
            title: "规格参数与打样/资料核对",
            keywords: &["样品", "打样", "规格", "材质", "尺寸", "参数", "包装", "箱规", "简历", "候选人", "测试"],
        },
        BucketDef {
            key: "followup",
            title: "风险协同与跨部门待拍板事项",
            keywords: &["@", "确认", "拍板", "跟进", "风险", "延期", "注意", "同步", "补充", "转写", "转发"],
        },
    ];

    let mut grouped: Vec<(&BucketDef, Vec<&NormalizedMessage>)> =
        BUCKETS.iter().map(|b| (b, Vec::new())).collect();
    let mut uncategorized: Vec<&NormalizedMessage> = Vec::new();

    for msg in messages {
        let lower = msg.display_text.to_lowercase();
        let mut matched = false;
        for (bucket, list) in grouped.iter_mut() {
            if bucket.keywords.iter().any(|kw| lower.contains(kw)) {
                list.push(msg);
                matched = true;
                break;
            }
        }
        if !matched {
            uncategorized.push(msg);
        }
    }

    if !uncategorized.is_empty() {
        if let Some((_, last_list)) = grouped.last_mut() {
            last_list.extend(uncategorized);
        }
    }

    let mut cards = Vec::new();
    for (idx, (bucket, list)) in grouped.into_iter().filter(|(_, l)| !l.is_empty()).enumerate() {
        let mut participants_set = BTreeSet::new();
        let mut pending = Vec::new();
        let mut substantive_snippets = Vec::new();

        for m in &list {
            participants_set.insert(m.sender_name.clone());
            if m.degradation == DegradationKind::None {
                substantive_snippets.push(format!("{}: {}", m.sender_name, m.display_text));
            }
            if m.display_text.contains('？')
                || m.display_text.contains('?')
                || m.display_text.contains("请确认")
                || m.display_text.contains("待确认")
                || m.display_text.contains('@')
            {
                pending.push(format!("{}：{}", m.sender_name, truncate_chars(&m.display_text, 44)));
            }
        }

        let conclusion = if substantive_snippets.is_empty() {
            format!("共聚合 {} 条非纯文本或降级占位消息，点击可核对原始时间线。", list.len())
        } else {
            let tail: Vec<String> = substantive_snippets
                .iter()
                .rev()
                .take(2)
                .cloned()
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            truncate_chars(&tail.join("；"), 110)
        };

        if pending.is_empty() {
            if let Some(last) = list.last() {
                pending.push(format!("跟进 {} 最新同步结论", last.sender_name));
            }
        }
        pending.truncate(3);

        cards.push(ThreadClusterCard {
            cluster_id: format!("cls-{}-{}-{}", session_id, bucket.key, idx + 1),
            session_id: session_id.to_string(),
            topic_title: bucket.title.to_string(),
            conclusion,
            participants: participants_set.into_iter().collect(),
            pending_decisions: pending,
            message_ids: list.iter().map(|m| m.message_id.clone()).collect(),
            start_ts: list.first().map(|m| m.timestamp).unwrap_or(0),
            end_ts: list.last().map(|m| m.timestamp).unwrap_or(0),
            engine_source: "local-rule-v1".to_string(),
        });
    }

    cards.truncate(5);
    cards
}

/// 从对话中精准识别时间节点、价格报价、交付承诺及 @我 的行动项。
pub fn extract_todos_deterministic(
    messages: &[NormalizedMessage],
    user_aliases: &[String],
) -> Vec<ActionTodo> {
    static AMOUNT_RE: OnceLock<Regex> = OnceLock::new();
    static DUE_RE: OnceLock<Regex> = OnceLock::new();

    let amount_re = AMOUNT_RE.get_or_init(|| {
        Regex::new(r"(?i)((?:USD|RMB|CNY|\$|¥|￥)\s?\d[\d,.]*(?:\s*(?:万|k|w|元|美金))?|\d[\d,.]*\s*(?:美金|元/件|元/套|万|含税))")
            .expect("valid amount regex")
    });
    let due_re = DUE_RE.get_or_init(|| {
        Regex::new(r"(今天|明天|后天|本周[一二三四五六日天]|下周[一二三四五六日天]|周[一二三四五六日天](?:前|下班前)?|\d{1,2}月\d{1,2}日|\d{1,2}:\d{2}前)")
            .expect("valid due regex")
    });

    let mut todos = Vec::new();
    for msg in messages {
        if msg.degradation != DegradationKind::None {
            continue;
        }
        let text = &msg.display_text;
        let amount_hint = amount_re.find(text).map(|m| m.as_str().trim().to_string());
        let due_hint = due_re.find(text).map(|m| m.as_str().trim().to_string());
        let mentioned_me = user_aliases.iter().any(|alias| !alias.is_empty() && text.contains(alias));
        let has_commitment = text.contains("我来")
            || text.contains("发你")
            || text.contains("发群里")
            || text.contains("确认")
            || text.contains("安排")
            || text.contains("提交")
            || text.contains("务必");

        let category = if mentioned_me {
            Some(TodoCategory::MentionMe)
        } else if amount_hint.is_some() {
            Some(TodoCategory::Quote)
        } else if due_hint.is_some() && has_commitment {
            Some(TodoCategory::Deadline)
        } else if due_hint.is_some() {
            Some(TodoCategory::Deadline)
        } else if has_commitment && text.chars().count() >= 10 {
            Some(TodoCategory::Commitment)
        } else {
            None
        };

        if let Some(cat) = category {
            todos.push(ActionTodo {
                todo_id: format!("todo-{}", msg.message_id),
                session_id: msg.session_id.clone(),
                session_title: msg.session_title.clone(),
                title: format!("{}：{}", msg.sender_name, truncate_chars(text, 52)),
                category: cat,
                due_hint,
                amount_hint,
                owner_name: msg.sender_name.clone(),
                completed: false,
                source_message_id: msg.message_id.clone(),
                source_excerpt: text.clone(),
                pushed_targets: Vec::new(),
                created_at: msg.timestamp,
            });
        }
    }
    todos
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        text.to_string()
    } else {
        let prefix: String = text.chars().take(max_chars).collect();
        format!("{}…", prefix)
    }
}
