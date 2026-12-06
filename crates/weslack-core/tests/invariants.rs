//! Executable architectural red-line invariants (compiled from AGENTS.md & docs/ADR/ADR-001-to-005.md).
//! These tests enforce type-level & storage-level privacy guarantees deterministically in CI.

use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};
use weslack_core::cloud_events::{action_insight, topic_insight};
use weslack_core::connectors::build_crm_quote_event_payload;
use weslack_core::error::WeSlackError;
use weslack_core::mcp_bridge::handle_mcp_jsonrpc;
use weslack_core::models::{
    ActionTodo, AnalysisEntry, AnalysisTodoItem, DecisionReasonPair, DeepBreakdown,
    PersonRolePair, RawChatMessage, ThreadClusterCard, TodoCategory,
};
use weslack_core::provider_config::{to_public_settings, update_provider_config_at};
use weslack_core::storage::HybridStore;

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
