use crate::error::Result;
use crate::storage::HybridStore;
use serde_json::{json, Value};

/// ADR-004 标准化只读 MCP Server 五大核心工具描述（与 wechat-decrypt 只读契约完全对齐）。
pub fn mcp_tools_manifest() -> Value {
    json!({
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
            }
        ]
    })
}

/// 处理单条 JSON-RPC 2.0 MCP 请求（绝对只读，不暴露任何写微信或逆向接口）。
pub fn handle_mcp_jsonrpc(store: &HybridStore, request: &Value) -> Value {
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
                    "name": "weslack-readonly-mcp",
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
            "result": mcp_tools_manifest()
        }),
        "tools/call" => {
            let tool_name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            match dispatch_mcp_tool(store, tool_name, &args) {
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

fn dispatch_mcp_tool(store: &HybridStore, tool_name: &str, args: &Value) -> Result<Value> {
    // 外部只读 MCP 通道全域强制执行家人与至亲（FamilyInner）硬隐私锁
    let family_sids: std::collections::HashSet<String> = store
        .list_sessions()?
        .into_iter()
        .filter(|s| s.circle == crate::models::CircleTier::FamilyInner)
        .map(|s| s.session_id)
        .collect();
    match tool_name {
        "get_recent_sessions" => {
            let safe_sessions: Vec<_> = store
                .list_sessions()?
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
        "get_contacts" => Ok(serde_json::to_value(store.list_contacts()?).unwrap_or_default()),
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
        other => Err(crate::error::WeSlackError::InvalidInput(format!(
            "未知只读 MCP 工具: {}",
            other
        ))),
    }
}
