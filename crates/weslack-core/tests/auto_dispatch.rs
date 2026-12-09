//! 交付圈层自动派单与单飞互斥集成测试：
//! 验证白名单且已绑定客户工作区的 `agt-burst-` 任务会自动拉起本机智能体执行并流转至 `needs_confirmation`，
//! 同时无关闲聊群任务保持 `proposed` 不被误自动派发。

use serde_json::json;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use weslack_core::agent_tasks::{
    auto_dispatch_bound_delivery_tasks, refresh_agent_tasks, scan_actionable_events_at,
};
use weslack_core::models::{CircleTier, RawChatMessage};
use weslack_core::storage::HybridStore;

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("weslack-autodispatch-{tag}-{nanos}"));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn msg(
    id: &str,
    session_id: &str,
    session_title: &str,
    sender_id: &str,
    sender_name: &str,
    ts: i64,
    msg_type: &str,
    content: &str,
) -> RawChatMessage {
    RawChatMessage {
        message_id: id.into(),
        session_id: session_id.into(),
        session_title: session_title.into(),
        sender_id: sender_id.into(),
        sender_name: sender_name.into(),
        timestamp: ts,
        msg_type: msg_type.into(),
        content: content.into(),
        quoted_sender: None,
        quoted_preview: None,
        transcript: None,
        source_channel: "wechat_vault".into(),
    }
}

#[test]
fn auto_dispatch_runs_bound_delivery_single_flight_and_reaches_needs_confirmation() {
    let _guard = ENV_LOCK.lock().expect("env lock");
    let root = temp_dir("single-flight");
    let db_path = root.join("weslack.db");
    let tenants = root.join("tenants");
    let client_ws = root.join("client-alpha");
    fs::create_dir_all(&tenants).expect("tenants");
    fs::create_dir_all(&client_ws).expect("ws");

    let bound_sid = "49216627779@chatroom";
    let bound_title = "迪凯光电交付测试群";
    fs::write(
        tenants.join("alpha.json"),
        serde_json::to_string_pretty(&json!({
            "key": "alpha",
            "brand": "迪凯光电",
            "paths": { "workspace": client_ws.to_string_lossy() },
            "wechat": { "groups": [{ "chat_id": bound_sid, "name": bound_title }] }
        }))
        .expect("tenant"),
    )
    .expect("write");

    let mock_claude = root.join("mock-claude.sh");
    fs::write(
        &mock_claude,
        "#!/bin/sh\nprintf '%s\\n' '{\"result\":\"已完成只读核查\\n【建议群回复】\\n胡总放心，解决方案 7 个下拉菜单保持不变。\\nNEEDS_CONFIRMATION: 请人工确认后发群。\"}'\n",
    )
    .expect("mock script");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&mock_claude, fs::Permissions::from_mode(0o755)).expect("chmod");
    }

    std::env::set_var("WESLACK_WORKSPACES_FILE", root.join("none.json"));
    std::env::set_var("WESLACK_TENANTS_DIR", &tenants);
    std::env::set_var("WESLACK_CLIENTS_REGISTRY", root.join("none-reg.json"));
    std::env::set_var("WESLACK_AGENT_CLAUDE_BIN", &mock_claude);

    let mut store = HybridStore::open(&db_path).expect("open");
    store
        .upsert_session(bound_sid, bound_title, true, 6, true, false)
        .expect("bound session");
    store
        .set_session_circle(bound_sid, CircleTier::CustomerDelivery, Some(false))
        .expect("bound circle");
    store
        .upsert_session("99999@chatroom", "无关闲聊群", true, 50, true, false)
        .expect("unbound session");

    let t0 = chrono::Utc::now().timestamp() - 200;
    store
        .ingest_raw_message(
            &msg(
                "m-bound-1",
                bound_sid,
                bound_title,
                "wx_hu",
                "胡升",
                t0,
                "text",
                "解决方案那里的划分影响网站前台的展示吗？",
            ),
            None,
        )
        .expect("bound msg");
    store
        .ingest_raw_message(
            &msg(
                "m-unbound-1",
                "99999@chatroom",
                "无关闲聊群",
                "wx_other",
                "张三",
                t0,
                "text",
                "麻烦确认一下合同什么时候续签",
            ),
            None,
        )
        .expect("unbound msg");

    let created = scan_actionable_events_at(&store, t0 + 180).expect("scan");
    assert!(created.iter().any(|t| t.source_session_id == bound_sid));
    drop(store);

    let dispatched = auto_dispatch_bound_delivery_tasks(&db_path).expect("auto dispatch");
    assert_eq!(dispatched.len(), 1, "only bound customer delivery task should auto-dispatch");
    assert_eq!(dispatched[0].source_session_id, bound_sid);
    assert_eq!(dispatched[0].status, "running");

    let mut settled = false;
    for _ in 0..50 {
        refresh_agent_tasks(&db_path).expect("refresh");
        let check_store = HybridStore::open(&db_path).expect("reopen");
        let t = check_store
            .get_agent_task(&dispatched[0].task_id)
            .expect("get")
            .expect("exists");
        if t.status == "needs_confirmation" {
            assert!(t.result.contains("【建议群回复】"));
            assert!(t.result.contains("NEEDS_CONFIRMATION:"));
            settled = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(settled, "expected auto-dispatched task to reach needs_confirmation");

    let final_store = HybridStore::open(&db_path).expect("final open");
    let unbound_tasks: Vec<_> = final_store
        .list_agent_tasks(20)
        .expect("list")
        .into_iter()
        .filter(|t| t.source_session_id == "99999@chatroom")
        .collect();
    assert!(unbound_tasks.iter().all(|t| t.status == "proposed"));

    std::env::remove_var("WESLACK_WORKSPACES_FILE");
    std::env::remove_var("WESLACK_TENANTS_DIR");
    std::env::remove_var("WESLACK_CLIENTS_REGISTRY");
    std::env::remove_var("WESLACK_AGENT_CLAUDE_BIN");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn task_supply_env_defaults_to_native_without_magpie_opt_in() {
    let _guard = ENV_LOCK.lock().expect("env lock");
    let root = temp_dir("native-supply");
    std::env::remove_var("WESLACK_AGENT_CLAUDE_BIN");
    std::env::remove_var("WESLACK_TASK_USE_MAGPIE");
    std::env::set_var("WESLACK_AGENTS_CONFIG", root.join("missing-agents.json"));

    let env = weslack_core::agent_acp::task_supply_env("claude");
    assert!(
        !env.iter().any(|(k, _)| k == "ANTHROPIC_BASE_URL"),
        "default task_supply_env must not hijack native claude with ANTHROPIC_BASE_URL: {env:?}"
    );
    assert!(
        !env.iter().any(|(k, v)| k == "ANTHROPIC_MODEL" && v.contains("auto/deepseek")),
        "default task_supply_env must not force auto/deepseek model: {env:?}"
    );

    std::env::remove_var("WESLACK_AGENTS_CONFIG");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn bound_file_attachment_is_staged_to_workspace_inbox_and_prompt() {
    let _guard = ENV_LOCK.lock().expect("env lock");
    let root = temp_dir("file-stage");
    let db_path = root.join("weslack.db");
    let tenants = root.join("tenants");
    let client_ws = root.join("client-beta");
    let wechat_files = root.join("wechat-files");
    fs::create_dir_all(&tenants).expect("tenants");
    fs::create_dir_all(&client_ws).expect("ws");
    fs::create_dir_all(&wechat_files).expect("wechat files");

    let src_rar = wechat_files.join("中文版-5篇.rar");
    fs::write(&src_rar, b"FAKE-RAR-PAYLOAD-12345").expect("write rar");

    let bound_sid = "49216627779@chatroom";
    let bound_title = "迪凯光电交付测试群";
    fs::write(
        tenants.join("beta.json"),
        serde_json::to_string_pretty(&json!({
            "key": "beta",
            "brand": "迪凯光电",
            "paths": { "workspace": client_ws.to_string_lossy() },
            "wechat": { "groups": [{ "chat_id": bound_sid, "name": bound_title }] }
        }))
        .expect("tenant"),
    )
    .expect("write");

    let mock_claude = root.join("mock-claude.sh");
    fs::write(
        &mock_claude,
        "#!/bin/sh\nprintf '%s\\n' '{\"result\":\"已处理附件\\nNEEDS_CONFIRMATION: 确认发群。\"}'\n",
    )
    .expect("mock");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&mock_claude, fs::Permissions::from_mode(0o755)).expect("chmod");
    }

    std::env::set_var("WESLACK_WORKSPACES_FILE", root.join("none.json"));
    std::env::set_var("WESLACK_TENANTS_DIR", &tenants);
    std::env::set_var("WESLACK_CLIENTS_REGISTRY", root.join("none-reg.json"));
    std::env::set_var("WESLACK_WECHAT_FILES_DIR", &wechat_files);
    std::env::set_var("WESLACK_AGENT_CLAUDE_BIN", &mock_claude);

    let mut store = HybridStore::open(&db_path).expect("open");
    store
        .upsert_session(bound_sid, bound_title, true, 6, true, false)
        .expect("session");
    store
        .set_session_circle(bound_sid, CircleTier::CustomerDelivery, Some(false))
        .expect("circle");

    let t0 = chrono::Utc::now().timestamp() - 200;
    store
        .ingest_raw_message(
            &msg(
                "m-file-1",
                bound_sid,
                bound_title,
                "wx_client",
                "迪凯光电-红外测温",
                t0,
                "link_or_file",
                &format!("[文件] 中文版-5篇.rar {}", src_rar.display()),
            ),
            None,
        )
        .expect("file msg");
    // 模拟老板 10 秒后礼貌回复「好的」，绝不能吞掉客户发回的文件任务
    store
        .ingest_raw_message(
            &msg(
                "m-owner-ack",
                bound_sid,
                bound_title,
                "fendou121",
                "沐言AI",
                t0 + 10,
                "text",
                "好的",
            ),
            None,
        )
        .expect("owner ack");

    let created = scan_actionable_events_at(&store, t0 + 180).expect("scan");
    let task = created
        .iter()
        .find(|t| t.source_session_id == bound_sid)
        .expect("created task");
    assert!(
        task.trigger_text.contains("[附件已归档到工作区:"),
        "trigger_text should record staged inbox path: {}",
        task.trigger_text
    );

    let inbox_entries: Vec<PathBuf> = fs::read_dir(client_ws.join("inbox"))
        .expect("inbox dir")
        .flatten()
        .map(|e| e.path().join("中文版-5篇.rar"))
        .filter(|p| p.is_file())
        .collect();
    assert_eq!(inbox_entries.len(), 1, "attachment must be copied into workspace inbox");
    assert_eq!(
        fs::read(&inbox_entries[0]).expect("read staged"),
        b"FAKE-RAR-PAYLOAD-12345"
    );

    drop(store);
    let dispatched = auto_dispatch_bound_delivery_tasks(&db_path).expect("dispatch");
    assert_eq!(dispatched.len(), 1);
    let prompt_txt = fs::read_to_string(
        root.join("agent-runs")
            .join(&dispatched[0].task_id)
            .join("prompt.txt"),
    )
    .expect("prompt");
    assert!(prompt_txt.contains("[附件已归档到工作区:"));
    assert!(prompt_txt.contains("bsdtar -xf"));

    std::env::remove_var("WESLACK_WORKSPACES_FILE");
    std::env::remove_var("WESLACK_TENANTS_DIR");
    std::env::remove_var("WESLACK_CLIENTS_REGISTRY");
    std::env::remove_var("WESLACK_WECHAT_FILES_DIR");
    std::env::remove_var("WESLACK_AGENT_CLAUDE_BIN");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn failed_task_emits_p0_proactive_alert_and_never_swallows_silently() {
    let _guard = ENV_LOCK.lock().expect("env lock");
    let root = temp_dir("fail-alert");
    let db_path = root.join("weslack.db");
    let tenants = root.join("tenants");
    let client_ws = root.join("client-gamma");
    fs::create_dir_all(&tenants).expect("tenants");
    fs::create_dir_all(&client_ws).expect("ws");

    let bound_sid = "49216627779@chatroom";
    let bound_title = "迪凯光电交付告警测试群";
    fs::write(
        tenants.join("gamma.json"),
        serde_json::to_string_pretty(&json!({
            "key": "gamma",
            "brand": "迪凯光电",
            "paths": { "workspace": client_ws.to_string_lossy() },
            "wechat": { "groups": [{ "chat_id": bound_sid, "name": bound_title }] }
        }))
        .expect("tenant"),
    )
    .expect("write");

    let mock_claude = root.join("mock-claude-fail.sh");
    fs::write(
        &mock_claude,
        "#!/bin/sh\necho 'Simulated execution failure' >&2\nexit 1\n",
    )
    .expect("mock fail");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&mock_claude, fs::Permissions::from_mode(0o755)).expect("chmod");
    }

    std::env::set_var("WESLACK_WORKSPACES_FILE", root.join("none.json"));
    std::env::set_var("WESLACK_TENANTS_DIR", &tenants);
    std::env::set_var("WESLACK_CLIENTS_REGISTRY", root.join("none-reg.json"));
    std::env::set_var("WESLACK_AGENT_CLAUDE_BIN", &mock_claude);

    let mut store = HybridStore::open(&db_path).expect("open");
    store
        .upsert_session(bound_sid, bound_title, true, 6, true, false)
        .expect("session");
    store
        .set_session_circle(bound_sid, CircleTier::CustomerDelivery, Some(false))
        .expect("circle");

    let t0 = chrono::Utc::now().timestamp() - 200;
    store
        .ingest_raw_message(
            &msg(
                "m-fail-1",
                bound_sid,
                bound_title,
                "wx_client",
                "迪凯光电",
                t0,
                "text",
                "英文的就麻烦你们再一起调一下",
            ),
            None,
        )
        .expect("msg");
    let created = scan_actionable_events_at(&store, t0 + 180).expect("scan");
    assert_eq!(created.len(), 1);
    drop(store);

    let dispatched = auto_dispatch_bound_delivery_tasks(&db_path).expect("dispatch");
    assert_eq!(dispatched.len(), 1);
    let task_id = dispatched[0].task_id.clone();

    let mut saw_failed = false;
    for _ in 0..50 {
        refresh_agent_tasks(&db_path).expect("refresh");
        let check_store = HybridStore::open(&db_path).expect("reopen");
        let t = check_store.get_agent_task(&task_id).expect("get").expect("exists");
        if t.status == "failed" {
            saw_failed = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(saw_failed, "task should transition to failed");

    let check_store = HybridStore::open(&db_path).expect("reopen2");
    let items = check_store
        .list_proactive_items(None, false, 50)
        .expect("proactive");
    let alert = items
        .iter()
        .find(|it| it.item_id == format!("pi-failed-{task_id}"))
        .expect("P0 proactive failure alert must be created");
    assert_eq!(alert.priority, weslack_core::models::ProactivePriority::P0Urgent);
    assert!(alert.title.contains("自动执行失败"));

    std::env::remove_var("WESLACK_WORKSPACES_FILE");
    std::env::remove_var("WESLACK_TENANTS_DIR");
    std::env::remove_var("WESLACK_CLIENTS_REGISTRY");
    std::env::remove_var("WESLACK_AGENT_CLAUDE_BIN");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn traversal_path_in_client_file_message_is_rejected() {
    let _guard = ENV_LOCK.lock().expect("env lock");
    let root = temp_dir("file-traversal");
    let db_path = root.join("weslack.db");
    let tenants = root.join("tenants");
    let client_ws = root.join("client-sec");
    let wechat_files = root.join("wechat-files");
    fs::create_dir_all(&tenants).expect("tenants");
    fs::create_dir_all(&client_ws).expect("ws");
    fs::create_dir_all(&wechat_files).expect("wechat files");

    let secret_outside = root.join("secret.txt");
    fs::write(&secret_outside, b"TOP-SECRET-OUTSIDE").expect("secret");
    let traversal_attempt = format!("{}/../secret.txt", wechat_files.display());

    let bound_sid = "49216627779@chatroom";
    let bound_title = "迪凯光电安全测试群";
    fs::write(
        tenants.join("sec.json"),
        serde_json::to_string_pretty(&json!({
            "key": "sec",
            "brand": "迪凯光电",
            "paths": { "workspace": client_ws.to_string_lossy() },
            "wechat": { "groups": [{ "chat_id": bound_sid, "name": bound_title }] }
        }))
        .expect("tenant"),
    )
    .expect("write");

    std::env::set_var("WESLACK_WORKSPACES_FILE", root.join("none.json"));
    std::env::set_var("WESLACK_TENANTS_DIR", &tenants);
    std::env::set_var("WESLACK_CLIENTS_REGISTRY", root.join("none-reg.json"));
    std::env::set_var("WESLACK_WECHAT_FILES_DIR", &wechat_files);

    let mut store = HybridStore::open(&db_path).expect("open");
    store
        .upsert_session(bound_sid, bound_title, true, 6, true, false)
        .expect("session");
    store
        .set_session_circle(bound_sid, CircleTier::CustomerDelivery, Some(false))
        .expect("circle");

    let t0 = chrono::Utc::now().timestamp() - 200;
    store
        .ingest_raw_message(
            &msg(
                "m-sec-1",
                bound_sid,
                bound_title,
                "wx_attacker",
                "外部客户",
                t0,
                "link_or_file",
                &format!("[文件] secret.txt {traversal_attempt}"),
            ),
            None,
        )
        .expect("msg");

    let created = scan_actionable_events_at(&store, t0 + 180).expect("scan");
    let task = created
        .iter()
        .find(|t| t.source_session_id == bound_sid)
        .expect("task");
    assert!(
        !task.trigger_text.contains("[附件已归档到工作区:"),
        "traversal path must never be staged: {}",
        task.trigger_text
    );
    assert!(
        !client_ws.join("inbox").exists(),
        "inbox dir must not receive traversed file"
    );

    std::env::remove_var("WESLACK_WORKSPACES_FILE");
    std::env::remove_var("WESLACK_TENANTS_DIR");
    std::env::remove_var("WESLACK_CLIENTS_REGISTRY");
    std::env::remove_var("WESLACK_WECHAT_FILES_DIR");
    let _ = fs::remove_dir_all(&root);
}
