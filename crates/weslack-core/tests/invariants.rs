//! Executable architectural red-line invariants (compiled from AGENTS.md & docs/ADR/ADR-001-to-005.md).
//! These tests enforce type-level & storage-level privacy guarantees deterministically in CI.

use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};
use weslack_core::cloud_events::{action_insight, topic_insight};
use weslack_core::connectors::build_crm_quote_event_payload;
use weslack_core::daemon::run_daemon_tick;
use weslack_core::error::WeSlackError;
use weslack_core::mcp_bridge::handle_mcp_jsonrpc;
use weslack_core::models::{
    ActionTodo, AnalysisEntry, AnalysisTodoItem, CircleTier, DecisionReasonPair, DeepBreakdown,
    PersonRolePair, ProactiveSettings, RawChatMessage, ThreadClusterCard, TodoCategory,
    WatchSubscription,
};
use weslack_core::proactive::{
    create_manual_reminder, dispatch_due_notifications, evaluate_session_proactive_events,
};
use weslack_core::provider_config::{to_public_settings, update_provider_config_at};
use weslack_core::rpc::dispatch_rpc;
use weslack_core::storage::HybridStore;

/// 测试隔离：拦住真实公司运行时（队列 / daemon token / 工厂 URL / tick 子进程），Drop 时恢复。
struct CompanyEnvGuard {
    prev: Vec<(&'static str, Option<std::ffi::OsString>)>,
}

impl CompanyEnvGuard {
    fn new(base: &std::path::Path) -> Self {
        const KEYS: [&str; 5] = [
            "WESLACK_COMPANY_AUTO_QUEUE_DIR",
            "COMPANY_RUNTIME_DIR",
            "WESLACK_LOCAL_DAEMON_URL",
            "WESLACK_LOCAL_DAEMON_TOKEN",
            "WESLACK_COMPANY_DAEMON_SCRIPT",
        ];
        let prev = KEYS
            .iter()
            .map(|k| (*k, std::env::var_os(k)))
            .collect::<Vec<_>>();
        std::env::set_var("WESLACK_COMPANY_AUTO_QUEUE_DIR", base.join("company-queue"));
        std::env::set_var("COMPANY_RUNTIME_DIR", base.join("company-runtime"));
        std::env::set_var("WESLACK_LOCAL_DAEMON_URL", "http://127.0.0.1:1");
        std::env::set_var("WESLACK_LOCAL_DAEMON_TOKEN", "test-token");
        std::env::set_var("WESLACK_COMPANY_DAEMON_SCRIPT", "/usr/bin/true");
        Self { prev }
    }
}

impl Drop for CompanyEnvGuard {
    fn drop(&mut self) {
        for (k, v) in self.prev.drain(..) {
            match v {
                Some(val) => std::env::set_var(k, val),
                None => std::env::remove_var(k),
            }
        }
    }
}

fn collect_object_keys(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(map) => {
            for (k, val) in map {
                out.push(k.clone());
                collect_object_keys(val, out);
            }
        }
        Value::Array(arr) => {
            for item in arr {
                collect_object_keys(item, out);
            }
        }
        _ => {}
    }
}

fn temp_dir(tag: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "weslack-inv-{}-{}",
        tag,
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}

#[test]
fn invariant_public_provider_settings_never_exposes_secret_keys() {
    let dir = temp_dir("pub-prov");
    let cfg_path = dir.join("config.json");
    let saved = update_provider_config_at(
        &cfg_path,
        &json!({
            "active": "byok",
            "providers": {
                "byok": {
                    "base_url": "https://api.example.invalid/v1",
                    "model": "deepseek-chat",
                    "api_key": "synthetic-secret-never-serialized"
                },
                "cloud": {
                    "base_url": "https://cloud.example.invalid/v1",
                    "model": "weslack-cloud-pro",
                    "api_key": "synthetic-cloud-token-never-serialized"
                }
            },
            "crm_connector": {
                "endpoint_url": "https://console.example.invalid/api/crm/events/weslack",
                "tenant_id": "401159417812226835",
                "auth_credential": "synthetic-crm-bearer-never-serialized"
            }
        }),
        None,
    )
    .expect("save provider config");

    let pub_val = serde_json::to_value(to_public_settings(&saved)).expect("serialize public");
    let mut keys = Vec::new();
    collect_object_keys(&pub_val, &mut keys);
    for forbidden in ["api_key", "secret", "password", "token", "auth_credential"] {
        assert!(
            !keys.iter().any(|k| k == forbidden),
            "PublicProviderSettings leaked forbidden key `{}` (all keys: {:?})",
            forbidden,
            keys
        );
    }
    let raw_json = pub_val.to_string();
    assert!(!raw_json.contains("synthetic-secret-never-serialized"));
    assert!(!raw_json.contains("synthetic-cloud-token-never-serialized"));
    assert!(!raw_json.contains("synthetic-crm-bearer-never-serialized"));
    assert_eq!(pub_val["crm_connector"]["has_saved_auth"], json!(true));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn invariant_crm_quote_event_omits_raw_chat_and_redacts_pii() {
    let entry = AnalysisEntry {
        id: 42,
        chat: "优炜芯报价讨论 13812345678".into(),
        created_at: "2026-12-06T12:00:00Z".into(),
        raw: "RAW_PRIVATE_WECHAT_TRANSCRIPT_MUST_NEVER_LEAVE_DEVICE".into(),
        summary: "优炜芯按 26.8 万先不打折，联系人手机 13987654321，令牌 sk-secret1234567890".into(),
        todos: vec![AnalysisTodoItem {
            task: "出 26.8 万正式报价".into(),
            who: "潘立锋".into(),
            due: "本周".into(),
        }],
        drafts: vec![],
        deep: DeepBreakdown {
            kind: "chat".into(),
            people: vec![PersonRolePair {
                name: "Anita".into(),
                role: "市场总监".into(),
            }],
            decisions: vec![DecisionReasonPair {
                decision: "广告费留10万，其余16.8万为基建与智能体年约".into(),
                reason: "先不打折".into(),
            }],
            facts: vec!["2轮国际通讯社通稿最低2万，领英Premium Advanced 15000/年".into()],
            ..DeepBreakdown::default()
        },
        engine_source: "local-rule-v2".into(),
        warning: None,
        crm_quote: None,
    };

    let payload = build_crm_quote_event_payload(
        &entry,
        "401159417812226835",
        Some("湖北优炜芯科技有限公司"),
        Some("Anita"),
        Some("uvledtek.com"),
        Some(100000.0),
        Some(true),
    );

    let mut keys = Vec::new();
    collect_object_keys(&payload, &mut keys);
    for forbidden in [
        "raw",
        "content",
        "display_text",
        "sender_name",
        "message_ids",
        "embedding_blob",
        "segmented_terms",
        "source_excerpt",
        "source_message_id",
    ] {
        assert!(
            !keys.iter().any(|k| k == forbidden),
            "CRM quote event payload leaked forbidden raw field `{}`",
            forbidden
        );
    }
    let dumped = payload.to_string();
    assert!(!dumped.contains("RAW_PRIVATE_WECHAT_TRANSCRIPT_MUST_NEVER_LEAVE_DEVICE"));
    assert!(!dumped.contains("13812345678"));
    assert!(!dumped.contains("13987654321"));
    assert!(!dumped.contains("sk-secret1234567890"));
    assert_eq!(payload["privacy"]["contains_raw_messages"], json!(false));
    assert_eq!(payload["privacy"]["redacted_locally"], json!(true));
}

#[test]
fn invariant_cloud_insight_dto_structurally_omits_raw_chat_fields() {
    let card = ThreadClusterCard {
        cluster_id: "cls-inv-1".into(),
        session_id: "grp-inv-1".into(),
        topic_title: "报价口径核定".into(),
        conclusion: "确认 304 铰链单价 RMB 18.5".into(),
        participants: vec!["张明远".into()],
        pending_decisions: vec!["确认交期".into()],
        message_ids: vec!["raw-msg-1".into()],
        start_ts: 1_795_000_000,
        end_ts: 1_795_003_600,
        engine_source: "local-rule-v1".into(),
    };
    let todo = ActionTodo {
        todo_id: "todo-inv-1".into(),
        session_id: "grp-inv-1".into(),
        session_title: "制造报价群".into(),
        title: "核对最终确认版报价单".into(),
        category: TodoCategory::Quote,
        due_hint: Some("今天17:00前".into()),
        amount_hint: Some("RMB 18.5".into()),
        owner_name: "张销售".into(),
        completed: false,
        source_message_id: "raw-msg-1".into(),
        source_excerpt: "RAW_EXCERPT_NEVER_CLOUD".into(),
        pushed_targets: vec![],
        created_at: 1_795_000_000,
    };

    let topic_val =
        serde_json::to_value(topic_insight(&card, "hmac-key", "acc-1", 1, "制造报价群").unwrap())
            .unwrap();
    let action_val =
        serde_json::to_value(action_insight(&todo, "hmac-key", "acc-1", 1).unwrap()).unwrap();

    for dto in [&topic_val, &action_val] {
        let mut keys = Vec::new();
        collect_object_keys(dto, &mut keys);
        for forbidden in [
            "raw",
            "content",
            "display_text",
            "sender_name",
            "message_ids",
            "embedding_blob",
            "segmented_terms",
            "source_excerpt",
            "source_message_id",
        ] {
            assert!(
                !keys.iter().any(|k| k == forbidden),
                "CloudInsight DTO contains forbidden raw field `{}`",
                forbidden
            );
        }
        assert_eq!(dto["privacy"]["contains_raw_messages"], json!(false));
    }
    assert!(!action_val.to_string().contains("RAW_EXCERPT_NEVER_CLOUD"));
}

#[test]
fn invariant_unwhitelisted_sessions_fail_closed_across_storage_and_mcp() {
    let dir = temp_dir("optin-wl");
    let db_path = dir.join("weslack.db");
    let mut store = HybridStore::open(&db_path).expect("open store");
    store
        .upsert_session("grp-private-default", "私人未授权群", true, 5, false, false)
        .expect("upsert unwhitelisted session");

    let raw = RawChatMessage {
        message_id: "m-blocked-1".into(),
        session_id: "grp-private-default".into(),
        session_title: "私人未授权群".into(),
        sender_id: "u1".into(),
        sender_name: "私聊成员".into(),
        timestamp: 1_795_000_100,
        msg_type: "text".into(),
        content: "绝不可被索引的私密文本".into(),
        quoted_sender: None,
        quoted_preview: None,
        transcript: None,
        source_channel: "mcp".into(),
    };
    assert!(matches!(
        store.ingest_raw_message(&raw, None),
        Err(WeSlackError::SessionNotWhitelisted(_))
    ));
    assert!(matches!(
        store.get_session_messages("grp-private-default", 10),
        Err(WeSlackError::SessionNotWhitelisted(_))
    ));

    let mcp_resp = handle_mcp_jsonrpc(
        &store,
        &json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "tools/call",
            "params": {
                "name": "get_chat_history",
                "arguments": { "session_id": "grp-private-default", "limit": 10 }
            }
        }),
    );
    assert_eq!(mcp_resp["result"]["isError"], json!(true));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn invariant_mcp_get_chat_history_returns_latest_messages_chronologically() {
    let dir = temp_dir("mcp-history-latest");
    let db_path = dir.join("weslack.db");
    let mut store = HybridStore::open(&db_path).expect("open store");
    store
        .upsert_session("grp-work-01", "客户交付群", true, 5, true, false)
        .expect("upsert session");
    for (idx, ts) in [(1, 100), (2, 200), (3, 300), (4, 400), (5, 500)] {
        store
            .ingest_raw_message(
                &RawChatMessage {
                    message_id: format!("m-{idx}"),
                    session_id: "grp-work-01".into(),
                    session_title: "客户交付群".into(),
                    sender_id: "u1".into(),
                    sender_name: "客户".into(),
                    timestamp: ts,
                    msg_type: "text".into(),
                    content: format!("msg-{idx}"),
                    quoted_sender: None,
                    quoted_preview: None,
                    transcript: None,
                    source_channel: "wechat_vault".into(),
                },
                None,
            )
            .expect("ingest");
    }
    let resp = handle_mcp_jsonrpc(
        &store,
        &json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {
                "name": "get_chat_history",
                "arguments": { "session_id": "grp-work-01", "limit": 2 }
            }
        }),
    );
    assert_eq!(resp["result"]["isError"], json!(false));
    let txt = resp["result"]["content"][0]["text"].as_str().unwrap_or("[]");
    let rows: Vec<serde_json::Value> = serde_json::from_str(txt).expect("parse rows");
    let got: Vec<&str> = rows
        .iter()
        .filter_map(|r| r["display_text"].as_str())
        .collect();
    assert_eq!(got, vec!["msg-4", "msg-5"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn invariant_family_inner_circle_blocks_all_external_business_exports() {
    let dir = temp_dir("family-lock");
    let db_path = dir.join("weslack.db");
    let mut store = HybridStore::open(&db_path).expect("open store");

    store
        .upsert_session("fam-01", "相亲相爱一家人", true, 5, true, false)
        .expect("upsert family session");
    let sess = store.get_session("fam-01").unwrap().unwrap();
    assert_eq!(sess.circle, CircleTier::FamilyInner);

    store
        .ingest_raw_message(
            &RawChatMessage {
                message_id: "fam-msg-1".into(),
                session_id: "fam-01".into(),
                session_title: "相亲相爱一家人".into(),
                sender_id: "u-mom".into(),
                sender_name: "妈妈".into(),
                timestamp: 1_795_800_000,
                msg_type: "text".into(),
                content: "明天下午3点别忘了接孩子，顺路买药回来吃饭？".into(),
                quoted_sender: None,
                quoted_preview: None,
                transcript: None,
                source_channel: "wechat_vault".into(),
            },
            None,
        )
        .expect("ingest family message");

    store
        .upsert_todo(&ActionTodo {
            todo_id: "todo-fam-1".into(),
            session_id: "fam-01".into(),
            session_title: "相亲相爱一家人".into(),
            title: "接孩子并买药".into(),
            category: TodoCategory::Deadline,
            due_hint: Some("明天下午3点".into()),
            amount_hint: None,
            owner_name: "我".into(),
            completed: false,
            source_message_id: "fam-msg-1".into(),
            source_excerpt: "接孩子".into(),
            pushed_targets: vec![],
            created_at: 1_795_800_000,
        })
        .expect("save family todo");

    // 本地主动关怀提醒正常生成
    let created = evaluate_session_proactive_events(&store, &sess, 1_795_800_100, false)
        .expect("evaluate family proactive");
    assert!(created >= 1);
    drop(store);

    // 1. 阻断推送外部飞书/Notion（即便 dry_run=true 也必须失败）
    let push_res = dispatch_rpc(
        &db_path,
        "push_todo_external",
        &json!({ "todo_id": "todo-fam-1", "target": "feishu", "dry_run": true }),
    );
    assert_eq!(push_res["ok"], json!(false));
    assert!(push_res["error"]["message"]
        .as_str()
        .unwrap_or("")
        .contains("家人与至亲"));

    // 2. 阻断云端团队洞察同步
    let sync_res = dispatch_rpc(
        &db_path,
        "sync_insight",
        &json!({ "kind": "action", "id": "todo-fam-1", "session_id": "fam-01" }),
    );
    assert_eq!(sync_res["ok"], json!(false));
    assert!(sync_res["error"]["message"]
        .as_str()
        .unwrap_or("")
        .contains("家人与至亲"));

    // 3. 阻断粘贴深析标题匹配家人圈层的 CRM 报价外发
    let entry_res = dispatch_rpc(
        &db_path,
        "analyze_text",
        &json!({ "chat": "相亲相爱一家人", "text": "妈妈：周末预算3000元家庭聚餐" }),
    );
    assert_eq!(entry_res["ok"], json!(true));
    let entry_id = entry_res["data"]["entry"]["id"].as_i64().unwrap();
    let crm_res = dispatch_rpc(
        &db_path,
        "trigger_crm_quote",
        &json!({ "id": entry_id, "dry_run": true }),
    );
    assert_eq!(crm_res["ok"], json!(false));
    assert!(crm_res["error"]["message"]
        .as_str()
        .unwrap_or("")
        .contains("家人与至亲"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn invariant_proactive_daemon_never_ingests_or_notifies_unwhitelisted_sessions() {
    let dir = temp_dir("daemon-optin");
    let _company = CompanyEnvGuard::new(&dir);
    let db_path = dir.join("weslack.db");
    let store = HybridStore::open(&db_path).expect("open store");
    store
        .upsert_session("grp-secret-unwl", "未授权商机大群", true, 60, false, false)
        .expect("upsert unwhitelisted");
    store
        .upsert_subscription(&WatchSubscription {
            sub_id: "sub-inv-1".into(),
            name: "高优合作雷达".into(),
            intent_query: "求推荐 合作 报价 预算".into(),
            exclude_keywords: String::new(),
            scope_circles: vec![CircleTier::CommunityRadar],
            notify_level: "p0_urgent".into(),
            enabled: true,
            hit_count: 0,
            created_at: 1_795_800_000,
        })
        .expect("upsert sub");
    let sess = store.get_session("grp-secret-unwl").unwrap().unwrap();
    assert!(!sess.whitelisted);
    assert_eq!(
        evaluate_session_proactive_events(&store, &sess, 1_795_800_100, true).unwrap(),
        0
    );
    assert!(store.get_ingestion_cursor("grp-secret-unwl").unwrap().is_none());
    drop(store);

    let report = run_daemon_tick(&db_path, 1_795_800_200, false, false).expect("run tick");
    assert_eq!(report.new_proactive_items, 0);
    assert!(report.notifications.is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn invariant_temporal_scheduler_dedups_auto_resolves_and_coalesces_sleep_wake_bursts() {
    let dir = temp_dir("sched-burst");
    let db_path = dir.join("weslack.db");
    let mut store = HybridStore::open(&db_path).expect("open store");
    // 关闭免打扰、单会话冷却与固定晨晚报窗口（保持时区无关），精确验证去重、自动消警与合盖风暴折叠
    let mut cfg = ProactiveSettings::default();
    cfg.quiet_hours_start = "00:00".into();
    cfg.quiet_hours_end = "00:00".into();
    cfg.morning_brief_time = "23:59".into();
    cfg.evening_brief_time = "23:59".into();
    cfg.session_cooldown_minutes = 0;
    store.save_proactive_settings(&cfg).expect("save cfg");

    // 1. 客户提问 -> 生成提醒 -> 我方回复后自动消警 (auto_resolved)
    store
        .upsert_session("cust-01", "华南精密制造交付群", true, 6, true, false)
        .expect("upsert customer");
    let t0 = 1_796_000_000i64;
    store
        .ingest_raw_message(
            &RawChatMessage {
                message_id: "c-1".into(),
                session_id: "cust-01".into(),
                session_title: "华南精密制造交付群".into(),
                sender_id: "u-buyer".into(),
                sender_name: "周总".into(),
                timestamp: t0,
                msg_type: "text".into(),
                content: "请发一下最新报价单和案例资料，今天下班前确认？".into(),
                quoted_sender: None,
                quoted_preview: None,
                transcript: None,
                source_channel: "wechat_vault".into(),
            },
            None,
        )
        .expect("ingest inbound");
    let sess = store.get_session("cust-01").unwrap().unwrap();
    assert!(evaluate_session_proactive_events(&store, &sess, t0 + 60, false).unwrap() >= 1);
    // 再次扫描同一消息必须幂等去重（新增 0 条）
    assert_eq!(
        evaluate_session_proactive_events(&store, &sess, t0 + 120, true).unwrap(),
        0
    );

    // 我方回复后自动标记为 auto_resolved
    store
        .ingest_raw_message(
            &RawChatMessage {
                message_id: "c-2".into(),
                session_id: "cust-01".into(),
                session_title: "华南精密制造交付群".into(),
                sender_id: "self".into(),
                sender_name: "我".into(),
                timestamp: t0 + 300,
                msg_type: "text".into(),
                content: "周总您好，最新报价单和案例已发您邮箱请查收。".into(),
                quoted_sender: None,
                quoted_preview: None,
                transcript: None,
                source_channel: "wechat_vault".into(),
            },
            None,
        )
        .expect("ingest outbound");
    let _ = evaluate_session_proactive_events(&store, &sess, t0 + 360, false).unwrap();
    let open_for_cust = store
        .list_proactive_items(Some(CircleTier::CustomerDelivery), false, 20)
        .unwrap();
    assert!(
        open_for_cust.iter().all(|i| i.session_id != "cust-01"),
        "expected outbound self reply to auto_resolve open customer items"
    );

    // 2. 模拟合盖休眠期间堆积 5 条到期定时提醒 -> 唤醒后必须折叠为 1 条汇总通知，绝不炸屏
    for idx in 1..=5 {
        create_manual_reminder(
            &store,
            &format!("休眠期到期事项 #{}", idx),
            None,
            None,
            Some(t0 + 1000 + idx),
            t0 + 500,
        )
        .expect("create manual reminder");
    }
    let notes = dispatch_due_notifications(&store, t0 + 2000).expect("dispatch burst");
    assert_eq!(notes.len(), 1);
    assert!(notes[0].coalesced);
    assert_eq!(notes[0].item_ids.len(), 5);

    // 3. 同一时刻再次调度不得重复发通知
    let second_notes = dispatch_due_notifications(&store, t0 + 2010).expect("dispatch again");
    assert!(second_notes.is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}
