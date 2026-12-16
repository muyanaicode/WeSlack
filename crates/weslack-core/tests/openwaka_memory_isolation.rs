use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use weslack_core::memory::{
    classify_profile_audience_scope, compute_task_audience_fingerprint, recall_memories_for_agent,
    reconcile_task_notes_for_audience, MemoryAudienceScope,
};
use weslack_core::models::{CircleTier, MemoryEntityKind, MemoryProfile};
use weslack_core::personal_brain::cloud_approval_to_proactive_item;
use weslack_core::storage::HybridStore;

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_db(tag: &str) -> PathBuf {
    let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "weslack-openwaka-{tag}-{}-{seq}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir.join("weslack.db")
}

#[test]
fn personal_1v1_memory_never_leaks_into_external_group_prompt_while_workspace_memory_recalls() {
    let db = temp_db("scope-isolation");
    let store = HybridStore::open(&db).expect("open store");
    let now = chrono::Utc::now().timestamp();

    store
        .upsert_session("wxid_partner_dm", "老王私聊", false, 2, true, false)
        .expect("dm");
    store
        .upsert_session("123456789@chatroom", "客户交付群 · 光电项目", true, 8, true, false)
        .expect("group");

    let private_dm_mem = MemoryProfile {
        memory_id: "mem-dm-floor-price".to_string(),
        kind: MemoryEntityKind::Person,
        title: "老王".to_string(),
        subtitle: "私聊沟通".to_string(),
        circle: CircleTier::NetworkNurture,
        summary: "光电项目私下底价 18 万，分成底线 25%".to_string(),
        key_facts: vec!["光电项目底价 18 万".to_string()],
        commitments: vec![],
        preferences: vec![],
        linked_session_ids: vec!["wxid_partner_dm".to_string()],
        linked_channel_id: None,
        workspace_path: None,
        recent_files: vec![],
        pinned: false,
        manual_notes: "绝不能在客户群透露".to_string(),
        source_count: 3,
        updated_ts: now,
    };
    let shared_ws_mem = MemoryProfile {
        memory_id: "mem-ws-project".to_string(),
        kind: MemoryEntityKind::Matter,
        title: "光电项目交付".to_string(),
        subtitle: "客户交付 · demo.com".to_string(),
        circle: CircleTier::CustomerDelivery,
        summary: "光电项目公开标准报价 26.8 万，含独立站与 GEO".to_string(),
        key_facts: vec!["标准报价 26.8 万".to_string()],
        commitments: vec![],
        preferences: vec![],
        linked_session_ids: vec!["123456789@chatroom".to_string()],
        linked_channel_id: Some("ch-client-demo".to_string()),
        workspace_path: Some("/tmp/client-demo".to_string()),
        recent_files: vec![],
        pinned: false,
        manual_notes: String::new(),
        source_count: 5,
        updated_ts: now,
    };
    store
        .upsert_memory_profile(&private_dm_mem, false)
        .expect("insert dm mem");
    store
        .upsert_memory_profile(&shared_ws_mem, false)
        .expect("insert ws mem");

    assert_eq!(
        classify_profile_audience_scope(&store, &private_dm_mem),
        MemoryAudienceScope::PersonalOneToOne
    );
    assert_eq!(
        classify_profile_audience_scope(&store, &shared_ws_mem),
        MemoryAudienceScope::WorkspaceShared
    );

    // 1. In external group chat: PersonalOneToOne is strictly filtered out, WorkspaceShared recalls cleanly.
    let group_recalled = recall_memories_for_agent(
        &store,
        "123456789@chatroom",
        "ch-client-demo",
        "光电项目 报价 底价",
        5,
    )
    .expect("group recall");
    assert!(
        group_recalled.iter().any(|m| m.memory_id == "mem-ws-project"),
        "shared workspace memory should recall in group"
    );
    assert!(
        !group_recalled.iter().any(|m| m.memory_id == "mem-dm-floor-price"),
        "1v1 personal memory must NOT leak into external group prompt"
    );

    // 2. In 1v1 DM or Chief of Staff: 1v1 memory recalls normally.
    let dm_recalled = recall_memories_for_agent(
        &store,
        "wxid_partner_dm",
        "",
        "光电项目 底价",
        5,
    )
    .expect("dm recall");
    assert!(
        dm_recalled.iter().any(|m| m.memory_id == "mem-dm-floor-price"),
        "1v1 memory should still recall inside its own 1v1 session"
    );

    let chief_recalled = recall_memories_for_agent(
        &store,
        "chat-chief-of-staff",
        "",
        "光电项目 底价",
        5,
    )
    .expect("chief recall");
    assert!(
        chief_recalled.iter().any(|m| m.memory_id == "mem-dm-floor-price"),
        "Chief of Staff 1v1 owner cockpit should still recall personal memory"
    );
}

#[test]
fn task_audience_fingerprint_resets_notes_when_audience_or_group_members_change() {
    let fp_dm = compute_task_audience_fingerprint(
        "wxid_partner_dm",
        CircleTier::NetworkNurture,
        false,
        &["owner".to_string(), "partner_a".to_string()],
    );
    let fp_group = compute_task_audience_fingerprint(
        "wxid_partner_dm",
        CircleTier::CustomerDelivery,
        true,
        &["owner".to_string(), "partner_a".to_string()],
    );
    let fp_group_expanded = compute_task_audience_fingerprint(
        "wxid_partner_dm",
        CircleTier::CustomerDelivery,
        true,
        &[
            "owner".to_string(),
            "partner_a".to_string(),
            "external_buyer".to_string(),
        ],
    );

    assert_ne!(fp_dm, fp_group);
    assert_ne!(fp_group, fp_group_expanded);

    let (kept, reset_same) = reconcile_task_notes_for_audience(&fp_dm, &fp_dm, "上次跟进摘要");
    assert!(!reset_same);
    assert_eq!(kept, "上次跟进摘要");

    let (cleared, reset_diff) =
        reconcile_task_notes_for_audience(&fp_group, &fp_group_expanded, "内部底价备忘");
    assert!(reset_diff);
    assert!(cleared.is_empty());
}

#[test]
fn cloud_approval_card_renders_human_readable_chinese_context_without_kv_dump() {
    let now = chrono::Utc::now().timestamp();
    let entry = json!({
        "tenant_id": "dogfood.pulseagent.io",
        "shell": "global",
        "thread_id": "dogfood.pulseagent.io:ax_revenue_rsi_loop:pulseagent.io-1",
        "journey_type": "ax_revenue_rsi_loop",
        "entity_id": "pulseagent.io-1",
        "approval_id": "apr_global_1",
        "approval_summary": "上线繁中官网转化实验变体",
        "step_cursor": "awaiting_approval"
    });
    let item = cloud_approval_to_proactive_item(&entry, now).expect("mapped");
    assert!(item.summary.contains("Global 狗粮"));
    assert!(item.summary.contains("官网转化优化实验"));
    assert!(!item.evidence_excerpt.contains("tenant="));
    assert!(!item.evidence_excerpt.contains("thread="));
}
