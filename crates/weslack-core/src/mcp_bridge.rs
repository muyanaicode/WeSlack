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
                "description": "只读读取已授权白名单会话的消息历史（含优雅降级标记）",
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
    match tool_name {
        "get_recent_sessions" => Ok(serde_json::to_value(store.list_sessions()?).unwrap_or_default()),
        "get_chat_history" => {
            let sid = args.get("session_id").and_then(|v| v.as_str()).unwrap_or("");
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
            Ok(serde_json::to_value(store.get_session_messages(sid, limit)?).unwrap_or_default())
        }
        "search_messages" => {
            let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
            let sid = args.get("session_id").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
            let top_k = args.get("top_k").and_then(|v| v.as_u64()).unwrap_or(10) as usize;
            Ok(serde_json::to_value(store.hybrid_search(query, sid, top_k)?).unwrap_or_default())
        }
        "get_contacts" => Ok(serde_json::to_value(store.list_contacts()?).unwrap_or_default()),
        "get_new_messages" => {
            let since_ts = args.get("since_ts").and_then(|v| v.as_i64()).unwrap_or(0);
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
            Ok(serde_json::to_value(store.get_new_messages(since_ts, limit)?).unwrap_or_default())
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
        other => Err(crate::error::WeSlackError::InvalidInput(format!(
            "未知只读 MCP 工具: {}",
            other
        ))),
    }
}
