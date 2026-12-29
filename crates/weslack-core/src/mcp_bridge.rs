use crate::error::Result;
use crate::storage::HybridStore;
use serde_json::{json, Value};

/// 判断当前 MCP 会话是否由本机主理人主分身进程发起（`WESLACK_MCP_OWNER_SESSION=1`）。
/// 外部第三方 MCP 客户端默认不携带该标记，严格限制为 19 个只读工具。
pub fn is_owner_write_session_enabled() -> bool {
    std::env::var("WESLACK_MCP_OWNER_SESSION")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

/// ADR-004 标准化 MCP 工具清单：默认 19 个只读工具；主理人分身会话额外解锁 6 个可撤销自管理写入工具（绝不写微信、绝不改 SOUL.md）。
pub fn mcp_tools_manifest() -> Value {
    mcp_tools_manifest_for_mode(is_owner_write_session_enabled())
}

pub fn mcp_tools_manifest_for_mode(owner_write_enabled: bool) -> Value {
    let mut manifest = json!({
        "tools": [
            {
                "name": "get_recent_sessions",
                "description": "只读列出本地登记的会话列表、白名单状态与最近活跃时间",
                "inputSchema": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }
            },
            {
                "name": "get_chat_history",
                "description": "只读读取已授权白名单会话最近 N 条消息历史（按时间正序返回，含优雅降级标记）",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "session_id": { "type": "string" },
                        "limit": { "type": "integer", "default": 50 }
                    },
                    "required": ["session_id"]
                }
            },
            {
                "name": "search_messages",
                "description": "在本地单文件 SQLite 混合索引（Jieba FTS5 + 向量 RRF）中检索消息",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string" },
                        "session_id": { "type": "string" },
                        "top_k": { "type": "integer", "default": 10 }
                    },
                    "required": ["query"]
                }
            },
            {
                "name": "get_contacts",
                "description": "只读获取本地客情联系人名录与角色提示",
                "inputSchema": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }
            },
            {
                "name": "get_new_messages",
                "description": "按时间戳增量拉取已授权白名单会话的新消息",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "since_ts": { "type": "integer", "default": 0 },
                        "limit": { "type": "integer", "default": 50 }
                    }
                }
            },
            {
                "name": "get_memory_profiles",
                "description": "只读检索本地沉淀的人物与事项长期记忆档案（默认启用家人隐私硬锁，不返回家人私密档案）",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "kind": { "type": "string", "enum": ["person", "matter"] },
                        "query": { "type": "string" },
                        "limit": { "type": "integer", "default": 20 }
                    }
                }
            },
            {
                "name": "investigate_brief",
                "description": "只读执行有界多轮证据推理简报（强制启用家人隐私硬锁，绝不读取家人会话）",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string" },
                        "max_rounds": { "type": "integer", "default": 3 }
                    },
                    "required": ["query"]
                }
            },
            {
                "name": "get_graph_neighbors",
                "description": "只读查询本地知识图谱 1-2 跳邻域节点与边（强制启用家人与私聊隐私硬锁）",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "node_id": { "type": "string" },
                        "query": { "type": "string" },
                        "kinds": { "type": "array", "items": { "type": "string" } },
                        "hops": { "type": "integer", "default": 1 },
                        "limit": { "type": "integer", "default": 40 }
                    }
                }
            },
            {
                "name": "get_entity_journey",
                "description": "只读获取指定人物或事项的统一时间线与停滞信号（强制启用家人隐私硬锁）",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "memory_id": { "type": "string" },
                        "session_id": { "type": "string" },
                        "query": { "type": "string" }
                    }
                }
            },
            {
                "name": "compare_activity_periods",
                "description": "只读按本地日历对比两个周期的微信与分身活动指标（零基线诚实返回 null，强制启用家人隐私硬锁）",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string" }
                    },
                    "required": ["query"]
                }
            },
            {
                "name": "list_proactive_feed",
                "description": "只读列出主分身待拍板流与主动提醒事项（强制启用家人隐私硬锁，不返回家人私密事项）",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "limit": { "type": "integer", "default": 30 },
                        "include_resolved": { "type": "boolean", "default": false }
                    }
                }
            },
            {
                "name": "list_agent_tasks",
                "description": "只读列出本机智能体任务队列与执行结果（强制启用家人隐私硬锁）",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "limit": { "type": "integer", "default": 30 },
                        "status": { "type": "string" }
                    }
                }
            },
            {
                "name": "list_commitments",
                "description": "只读列出双向长期约定与承诺（我答应的 owner / 等对方回的 counterparty，强制启用家人隐私硬锁）",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "scope_id": { "type": "string" },
                        "status": { "type": "string", "default": "active" },
                        "waiting_on": { "type": "string", "enum": ["owner", "counterparty"] }
                    }
                }
            },
            {
                "name": "get_agenda_availability",
                "description": "只读查询指定日期的本地日程可用空档与时间冲突（零外部依赖，强制启用家人隐私硬锁）",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "date": { "type": "string", "description": "YYYY-MM-DD，默认当天" },
                        "duration_minutes": { "type": "integer", "default": 30 },
                        "work_start": { "type": "string", "default": "09:00" },
                        "work_end": { "type": "string", "default": "19:00" },
                        "tz_offset_secs": { "type": "integer" }
                    }
                }
            },
            {
                "name": "get_owner_style_profile",
                "description": "只读获取主理人真实微信表达语感特征与分身人设口径（已脱敏，不含任何私密内容）",
                "inputSchema": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }
            },
            {
                "name": "draft_followup_reply",
                "description": "严格只读依据约定、记忆与近期消息为指定白名单非家人会话生成人话跟进草稿（可选暂存至本地 session_drafts，绝不写入微信）",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "session_id": { "type": "string" },
                        "save": { "type": "boolean", "default": false }
                    },
                    "required": ["session_id"]
                }
            },
            {
                "name": "search_materials_and_moments",
                "description": "只读检索随手资料库（含微信收藏）、联系人朋友圈动态及已提取微信文件正文（强制启用家人隐私硬锁）",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "default": "" },
                        "limit": { "type": "integer", "default": 20 }
                    }
                }
            },
            {
                "name": "list_local_skills",
                "description": "只读发现或按意图匹配本机已安装的 SKILL.md 技能清单",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string" },
                        "limit": { "type": "integer", "default": 10 }
                    }
                }
            },
            {
                "name": "save_staged_reply_draft",
                "description": "将拟好的建议回复暂存至 WeSlack 本地草稿箱（仅写本地 session_drafts，绝不写微信、不发消息，强制启用家人隐私硬锁）",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "session_id": { "type": "string" },
                        "draft_text": { "type": "string" }
                    },
                    "required": ["session_id", "draft_text"]
                }
            }
        ]
    });

    if owner_write_enabled {
        if let Some(tools) = manifest.get_mut("tools").and_then(|v| v.as_array_mut()) {
            tools.extend([
                json!({
                    "name": "brain_update_user",
                    "description": "仅主理人分身会话可用：更新活体大脑 USER.md 主理人画像与沟通偏好（绝不修改 SOUL.md，自动记录可一键撤销版本）",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "append_line": { "type": "string", "description": "推荐：追加一条新的主理人偏好或称呼习惯" },
                            "content": { "type": "string", "description": "可选：完整替换 USER.md 正文（受 2000 字硬预算保护）" },
                            "reason": { "type": "string", "default": "主分身对话自学习" }
                        }
                    }
                }),
                json!({
                    "name": "brain_update_rule",
                    "description": "仅主理人分身会话可用：更新活体大脑 RULES.md 收发与静音规矩（绝不修改 SOUL.md，可选静音非家人会话）",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "append_line": { "type": "string", "description": "推荐：追加一条收发或防打扰规矩" },
                            "content": { "type": "string", "description": "可选：完整替换 RULES.md 正文（受 3000 字硬预算保护）" },
                            "mute_session_id": { "type": "string", "description": "可选：同步静默指定非家人会话的跟进打扰" },
                            "reason": { "type": "string", "default": "主分身规矩更新" }
                        }
                    }
                }),
                json!({
                    "name": "brain_remember_fact",
                    "description": "仅主理人分身会话可用：向活体大脑 MEMORY.md 写入一条重要事实、决策或背景（自动标注溯源且绝不修改 SOUL.md）",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "fact": { "type": "string", "description": "要记住的精炼事实或决定" },
                            "owner_stated": { "type": "boolean", "default": false },
                            "reason": { "type": "string", "default": "主分身记住重要事实" }
                        },
                        "required": ["fact"]
                    }
                }),
                json!({
                    "name": "watcher_upsert",
                    "description": "仅主理人分身会话可用：创建或更新条件守望者/例行定时简报（写入本地 agent_watchers 与 ROUTINES.md，强制启用家人隐私硬锁）",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "watcher_id": { "type": "string" },
                            "title": { "type": "string" },
                            "kind": { "type": "string", "enum": ["no_reply_by", "keyword_watch", "cron_brief", "deadline_nudge"] },
                            "target_session_id": { "type": "string" },
                            "target_name": { "type": "string" },
                            "condition_text": { "type": "string" },
                            "schedule_expr": { "type": "string" },
                            "due_at_ts": { "type": "integer" },
                            "enabled": { "type": "boolean", "default": true }
                        },
                        "required": ["title"]
                    }
                }),
                json!({
                    "name": "commitment_mutate",
                    "description": "仅主理人分身会话可用：新增或关闭一条本地双向承诺/约定（绝不写微信，强制启用家人隐私硬锁）",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "action": { "type": "string", "enum": ["upsert", "close", "fulfill"], "default": "upsert" },
                            "commitment_id": { "type": "string" },
                            "scope_id": { "type": "string" },
                            "text": { "type": "string" },
                            "waiting_on": { "type": "string", "enum": ["owner", "counterparty"], "default": "owner" },
                            "due_at_ts": { "type": "integer" },
                            "close_reason": { "type": "string" }
                        },
                        "required": ["action"]
                    }
                }),
                json!({
                    "name": "skill_save_recipe",
                    "description": "仅主理人分身会话可用：将反复跑通的工作流固化为本地 SKILL.md 技能配方（写入 WeSlack 本地 skills 目录）",
                    "inputSchema": {
                        "type": "object",
                        "properties": {
                            "slug": { "type": "string" },
                            "title": { "type": "string" },
                            "instructions_md": { "type": "string" },
                            "triggers": { "type": "array", "items": { "type": "string" } }
                        },
                        "required": ["title", "instructions_md"]
                    }
                }),
            ]);
        }
    }

    manifest
}

/// 处理单条 JSON-RPC 2.0 MCP 请求（绝不暴露任何写微信或逆向接口；写自身大脑工具严格受 `WESLACK_MCP_OWNER_SESSION=1` 门禁保护）。
pub fn handle_mcp_jsonrpc(store: &HybridStore, request: &Value) -> Value {
    handle_mcp_jsonrpc_with_mode(store, request, is_owner_write_session_enabled())
}

pub fn handle_mcp_jsonrpc_with_mode(
    store: &HybridStore,
    request: &Value,
    owner_write_enabled: bool,
) -> Value {
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    let method = request.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let params = request.get("params").cloned().unwrap_or_else(|| json!({}));

    match method {
        "initialize" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": "2025-03-26",
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": if owner_write_enabled { "weslack-owner-agent-mcp" } else { "weslack-readonly-mcp" },
                    "version": env!("CARGO_PKG_VERSION")
                }
            }
        }),
        "notifications/initialized" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {}
        }),
        "tools/list" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": mcp_tools_manifest_for_mode(owner_write_enabled)
        }),
        "tools/call" => {
            let tool_name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            match dispatch_mcp_tool(store, tool_name, &args, owner_write_enabled) {
                Ok(payload) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{
                            "type": "text",
                            "text": serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "{}".into())
                        }],
                        "isError": false
                    }
                }),
                Err(err) => {
                    let sh = err.to_self_healing();
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{
                                "type": "text",
                                "text": serde_json::to_string_pretty(&sh).unwrap_or_default()
                            }],
                            "isError": true
                        }
                    })
                }
            }
        }
        _ => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": -32601,
                "message": format!("Unsupported MCP method: {}", method)
            }
        }),
    }
}

fn dispatch_mcp_tool(
    store: &HybridStore,
    tool_name: &str,
    args: &Value,
    owner_write_enabled: bool,
) -> Result<Value> {
    // 外部只读 MCP 通道全域强制执行家人与至亲（FamilyInner）硬隐私锁
    let all_sessions = store.list_sessions()?;
    let family_sids: std::collections::HashSet<String> = all_sessions
        .iter()
        .filter(|s| s.circle == crate::models::CircleTier::FamilyInner)
        .map(|s| s.session_id.clone())
        .collect();
    let family_titles: std::collections::HashSet<String> = all_sessions
        .iter()
        .filter(|s| s.circle == crate::models::CircleTier::FamilyInner)
        .map(|s| s.title.trim().to_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    match tool_name {
        "get_recent_sessions" => {
            let safe_sessions: Vec<_> = all_sessions
                .into_iter()
                .filter(|s| s.circle != crate::models::CircleTier::FamilyInner)
                .collect();
            Ok(serde_json::to_value(safe_sessions).unwrap_or_default())
        }
        "get_chat_history" => {
            let sid = args.get("session_id").and_then(|v| v.as_str()).unwrap_or("");
            if family_sids.contains(sid) {
                return Err(crate::error::WeSlackError::InvalidInput(
                    "家人与至亲会话启用本机硬隐私锁，禁止外部 MCP 读取".to_string(),
                ));
            }
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
            Ok(serde_json::to_value(store.get_recent_session_messages(sid, limit)?).unwrap_or_default())
        }
        "search_messages" => {
            let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
            let sid = args.get("session_id").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
            if sid.map(|id| family_sids.contains(id)).unwrap_or(false) {
                return Err(crate::error::WeSlackError::InvalidInput(
                    "家人与至亲会话启用本机硬隐私锁，禁止外部 MCP 检索".to_string(),
                ));
            }
            let top_k = args.get("top_k").and_then(|v| v.as_u64()).unwrap_or(10) as usize;
            let mut result = store.hybrid_search(query, sid, top_k.saturating_mul(2).max(10))?;
            result
                .hits
                .retain(|h| !family_sids.contains(&h.message.session_id));
            result.hits.truncate(top_k);
            Ok(serde_json::to_value(result).unwrap_or_default())
        }
        "get_contacts" => {
            let safe_contacts: Vec<_> = store
                .list_contacts()?
                .into_iter()
                .filter(|c| {
                    let id_blocked = family_sids.contains(&c.contact_id);
                    let name_blocked = family_titles.contains(&c.display_name.trim().to_lowercase());
                    !id_blocked && !name_blocked
                })
                .collect();
            Ok(serde_json::to_value(safe_contacts).unwrap_or_default())
        }
        "get_new_messages" => {
            let since_ts = args.get("since_ts").and_then(|v| v.as_i64()).unwrap_or(0);
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
            let safe_msgs: Vec<_> = store
                .get_new_messages(since_ts, limit.saturating_mul(2).max(50))?
                .into_iter()
                .filter(|m| !family_sids.contains(&m.session_id))
                .take(limit)
                .collect();
            Ok(serde_json::to_value(safe_msgs).unwrap_or_default())
        }
        "get_memory_profiles" => {
            let kind = args
                .get("kind")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(crate::models::MemoryEntityKind::parse);
            let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(20) as usize;
            // 外部 MCP 强制启用家人硬隐私锁（include_family = false）
            Ok(serde_json::to_value(store.list_memory_profiles(kind, query, false, limit)?)
                .unwrap_or_default())
        }
        "investigate_brief" => {
            let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("").trim();
            if query.is_empty() {
                return Err(crate::error::WeSlackError::InvalidInput("query 不能为空".to_string()));
            }
            let max_rounds = args
                .get("max_rounds")
                .and_then(|v| v.as_u64())
                .map(|n| n.clamp(1, 3) as u8);
            // 外部 MCP 硬锁 include_family = false
            let report = crate::intel_reasoner::investigate_query(
                store,
                store.raw_conn(),
                query,
                None,
                max_rounds,
                false,
            )?;
            Ok(serde_json::to_value(report).unwrap_or_default())
        }
        "get_graph_neighbors" => {
            let node_id = args.get("node_id").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty());
            let query = args.get("query").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty());
            let kinds: Vec<String> = args
                .get("kinds")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let hops = args.get("hops").and_then(|v| v.as_u64()).unwrap_or(1).clamp(1, 2) as u8;
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(40).clamp(1, 200) as usize;
            let has_nodes: i64 = store
                .raw_conn()
                .query_row("SELECT COUNT(*) FROM kg_nodes", [], |r| r.get(0))
                .unwrap_or(0);
            if has_nodes == 0 {
                let _ = crate::intel_graph::sync_knowledge_graph(
                    store.raw_conn(),
                    chrono::Utc::now().timestamp(),
                );
            }
            // 外部 MCP 硬锁 include_family = false, allow_one_to_one = false
            let res = crate::intel_graph::graph_neighbors(
                store.raw_conn(),
                node_id,
                query,
                &kinds,
                hops,
                false,
                false,
                limit,
            )?;
            Ok(serde_json::to_value(res).unwrap_or_default())
        }
        "get_entity_journey" => {
            let memory_id = args.get("memory_id").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty());
            let session_id = args.get("session_id").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty());
            let query = args.get("query").and_then(|v| v.as_str()).filter(|s| !s.trim().is_empty());
            if let Some(sid) = session_id {
                if family_sids.contains(sid) {
                    return Err(crate::error::WeSlackError::InvalidInput(
                        "家人与至亲会话启用本机硬隐私锁，禁止外部 MCP 读取时间线".to_string(),
                    ));
                }
            }
            // 外部 MCP 硬锁 include_family = false
            let report = crate::intel_reasoner::build_entity_journey(
                store.raw_conn(),
                memory_id,
                session_id,
                query,
                false,
            )?;
            Ok(serde_json::to_value(report).unwrap_or_default())
        }
        "compare_activity_periods" => {
            let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("").trim();
            if query.is_empty() {
                return Err(crate::error::WeSlackError::InvalidInput("query 不能为空".to_string()));
            }
            // 外部 MCP 硬锁 include_family = false
            crate::intel_reasoner::compare_activity_periods_sql(
                store.raw_conn(),
                query,
                chrono::Utc::now().timestamp(),
                false,
            )
        }
        "list_proactive_feed" => {
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(30).clamp(1, 100) as usize;
            let include_resolved = args
                .get("include_resolved")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let items: Vec<_> = store
                .list_proactive_items(None, include_resolved, limit.saturating_mul(2).max(40))?
                .into_iter()
                .filter(|it| {
                    it.circle != crate::models::CircleTier::FamilyInner
                        && !family_sids.contains(&it.session_id)
                })
                .take(limit)
                .collect();
            Ok(serde_json::to_value(items).unwrap_or_default())
        }
        "list_agent_tasks" => {
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(30).clamp(1, 100) as usize;
            let status_filter = args
                .get("status")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let tasks: Vec<_> = store
                .list_agent_tasks(limit.saturating_mul(2).max(40))?
                .into_iter()
                .filter(|t| !family_sids.contains(&t.source_session_id))
                .filter(|t| status_filter.map(|st| t.status == st).unwrap_or(true))
                .take(limit)
                .collect();
            Ok(serde_json::to_value(tasks).unwrap_or_default())
        }
        "list_commitments" => {
            let scope_id = args
                .get("scope_id")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty());
            if scope_id.map(|id| family_sids.contains(id)).unwrap_or(false) {
                return Err(crate::error::WeSlackError::InvalidInput(
                    "家人与至亲会话启用本机硬隐私锁，禁止外部 MCP 读取约定".to_string(),
                ));
            }
            let status = args
                .get("status")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .or(Some("active"));
            let waiting_on = args
                .get("waiting_on")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let mut list = crate::ops_engine::list_commitments(
                store.raw_conn(),
                None,
                scope_id,
                status,
                false,
            )?;
            if let Some(w) = waiting_on {
                list.retain(|c| c.waiting_on.eq_ignore_ascii_case(w));
            }
            Ok(serde_json::to_value(list).unwrap_or_default())
        }
        "get_agenda_availability" => {
            let today_str = chrono::Local::now().format("%Y-%m-%d").to_string();
            let date_str = args
                .get("date")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&today_str);
            let duration_minutes = args
                .get("duration_minutes")
                .and_then(|v| v.as_i64())
                .unwrap_or(30)
                .clamp(10, 480);
            let work_start = args
                .get("work_start")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("09:00");
            let work_end = args
                .get("work_end")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("19:00");
            let tz_offset = args
                .get("tz_offset_secs")
                .and_then(|v| v.as_i64())
                .map(|v| v as i32);
            let slots = crate::ops_engine::query_agenda_availability(
                store.raw_conn(),
                date_str,
                duration_minutes,
                work_start,
                work_end,
                tz_offset,
            )?;
            Ok(json!({
                "date": date_str,
                "duration_minutes": duration_minutes,
                "free_slots": slots
            }))
        }
        "get_owner_style_profile" => {
            let voice = crate::personal_brain::learn_owner_voice_profile(store);
            let persona = store.load_agent_persona().ok();
            let redacted_samples: Vec<String> = voice
                .sample_utterances
                .iter()
                .take(8)
                .map(|s| crate::security::redact_sensitive_for_llm(s))
                .collect();
            Ok(json!({
                "detected_owner_name": voice.detected_owner_name,
                "sample_count": voice.sample_count,
                "avg_chars": voice.avg_chars,
                "uses_space_clauses": voice.uses_space_clauses,
                "style_summary": voice.style_summary,
                "sample_utterances": redacted_samples,
                "persona": persona,
                "directive": voice.prompt_directive()
            }))
        }
        "draft_followup_reply" => {
            let sid = args.get("session_id").and_then(|v| v.as_str()).unwrap_or("").trim();
            if sid.is_empty() {
                return Err(crate::error::WeSlackError::InvalidInput("session_id 不能为空".to_string()));
            }
            if family_sids.contains(sid) {
                return Err(crate::error::WeSlackError::InvalidInput(
                    "家人与至亲会话启用本机硬隐私锁，禁止外部 MCP 拟复".to_string(),
                ));
            }
            let save = args.get("save").and_then(|v| v.as_bool()).unwrap_or(false);
            let voice = crate::personal_brain::learn_owner_voice_profile(store);
            let now_ts = chrono::Utc::now().timestamp();
            let (draft, sources, source_kind) = crate::ops_engine::generate_followup_draft(
                store.raw_conn(),
                sid,
                voice.uses_space_clauses,
                save,
                now_ts,
            )?;
            Ok(json!({
                "session_id": sid,
                "draft_text": draft,
                "sources": sources,
                "source_kind": source_kind,
                "saved_to_local_drafts": save
            }))
        }
        "search_materials_and_moments" => {
            let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("").trim();
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(20).clamp(1, 50) as usize;
            let materials = store.list_materials(query, limit)?;
            let moments: Vec<_> = store
                .list_contact_moments(None, limit.saturating_mul(2).max(20))?
                .into_iter()
                .filter(|m| {
                    m.circle != crate::models::CircleTier::FamilyInner
                        && !family_sids.contains(&m.contact_id)
                })
                .filter(|m| {
                    query.is_empty()
                        || m.content.to_lowercase().contains(&query.to_lowercase())
                        || m.contact_name.to_lowercase().contains(&query.to_lowercase())
                })
                .take(limit)
                .collect();
            let attachments = crate::vault_adapter::search_attachment_texts(
                store.raw_conn(),
                query,
                false,
                limit,
            )
            .unwrap_or_default();
            Ok(json!({
                "materials": materials,
                "moments": moments,
                "attachments": attachments
            }))
        }
        "list_local_skills" => {
            let query = args
                .get("query")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(10).clamp(1, 30) as usize;
            let skills = match query {
                Some(q) => crate::skills_registry::match_skills_for_text(q, limit.min(5)),
                None => crate::skills_registry::discover_local_skills()
                    .into_iter()
                    .take(limit)
                    .collect(),
            };
            Ok(serde_json::to_value(skills).unwrap_or_default())
        }
        "save_staged_reply_draft" => {
            let sid = args.get("session_id").and_then(|v| v.as_str()).unwrap_or("").trim();
            let draft_raw = args.get("draft_text").and_then(|v| v.as_str()).unwrap_or("").trim();
            if sid.is_empty() || draft_raw.is_empty() {
                return Err(crate::error::WeSlackError::InvalidInput(
                    "session_id 与 draft_text 均不能为空".to_string(),
                ));
            }
            if family_sids.contains(sid) {
                return Err(crate::error::WeSlackError::InvalidInput(
                    "家人与至亲会话启用本机硬隐私锁，禁止外部 MCP 暂存草稿".to_string(),
                ));
            }
            let session = store
                .get_session(sid)?
                .ok_or_else(|| crate::error::WeSlackError::SessionNotWhitelisted(sid.to_string()))?;
            if !session.whitelisted || session.blacklisted {
                return Err(crate::error::WeSlackError::SessionNotWhitelisted(sid.to_string()));
            }
            let voice = crate::personal_brain::learn_owner_voice_profile(store);
            let clean_draft =
                crate::ops_engine::humanize_reply_draft(draft_raw, voice.uses_space_clauses);
            let now_ts = chrono::Utc::now().timestamp();
            let rec = crate::ops_engine::save_session_draft(
                store.raw_conn(),
                sid,
                &clean_draft,
                "mcp_staged",
                now_ts,
            )?;
            let _ = crate::ops_engine::append_audit_event(
                store.raw_conn(),
                now_ts,
                "mcp_agent",
                "stage_reply_draft",
                "session",
                sid,
                "{}",
                &json!({ "chars": clean_draft.chars().count() }).to_string(),
                "{}",
                false,
            );
            Ok(json!({
                "saved": true,
                "draft": rec,
                "note": "仅暂存于 WeSlack 本地草稿箱，绝未发送至微信"
            }))
        }
        "brain_update_user" | "brain_update_rule" | "brain_remember_fact" => {
            if !owner_write_enabled {
                return Err(crate::error::WeSlackError::InvalidInput(
                    "该自管理写入工具仅限本机主理人分身会话调用（需 WESLACK_MCP_OWNER_SESSION=1），外部只读 MCP 无权写入".to_string(),
                ));
            }
            if args
                .get("file_key")
                .and_then(|v| v.as_str())
                .map(|k| k.trim().eq_ignore_ascii_case("soul"))
                .unwrap_or(false)
            {
                return Err(crate::error::WeSlackError::InvalidInput(
                    "SOUL.md 为不可篡改信任底线，严禁任何 MCP 工具修改".to_string(),
                ));
            }
            let now_ts = chrono::Utc::now().timestamp();
            crate::living_brain::ensure_living_brain_bootstrapped(store, now_ts)?;
            let dir = crate::living_brain::resolve_brain_dir(store);
            let (file_key, filename, section_header, budget, default_reason) = match tool_name {
                "brain_update_user" => (
                    "user",
                    "USER.md",
                    "## 沟通风格与偏好",
                    crate::living_brain::USER_CHAR_BUDGET,
                    "主分身更新主理人偏好",
                ),
                "brain_update_rule" => (
                    "rules",
                    "RULES.md",
                    "## 特别规矩",
                    crate::living_brain::RULES_CHAR_BUDGET,
                    "主分身更新收发规矩",
                ),
                _ => (
                    "memory",
                    "MEMORY.md",
                    "## 重要事实与决定",
                    crate::living_brain::MEMORY_CHAR_BUDGET,
                    "主分身记住重要事实",
                ),
            };
            let reason = args
                .get("reason")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(default_reason);

            let updated_content = if let Some(full) = args
                .get("content")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
            {
                full.to_string()
            } else {
                let raw_line = if tool_name == "brain_remember_fact" {
                    args.get("fact").and_then(|v| v.as_str()).unwrap_or("").trim()
                } else {
                    args.get("append_line")
                        .and_then(|v| v.as_str())
                        .or_else(|| args.get("fact").and_then(|v| v.as_str()))
                        .unwrap_or("")
                        .trim()
                };
                if raw_line.is_empty() {
                    return Err(crate::error::WeSlackError::InvalidInput(
                        "写入内容不能为空（请提供 append_line / fact / content）".to_string(),
                    ));
                }
                let tag = if args
                    .get("owner_stated")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false)
                {
                    crate::living_brain::OWNER_PROVENANCE_TAG
                } else {
                    "[分身记住]"
                };
                let formatted_line = format!("- {tag} {raw_line}");
                let existing = std::fs::read_to_string(dir.join(filename)).unwrap_or_default();
                append_brain_line_within_budget(&existing, section_header, &formatted_line, budget)
            };

            if tool_name == "brain_update_rule" {
                if let Some(mute_sid) = args
                    .get("mute_session_id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    if family_sids.contains(mute_sid) {
                        return Err(crate::error::WeSlackError::InvalidInput(
                            "家人与至亲会话启用本机硬隐私锁，禁止外部/MCP 静音修改".to_string(),
                        ));
                    }
                    let pause_until = now_ts.saturating_add(30 * 24 * 3600);
                    let _ = store.set_session_agent_pause(mute_sid, pause_until, "mcp_rule_muted");
                }
            }

            let receipt = crate::living_brain::save_living_brain_file(
                store,
                file_key,
                &updated_content,
                "mcp_owner_agent",
                reason,
                now_ts,
            )?;
            Ok(serde_json::to_value(receipt).unwrap_or_default())
        }
        "watcher_upsert" => {
            if !owner_write_enabled {
                return Err(crate::error::WeSlackError::InvalidInput(
                    "watcher_upsert 仅限本机主理人分身会话调用（需 WESLACK_MCP_OWNER_SESSION=1）".to_string(),
                ));
            }
            let input: crate::models::WatcherUpsertInput =
                serde_json::from_value(args.clone()).map_err(|err| {
                    crate::error::WeSlackError::InvalidInput(format!("守望者参数格式无效：{err}"))
                })?;
            if input
                .target_session_id
                .as_deref()
                .map(|sid| family_sids.contains(sid.trim()))
                .unwrap_or(false)
                || input
                    .target_name
                    .as_deref()
                    .map(|nm| family_titles.contains(&nm.trim().to_lowercase()))
                    .unwrap_or(false)
            {
                return Err(crate::error::WeSlackError::InvalidInput(
                    "家人与至亲会话启用本机硬隐私锁，禁止通过 MCP 建立盯梢守望者".to_string(),
                ));
            }
            let now_ts = chrono::Utc::now().timestamp();
            let (watcher, revision_id) =
                crate::living_brain::upsert_watcher(store, input, "mcp_owner_agent", now_ts)?;
            Ok(json!({
                "ok": true,
                "watcher": watcher,
                "revision_id": revision_id
            }))
        }
        "commitment_mutate" => {
            if !owner_write_enabled {
                return Err(crate::error::WeSlackError::InvalidInput(
                    "commitment_mutate 仅限本机主理人分身会话调用（需 WESLACK_MCP_OWNER_SESSION=1）".to_string(),
                ));
            }
            let now_ts = chrono::Utc::now().timestamp();
            let action = args
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("upsert")
                .trim()
                .to_ascii_lowercase();
            match action.as_str() {
                "close" | "fulfill" => {
                    let cid = args
                        .get("commitment_id")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| {
                            crate::error::WeSlackError::InvalidInput(
                                "关闭约定必须提供 commitment_id".to_string(),
                            )
                        })?;
                    let all = crate::ops_engine::list_commitments(
                        store.raw_conn(),
                        None,
                        None,
                        None,
                        true,
                    )?;
                    if let Some(found) = all.iter().find(|c| c.commitment_id == cid) {
                        if family_sids.contains(&found.scope_id)
                            || found.circle == crate::models::CircleTier::FamilyInner.as_str()
                        {
                            return Err(crate::error::WeSlackError::InvalidInput(
                                "家人与至亲约定启用本机硬隐私锁，禁止通过 MCP 修改".to_string(),
                            ));
                        }
                    }
                    let target_status = if action == "fulfill" {
                        "fulfilled"
                    } else {
                        "closed"
                    };
                    let reason = args
                        .get("close_reason")
                        .and_then(|v| v.as_str())
                        .unwrap_or("主分身对话确认完成");
                    let closed = crate::ops_engine::close_commitment(
                        store.raw_conn(),
                        cid,
                        target_status,
                        reason,
                        now_ts,
                    )?;
                    Ok(json!({ "ok": true, "commitment": closed }))
                }
                "upsert" => {
                    let scope_id = args
                        .get("scope_id")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| {
                            crate::error::WeSlackError::InvalidInput(
                                "新增约定必须提供 scope_id".to_string(),
                            )
                        })?;
                    if family_sids.contains(scope_id) {
                        return Err(crate::error::WeSlackError::InvalidInput(
                            "家人与至亲会话启用本机硬隐私锁，禁止通过 MCP 写入约定".to_string(),
                        ));
                    }
                    let text = args
                        .get("text")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| {
                            crate::error::WeSlackError::InvalidInput(
                                "新增约定必须提供 text".to_string(),
                            )
                        })?;
                    let circle = store
                        .get_session(scope_id)?
                        .map(|s| s.circle.as_str().to_string())
                        .unwrap_or_else(|| "customer_delivery".to_string());
                    let waiting_on = args
                        .get("waiting_on")
                        .and_then(|v| v.as_str())
                        .unwrap_or("owner")
                        .to_string();
                    let input = crate::ops_engine::CommitmentUpsertInput {
                        commitment_id: args
                            .get("commitment_id")
                            .and_then(|v| v.as_str())
                            .map(str::to_string),
                        scope_kind: "session".to_string(),
                        scope_id: scope_id.to_string(),
                        circle,
                        kind: "standing_rule".to_string(),
                        text: text.to_string(),
                        waiting_on,
                        source_msg_id: String::new(),
                        evidence_excerpt: String::new(),
                        due_at_ts: args.get("due_at_ts").and_then(|v| v.as_i64()),
                        author: "owner".to_string(),
                        pinned: false,
                    };
                    let res =
                        crate::ops_engine::upsert_commitment(store.raw_conn(), &input, now_ts)?;
                    Ok(serde_json::to_value(res).unwrap_or_default())
                }
                other => Err(crate::error::WeSlackError::InvalidInput(format!(
                    "commitment_mutate 不支持 action={other}"
                ))),
            }
        }
        "skill_save_recipe" => {
            if !owner_write_enabled {
                return Err(crate::error::WeSlackError::InvalidInput(
                    "skill_save_recipe 仅限本机主理人分身会话调用（需 WESLACK_MCP_OWNER_SESSION=1）".to_string(),
                ));
            }
            let title = args
                .get("title")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    crate::error::WeSlackError::InvalidInput("技能配方 title 不能为空".to_string())
                })?;
            let slug = args
                .get("slug")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("");
            let instructions_md = args
                .get("instructions_md")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    crate::error::WeSlackError::InvalidInput(
                        "技能配方 instructions_md 不能为空".to_string(),
                    )
                })?;
            let triggers: Vec<String> = args
                .get("triggers")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
                        .filter(|s| !s.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            let now_ts = chrono::Utc::now().timestamp();
            crate::living_brain::save_local_skill_recipe(
                store,
                slug,
                title,
                instructions_md,
                &triggers,
                now_ts,
            )
        }
        other => Err(crate::error::WeSlackError::InvalidInput(format!(
            "未知 MCP 工具: {}",
            other
        ))),
    }
}

fn append_brain_line_within_budget(
    existing: &str,
    section_header: &str,
    new_line: &str,
    budget: usize,
) -> String {
    let mut lines: Vec<String> = existing.lines().map(|l| l.to_string()).collect();
    let trimmed_new = new_line.trim();
    lines.retain(|l| l.trim() != trimmed_new);

    if let Some(pos) = lines.iter().position(|l| l.trim() == section_header) {
        lines.insert(pos + 1, trimmed_new.to_string());
    } else {
        if !lines.is_empty() && !lines.last().map(|l| l.trim().is_empty()).unwrap_or(true) {
            lines.push(String::new());
        }
        lines.push(section_header.to_string());
        lines.push(trimmed_new.to_string());
    }

    while lines.join("\n").chars().count() > budget {
        if let Some(drop_idx) = lines.iter().rposition(|l| {
            l.contains(crate::living_brain::LEARNED_PROVENANCE_TAG) && l.trim() != trimmed_new
        }) {
            lines.remove(drop_idx);
        } else if let Some(drop_idx) = lines.iter().rposition(|l| {
            l.starts_with("- ")
                && !l.contains(crate::living_brain::OWNER_PROVENANCE_TAG)
                && l.trim() != trimmed_new
        }) {
            lines.remove(drop_idx);
        } else {
            break;
        }
    }

    lines.join("\n")
}
