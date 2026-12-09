use std::path::PathBuf;
use std::sync::Mutex;

use serde_json::{json, Value};
use weslack_core::agent_acp::{acp_agents, chat_process_alive, send_chat_turn, spec_for};
use weslack_core::agent_chat::{create_agent_chat, resolve_wechat_attachment};
use weslack_core::models::RawChatMessage;
use weslack_core::storage::HybridStore;

/// 本文件多个用例改写进程级环境变量（微信目录 / ACP 配置），必须串行。
static ENV_LOCK: Mutex<()> = Mutex::new(());

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "weslack-acp-{}-{}",
        tag,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn msg(id: &str, sid: &str, title: &str, sender: &str, ts: i64, body: &str) -> RawChatMessage {
    RawChatMessage {
        message_id: id.to_string(),
        session_id: sid.to_string(),
        session_title: title.to_string(),
        sender_id: format!("u-{sender}"),
        sender_name: sender.to_string(),
        timestamp: ts,
        msg_type: "text".to_string(),
        content: body.to_string(),
        quoted_sender: None,
        quoted_preview: None,
        transcript: None,
        source_channel: "wechat_vault".to_string(),
    }
}

/// 配置里的自定义 ACP 执行器必须能覆盖内置项、也能新增项（对齐 Paseo/Alma 的 provider 注册）。
#[test]
fn acp_agents_merge_user_config_over_defaults() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("cfg");
    let cfg = dir.join("agents.json");
    std::fs::write(
        &cfg,
        json!({
            "agents": [
                { "id": "kimi", "label": "Kimi(自装)", "command": ["/bin/echo", "acp"] },
                { "id": "qwen", "label": "Qwen Code", "command": ["qwen", "--acp"] }
            ]
        })
        .to_string(),
    )
    .expect("write config");
    std::env::set_var("WESLACK_AGENTS_CONFIG", &cfg);

    let specs = acp_agents();
    std::env::remove_var("WESLACK_AGENTS_CONFIG");

    let kimi = specs.iter().find(|s| s.id == "kimi").expect("kimi 覆盖");
    assert_eq!(kimi.label, "Kimi(自装)");
    assert_eq!(
        kimi.command,
        vec!["/bin/echo".to_string(), "acp".to_string()]
    );
    assert!(specs.iter().any(|s| s.id == "qwen"), "应能新增执行器");
    assert!(spec_for("claude").is_some(), "内置执行器保留");
}

/// 附件解析要落到真实文件（复刻微信 docx 副本后缀 + 按月目录）。
#[test]
fn attachment_resolution_picks_latest_copy() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = temp_dir("attach");
    let month_old = root.join("2026-11");
    let month_new = root.join("2026-12");
    std::fs::create_dir_all(&month_old).expect("mkdir old");
    std::fs::create_dir_all(&month_new).expect("mkdir new");
    std::fs::write(
        month_old.join("媒体汇CLUB媒体发布系统框架合同.docx"),
        b"old",
    )
    .expect("old");
    std::thread::sleep(std::time::Duration::from_millis(20));
    let new_path = month_new.join("媒体汇CLUB媒体发布系统框架合同(3).docx");
    std::fs::write(&new_path, b"new").expect("new");

    std::env::set_var("WESLACK_WECHAT_FILES_DIR", &root);
    let resolved = resolve_wechat_attachment("媒体汇CLUB媒体发布系统框架合同.docx");
    std::env::remove_var("WESLACK_WECHAT_FILES_DIR");

    assert_eq!(resolved, Some(new_path));
}

/// 端到端：真实 ACP 子进程（用 JSON-RPC 替身模拟 ACP agent）跑一轮，正文与工具进度都落库。
#[test]
fn acp_turn_streams_updates_and_persists_without_real_model() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("turn");
    let db = dir.join("weslack.db");
    let fake = dir.join("fake-acp-agent.sh");

    // 替身 ACP agent：initialize / session/new / session/prompt，流式回两条 chunk + 一条工具调用。
    let script = r#"#!/bin/sh
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentCapabilities":{}}}\n' "$id" ;;
    *'"session/new"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"fake-session"}}\n' "$id" ;;
    *'"session/prompt"'*)
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"tool_call","title":"读取框架合同 docx"}}}\n'
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"合同结算条款为 "}}}}\n'
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"月结 60 天。"}}}}\n'
      printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id" ;;
  esac
done
"#;
    std::fs::write(&fake, script).expect("write fake agent");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    let cfg = dir.join("agents.json");
    std::fs::write(
        &cfg,
        json!({ "agents": [{ "id": "claude", "label": "替身 ACP", "command": [fake.to_string_lossy()] }] })
            .to_string(),
    )
    .expect("write cfg");
    std::env::set_var("WESLACK_AGENTS_CONFIG", &cfg);
    std::env::remove_var("WESLACK_WECHAT_FILES_DIR");

    {
        let mut store = HybridStore::open(&db).expect("open store");
        store
            .upsert_session("wxid_chen", "媒体汇CLUB发起人老陈", false, 2, true, false)
            .expect("session");
        store
            .ingest_raw_message(
                &msg(
                    "c-1",
                    "wxid_chen",
                    "媒体汇CLUB发起人老陈",
                    "老陈",
                    1_796_373_000,
                    "这个是范本，可以看下",
                ),
                None,
            )
            .expect("ingest");
    }
    let chat = create_agent_chat(&db, "", "wxid_chen", "", "claude").expect("chat");
    send_chat_turn(&db, &chat.chat_id, "审一下这份合同", None, None, &[]).expect("send");

    // 等 ACP 轮次落地
    let mut done = None;
    for _ in 0..400 {
        let store = HybridStore::open(&db).expect("open store");
        let turns = store.list_agent_turns(&chat.chat_id, 20).expect("turns");
        if let Some(t) = turns
            .iter()
            .rev()
            .find(|t| t.role == "agent" && t.status != "running")
        {
            done = Some(t.clone());
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    std::env::remove_var("WESLACK_AGENTS_CONFIG");
    let turn = done.expect("agent 轮次应结束");
    assert_eq!(turn.status, "done", "输出: {}", turn.content);
    assert!(
        turn.content.contains("月结 60 天"),
        "正文: {}",
        turn.content
    );
    assert!(
        turn.content.contains("读取框架合同 docx"),
        "工具进度: {}",
        turn.content
    );
    assert!(chat_process_alive(&chat.chat_id), "ACP 进程应常驻以便多轮");
}

/// 未知执行器必须显式失败，不能伪装成功。
#[test]
fn unknown_executor_is_rejected() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("unknown");
    let db = dir.join("weslack.db");
    let chat = {
        let store = HybridStore::open(&db).expect("open store");
        drop(store);
        create_agent_chat(&db, "通用", "", "", "claude").expect("chat")
    };
    let err = send_chat_turn(&db, &chat.chat_id, "你好", Some("nope"), None, &[])
        .expect_err("未知执行器应报错");
    let text = format!("{err}");
    assert!(
        text.contains("未知的 ACP 执行器") || text.contains("未安装"),
        "{text}"
    );
}

/// ACP 执行器列表必须带协议与可用性，供 UI 选择。
#[test]
fn acp_agent_list_reports_protocol_and_availability() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let list: Vec<Value> = weslack_core::agent_acp::acp_agent_list();
    assert!(!list.is_empty());
    for item in list {
        assert_eq!(item.get("protocol").and_then(|v| v.as_str()), Some("acp"));
        assert!(item.get("available").and_then(|v| v.as_bool()).is_some());
    }
}

/// 执行器必须默认接到统一模型供给（magpie），且可按执行器覆盖；env 合并不得丢掉默认项。
#[test]
fn executors_default_to_magpie_supply_and_can_be_overridden() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("supply");
    let cfg = dir.join("agents.json");
    std::env::set_var("WESLACK_MAGPIE_BASE_URL", "http://127.0.0.1:9999");
    std::fs::write(
        &cfg,
        json!({
            "agents": [
                { "id": "codex", "command": ["/bin/echo"], "env": { "OPENAI_BASE_URL": "http://10.0.0.1/v1" } }
            ]
        })
        .to_string(),
    )
    .expect("write cfg");
    std::env::set_var("WESLACK_AGENTS_CONFIG", &cfg);

    let list = weslack_core::agent_acp::acp_agent_list();
    std::env::remove_var("WESLACK_AGENTS_CONFIG");
    std::env::remove_var("WESLACK_MAGPIE_BASE_URL");

    let codex = list.iter().find(|e| e["id"] == "codex").expect("codex");
    assert_eq!(
        codex["supply"], "OPENAI_BASE_URL=http://10.0.0.1/v1",
        "用户 env 覆盖默认供给"
    );

    let claude = list.iter().find(|e| e["id"] == "claude").expect("claude");
    assert_eq!(
        claude["supply"], "ANTHROPIC_BASE_URL=http://127.0.0.1:9999",
        "默认走 magpie"
    );

    let kimi = list.iter().find(|e| e["id"] == "kimi").expect("kimi");
    assert!(
        kimi["supply"].as_str().unwrap_or("").starts_with("config.toml @"),
        "kimi 通过隔离 config.toml 接入: {}",
        kimi["supply"]
    );
}

/// 端到端：同一类别第二次权限请求，在用户选「本会话总是允许」后必须自动放行（不再挂起）。
#[test]
fn always_allow_auto_approves_same_category_next_time() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("always");
    let db = dir.join("weslack.db");
    let fake = dir.join("fake-perm-agent.sh");
    let state = dir.join("round");
    let script = r#"#!/bin/sh
state="__STATE__"
round=0
[ -f "$state" ] && round=$(cat "$state")
while IFS= read -r line; do
  id=$(printf '%s' "$line" | grep -o '"id":[0-9][0-9]*' | head -1 | cut -d: -f2)
  case "$line" in
    *'"initialize"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentCapabilities":{}}}\n' "$id" ;;
    *'"session/new"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"fake-perm","configOptions":[]}}\n' "$id" ;;
    *'"session/prompt"'*)
      round=$((round + 1)); printf '%s' "$round" > "$state"
      printf '{"jsonrpc":"2.0","id":900,"method":"session/request_permission","params":{"sessionId":"fake-perm","toolCall":{"kind":"execute","title":"Running: cat note.txt"},"options":[{"optionId":"allow_once","kind":"allow_once"},{"optionId":"reject_once","kind":"reject_once"}]}}\n'
      while IFS= read -r reply; do case "$reply" in *'"id":900'*) break ;; esac; done
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"ROUND-%s-DONE"}}}}\n' "$round"
      printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id" ;;
  esac
done
"#.replace("__STATE__", &state.to_string_lossy());
    std::fs::write(&fake, script).expect("write stub");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    let cfg = dir.join("agents.json");
    std::fs::write(
        &cfg,
        json!({ "agents": [{ "id": "claude", "label": "替身权限", "command": [fake.to_string_lossy()] }] })
            .to_string(),
    )
    .expect("cfg");
    std::env::set_var("WESLACK_AGENTS_CONFIG", &cfg);

    {
        let store = HybridStore::open(&db).expect("open store");
        drop(store);
    }
    let chat = create_agent_chat(&db, "始终允许", "", "", "claude").expect("chat");
    send_chat_turn(&db, &chat.chat_id, "第一轮", None, None, &[]).expect("send 1");

    // 等第一轮挂起在权限请求
    let mut pending_ok = false;
    for _ in 0..300 {
        let store = HybridStore::open(&db).expect("open store");
        let turns = store.list_agent_turns(&chat.chat_id, 20).expect("turns");
        if turns.iter().any(|t| t.status == "needs_permission") {
            pending_ok = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(pending_ok, "第一轮应停在权限请求");

    // 选「本会话总是允许」
    weslack_core::agent_acp::respond_permission(
        &chat.chat_id,
        weslack_core::agent_acp::PermissionDecision::AllowAlways,
    )
    .expect("respond always");
    assert_eq!(
        weslack_core::agent_acp::always_allowed_categories(&chat.chat_id),
        vec!["execute".to_string()],
        "类别应被记住"
    );

    // 第一轮收尾
    let mut round1_done = false;
    for _ in 0..300 {
        let store = HybridStore::open(&db).expect("open store");
        let turns = store.list_agent_turns(&chat.chat_id, 20).expect("turns");
        if turns.iter().any(|t| t.content.contains("ROUND-1-DONE")) {
            round1_done = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(round1_done, "第一轮应在授权后完成");

    // 第二轮：同类权限应自动放行，不再停在 needs_permission
    send_chat_turn(&db, &chat.chat_id, "第二轮", None, None, &[]).expect("send 2");
    let mut round2_done = false;
    let mut saw_pending_again = false;
    for _ in 0..400 {
        let store = HybridStore::open(&db).expect("open store");
        let turns = store.list_agent_turns(&chat.chat_id, 30).expect("turns");
        let agents: Vec<_> = turns.iter().filter(|t| t.role == "agent").collect();
        if let Some(last) = agents.last() {
            if last.status == "needs_permission" {
                saw_pending_again = true;
            }
            if last.content.contains("ROUND-2-DONE") && last.status != "running" {
                round2_done = true;
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    std::env::remove_var("WESLACK_AGENTS_CONFIG");
    assert!(round2_done, "第二轮应自动跑完");
    assert!(!saw_pending_again, "第二轮不应再要求人工确认");
}
