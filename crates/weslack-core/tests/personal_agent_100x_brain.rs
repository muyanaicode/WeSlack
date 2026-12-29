//! Wave 2A 100x Personal Agent Brain & Memory 集成回归测试（100% 离线确定性）。
//! 覆盖：AI 预算预检、KG/Reasoner 承诺契约修复、双向承诺自动抽取与履约闭环、
//! 闭环反馈学习与 FamilyInner 脱敏、manual-reminders 防洪与否定词守卫、
//! 溯源记忆时间替代与冲突裁决、360° Contact Dossier、节奏简报缓存与非 @ 焦点接地。

use serde_json::json;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use weslack_core::ai_metering::{check_budget_allowed, record_ai_usage, save_ai_budget, upsert_ai_price, AiUsageInput};
use weslack_core::events::scan_business_events;
use weslack_core::intel_graph::{graph_neighbors, sync_knowledge_graph};
use weslack_core::intel_reasoner::{build_entity_journey, investigate_query};
use weslack_core::memory::{build_daily_rhythm_brief, resolve_fact_conflict, synthesize_memories};
use weslack_core::models::{
    CircleTier, MemoryEntityKind, PersonalAgentPersona, ProactiveKind, ProactiveStatus,
    RawChatMessage,
};
use weslack_core::ops_engine::{
    build_contact_dossier_data, compute_unified_counters, extract_and_reconcile_commitments,
    generate_followup_draft, get_commitments_radar, get_entity_lineage, is_suppressed_by_feedback,
    list_commitments, list_learned_rules, record_feedback_event, reset_learned_rule,
    upsert_commitment, CommitmentUpsertInput,
};
use weslack_core::proactive::{
    create_manual_reminder, evaluate_ambient_watchdogs, evaluate_session_proactive_events,
};
use weslack_core::session_focus::{ground_turn_focus_with_db, ConversationFocus, FocusMode};
use weslack_core::storage::HybridStore;

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDb {
    dir: PathBuf,
    path: PathBuf,
}

impl TempDb {
    fn new(tag: &str) -> Self {
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "weslack-brain100x-{tag}-{}-{seq}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("weslack.db");
        Self { dir, path }
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn raw_msg(
    id: &str,
    sid: &str,
    title: &str,
    sender_id: &str,
    sender_name: &str,
    ts: i64,
    content: &str,
) -> RawChatMessage {
    RawChatMessage {
        message_id: id.to_string(),
        session_id: sid.to_string(),
        session_title: title.to_string(),
        sender_id: sender_id.to_string(),
        sender_name: sender_name.to_string(),
        timestamp: ts,
        msg_type: "text".to_string(),
        content: content.to_string(),
        quoted_sender: None,
        quoted_preview: None,
        transcript: None,
        source_channel: "wechat_vault".to_string(),
    }
}

#[test]
fn ai_metering_check_budget_allowed_enforces_hard_cap_and_allows_soft_budget() {
    let db = TempDb::new("budget");
    let store = HybridStore::open(&db.path).expect("open store");
    let conn = store.raw_conn();
    let now = chrono::Utc::now().timestamp();

    // No budgets -> allowed
    assert!(check_budget_allowed(conn, 0.5).expect("check empty"));

    // Soft budget (enforce_block = false) -> still allowed even when exceeded
    save_ai_budget(conn, "global", 10_000, "USD", "monthly", false, now).expect("soft budget");
    upsert_ai_price(conn, "openai", "gpt-4o", "USD", 2_500_000, 10_000_000, 0, 0).expect("price");
    record_ai_usage(
        conn,
        &AiUsageInput {
            execution_id: "exec-1".into(),
            provider: "openai".into(),
            model: "gpt-4o".into(),
            currency: "USD".into(),
            input_tokens: 4_000,
            output_tokens: 500,
            explicit_cost_micro: Some(15_000),
            rounds_count: 1,
            created_at_ts: now - 60,
            ..AiUsageInput::default()
        },
    )
    .expect("record");
    assert!(check_budget_allowed(conn, 0.01).expect("soft still allows"));

    // Enforced USD budget: limit $0.02 (20,000 micro), spent 15,000 -> +0.002 allowed, +0.01 blocked
    save_ai_budget(conn, "global", 20_000, "USD", "monthly", true, now).expect("hard budget");
    assert!(check_budget_allowed(conn, 0.002).expect("under cap"));
    assert!(!check_budget_allowed(conn, 0.01).expect("over cap"));
}

#[test]
fn commitments_kg_and_reasoner_schema_fix_plus_persona_key_fix_work_end_to_end() {
    let db = TempDb::new("kg-cmt");
    let mut store = HybridStore::open(&db.path).expect("open store");
    let now = chrono::Utc::now().timestamp();

    store
        .save_agent_persona(&PersonalAgentPersona {
            owner_name: "陈老板".to_string(),
            ..PersonalAgentPersona::default()
        })
        .expect("save persona");

    store
        .upsert_session("sess-mold", "精密模具交付群", true, 6, true, false)
        .expect("upsert sess");
    store
        .upsert_session("sess-fam", "相亲相爱一家人", true, 4, true, false)
        .expect("upsert fam");

    // Owner (by personal_agent_persona_v1 owner_name) sent last message -> awaiting_reply_sessions MUST be 0!
    store
        .ingest_raw_message(
            &raw_msg("m-o1", "sess-mold", "精密模具交付群", "wx_boss", "陈老板", now - 30, "方案刚发邮箱请查收"),
            None,
        )
        .expect("ingest");
    let counters = compute_unified_counters(store.raw_conn(), now, false).expect("counters");
    assert_eq!(
        counters.awaiting_reply_sessions, 0,
        "owner reply via personal_agent_persona_v1 must not be counted as awaiting_reply"
    );

    // Insert real ops_engine commitments (work + family)
    let work_cmt = upsert_commitment(
        store.raw_conn(),
        &CommitmentUpsertInput {
            commitment_id: None,
            scope_kind: "session".into(),
            scope_id: "sess-mold".into(),
            circle: "customer_delivery".into(),
            kind: "promise".into(),
            text: "周五下午发送模具 26.8 万终版报价单".into(),
            waiting_on: "owner".into(),
            source_msg_id: "m-o1".into(),
            evidence_excerpt: "周五发终版报价单".into(),
            due_at_ts: Some(now + 3600),
            author: "owner".into(),
            pinned: true,
        },
        now,
    )
    .expect("upsert work cmt");

    let _fam_cmt = upsert_commitment(
        store.raw_conn(),
        &CommitmentUpsertInput {
            commitment_id: None,
            scope_kind: "session".into(),
            scope_id: "sess-fam".into(),
            circle: "family_inner".into(),
            kind: "promise".into(),
            text: "妈妈周六体检复查秘密记录".into(),
            waiting_on: "owner".into(),
            source_msg_id: "".into(),
            evidence_excerpt: "".into(),
            due_at_ts: None,
            author: "owner".into(),
            pinned: false,
        },
        now,
    )
    .expect("upsert fam cmt");

    // KG sync MUST use real text label (not cmt-* ID) and build commitment_in edge to session:sess-mold
    let (_n, e) = sync_knowledge_graph(store.raw_conn(), now).expect("sync kg");
    assert!(e >= 1);
    let nb = graph_neighbors(
        store.raw_conn(),
        Some("session:sess-mold"),
        None,
        &[],
        1,
        false,
        true,
        40,
    )
    .expect("neighbors");
    let cnode = nb
        .nodes
        .iter()
        .find(|n| n.kind == "commitment")
        .expect("commitment node must link to session:sess-mold");
    assert!(
        cnode.label.contains("26.8 万终版报价单"),
        "expected real text label, got {}",
        cnode.label
    );
    assert!(nb.edges.iter().any(|ed| ed.rel == "commitment_in"));
    assert!(
        nb.nodes.iter().all(|n| !n.label.contains("妈妈周六体检")),
        "family commitment leaked into non-family KG query"
    );

    // 360 EntityJourney MUST include the session commitment with real text
    let journey = build_entity_journey(store.raw_conn(), None, Some("sess-mold"), None, false)
        .expect("journey");
    assert!(
        journey
            .events
            .iter()
            .any(|ev| ev.kind == "commitment_active" && ev.title.contains("26.8 万终版报价单")),
        "commitment missing from EntityJourney: {:?}",
        journey.events
    );

    // Reasoner ToolId::Commitments MUST return real commitment text, not opaque ID
    let report = investigate_query(&store, store.raw_conn(), "我答应了哪些承诺待办", None, Some(2), false)
        .expect("investigate");
    assert!(
        report
            .layers
            .found
            .iter()
            .any(|l| l.contains("26.8 万终版报价单") && !l.contains(&work_cmt.commitment.commitment_id)),
        "reasoner should show commitment text: {:?}",
        report.layers.found
    );
}

#[test]
fn bidirectional_commitments_extract_negation_guard_auto_fulfill_and_radar() {
    let db = TempDb::new("bidir-cmt");
    let mut store = HybridStore::open(&db.path).expect("open store");
    let now = chrono::Utc::now().timestamp();

    store
        .upsert_session("sess-client", "华东新能源客户群", true, 5, true, false)
        .expect("sess");
    let sess = store.get_session("sess-client").expect("get").expect("some");

    let msgs = vec![
        // 1. Negated phrase -> MUST NOT create commitment
        raw_msg("m1", "sess-client", "华东新能源客户群", "self", "我", now - 3600, "先不用发报价单了，取消安排"),
        // 2. Owner promise -> waiting_on = owner
        raw_msg("m2", "sess-client", "华东新能源客户群", "self", "我", now - 3000, "我下午3点把最新储能报价单发你"),
        // 3. Counterparty promise -> waiting_on = counterparty
        raw_msg("m3", "sess-client", "华东新能源客户群", "u-wang", "王总", now - 2400, "好的，我明天上午把技术规格图纸发你确认"),
    ];
    for m in &msgs {
        store.ingest_raw_message(m, None).expect("ingest");
    }
    let stored_msgs = store.get_session_messages("sess-client", 20).expect("msgs");
    let owners: HashSet<String> = ["self".to_string(), "我".to_string()].into_iter().collect();

    let (ext, ful) =
        extract_and_reconcile_commitments(&store, &sess, &stored_msgs, &owners, now).expect("extract");
    assert_eq!(ext, 2, "should extract 1 owner + 1 counterparty commitment, skipping negated m1");
    assert_eq!(ful, 0);

    let active = list_commitments(store.raw_conn(), Some("session"), Some("sess-client"), Some("active"), true)
        .expect("list");
    assert!(active.iter().any(|c| c.waiting_on == "owner" && c.text.contains("储能报价单")));
    assert!(active.iter().any(|c| c.waiting_on == "counterparty" && c.text.contains("技术规格图纸")));
    let owner_cmt_id = active
        .iter()
        .find(|c| c.waiting_on == "owner")
        .map(|c| c.commitment_id.clone())
        .expect("owner cmt");

    // Verify causal entity_link created on extraction
    let links_before = get_entity_lineage(store.raw_conn(), "commitment", &owner_cmt_id).expect("lineage");
    assert!(links_before.iter().any(|l| l.relation == "extracted_from" && l.src_id == "m2"));

    // 4. Owner fulfills the promise in chat -> auto-closes as fulfilled + records fulfilled_by link
    store
        .ingest_raw_message(
            &raw_msg("m4", "sess-client", "华东新能源客户群", "self", "我", now - 60, "最新储能报价单已发你了 [文件] storage_quote.pdf"),
            None,
        )
        .expect("ingest fulfill");
    let after_msgs = store.get_session_messages_since("sess-client", now - 120, 10).expect("since");
    let (_ext2, ful2) =
        extract_and_reconcile_commitments(&store, &sess, &after_msgs, &owners, now).expect("reconcile");
    assert_eq!(ful2, 1, "owner fulfillment message must auto-close commitment");

    let radar = get_commitments_radar(&store, true, true, now).expect("radar");
    assert_eq!(radar["counts"]["i_owe"], json!(0));
    assert_eq!(radar["counts"]["waiting_on"], json!(1));
    assert_eq!(radar["counts"]["fulfilled_today"], json!(1));

    let links_after = get_entity_lineage(store.raw_conn(), "commitment", &owner_cmt_id).expect("lineage2");
    assert!(links_after.iter().any(|l| l.relation == "fulfilled_by" && l.src_id == "m4"));
}

#[test]
fn closed_loop_feedback_learning_suppresses_noise_respects_reset_and_locks_family() {
    let db = TempDb::new("feedback");
    let mut store = HybridStore::open(&db.path).expect("open store");
    let now = chrono::Utc::now().timestamp();
    store
        .upsert_session("sess-noisy", "项目日常沟通群", true, 8, true, false)
        .expect("sess");

    // Family feedback MUST NOT store raw plaintext
    let _ = record_feedback_event(
        store.raw_conn(),
        "dismiss",
        "proactive_item",
        "pi-fam-1",
        "sess-fam",
        "family_care",
        "family_inner",
        "妈妈",
        "周六医院体检隐私",
        "收到啦妈妈",
        "好",
        now,
    )
    .expect("fam feedback");
    let fam_dump: String = store
        .raw_conn()
        .query_row(
            "SELECT sender_key || '|' || topic_sig || '|' || original_text || '|' || edited_text
             FROM feedback_events WHERE entity_id = 'pi-fam-1'",
            [],
            |r| r.get(0),
        )
        .expect("dump");
    assert!(!fam_dump.contains("妈妈"));
    assert!(!fam_dump.contains("体检"));

    // 3 dismissals -> demote rule; 5 dismissals -> suppress rule
    for i in 1..=5 {
        let _ = record_feedback_event(
            store.raw_conn(),
            "dismiss",
            "proactive_item",
            &format!("pi-n-{i}"),
            "sess-noisy",
            "order_or_service",
            "customer_delivery",
            "u-noise",
            "常规同步",
            "",
            "",
            now + i,
        )
        .expect("dismiss");
    }
    assert!(is_suppressed_by_feedback(store.raw_conn(), "sess-noisy", "order_or_service", "u-noise").expect("supp"));

    // Suppressed session+kind stops creating new order_or_service proactive items
    store
        .ingest_raw_message(
            &raw_msg("m-sup-1", "sess-noisy", "项目日常沟通群", "u-noise", "老李", now + 20, "请发一下最新报价单看看？"),
            None,
        )
        .expect("ingest");
    let sess = store.get_session("sess-noisy").expect("get").expect("some");
    let created = evaluate_session_proactive_events(&store, &sess, now + 30, false).expect("eval");
    assert_eq!(created, 0, "suppressed (session, kind) must block new noisy alerts");

    // Draft edit removing cliché twice learns ban_phrase and strips it in followup draft
    for i in 1..=2 {
        let _ = record_feedback_event(
            store.raw_conn(),
            "draft_edit",
            "session_draft",
            "sess-noisy",
            "sess-noisy",
            "",
            "customer_delivery",
            "",
            "",
            "这边给你跟进下 报价方案已经整理好了",
            "报价方案已经整理好了",
            now + 40 + i,
        )
        .expect("edit");
    }
    let rules_val = list_learned_rules(store.raw_conn()).expect("rules");
    let rules = rules_val["rules"].as_array().expect("arr");
    assert!(rules.iter().any(|r| r["rule_kind"] == "suppress_proactive"));
    assert!(rules.iter().any(|r| r["rule_kind"] == "ban_phrase" && r["pattern_text"] == "这边给你跟进下"));

    // Resetting suppression rule immediately re-enables alerts
    let supp_id = rules
        .iter()
        .find(|r| r["rule_kind"] == "suppress_proactive")
        .and_then(|r| r["rule_id"].as_str())
        .expect("rule id")
        .to_string();
    assert!(reset_learned_rule(store.raw_conn(), &supp_id, now + 100).expect("reset"));
    assert!(!is_suppressed_by_feedback(store.raw_conn(), "sess-noisy", "order_or_service", "other").expect("after reset"));
}

#[test]
fn manual_reminder_flood_killer_negation_guard_and_events_cursor_isolation() {
    let db = TempDb::new("noise-kill");
    let mut store = HybridStore::open(&db.path).expect("open store");
    let now = chrono::Utc::now().timestamp();

    // 1. Repeated identical manual reminders on the same day coalesce to 1 item
    let r1 = create_manual_reminder(&store, "跟进宁波客户报价确认", None, None, Some(now + 600), now)
        .expect("r1");
    let r2 = create_manual_reminder(&store, "跟进宁波客户报价确认！", None, None, Some(now + 1200), now + 5)
        .expect("r2");
    assert_eq!(r1.item_id, r2.item_id, "same-day duplicate manual reminder must coalesce");

    // 2. Negated inbound message does NOT fire P0 quote alert
    store
        .upsert_session("sess-neg", "客户评估群", true, 5, true, false)
        .expect("sess");
    store
        .ingest_raw_message(
            &raw_msg("m-neg-1", "sess-neg", "客户评估群", "u-c", "周总", now - 10, "先不用报价了，取消吧谢谢"),
            None,
        )
        .expect("ingest");
    let sess = store.get_session("sess-neg").expect("get").expect("some");
    assert_eq!(
        evaluate_session_proactive_events(&store, &sess, now, false).expect("eval neg"),
        0,
        "negated quote phrase must not trigger proactive item"
    );

    // 3. events::scan_business_events MUST NOT overwrite proactive.rs's ingestion cursor
    let before_proactive_cursor = store.get_ingestion_cursor("sess-neg").expect("cur");
    let _ = scan_business_events(&store, now).expect("events scan");
    let after_proactive_cursor = store.get_ingestion_cursor("sess-neg").expect("cur2");
    assert_eq!(before_proactive_cursor, after_proactive_cursor);

    // 4. Non-canned contextual reply for real request
    store
        .ingest_raw_message(
            &raw_msg("m-real-1", "sess-neg", "客户评估群", "u-c", "周总", now + 10, "请核对一下周三宁波港报价单单价"),
            None,
        )
        .expect("ingest real");
    assert_eq!(
        evaluate_session_proactive_events(&store, &sess, now + 20, false).expect("eval real"),
        1
    );
    let open = store.list_proactive_items(None, false, 20).expect("open");
    let real_item = open
        .iter()
        .find(|i| i.session_id == "sess-neg")
        .expect("real item");
    assert!(
        real_item.suggested_reply.contains("宁波港") || real_item.suggested_reply.contains("报价单"),
        "expected contextual draft reply, got: {}",
        real_item.suggested_reply
    );
    assert_ne!(real_item.suggested_reply.trim(), "好 我看一下马上回你");

    // 5. Overdue commitment triggers watchdog reminder
    let _ = upsert_commitment(
        store.raw_conn(),
        &CommitmentUpsertInput {
            commitment_id: None,
            scope_kind: "session".into(),
            scope_id: "sess-neg".into(),
            circle: "customer_delivery".into(),
            kind: "promise".into(),
            text: "提交宁波港船期确认表".into(),
            waiting_on: "owner".into(),
            source_msg_id: "m-real-1".into(),
            evidence_excerpt: "今天提交船期表".into(),
            due_at_ts: Some(now - 300),
            author: "owner".into(),
            pinned: false,
        },
        now - 1000,
    )
    .expect("overdue cmt");
    let watchdog_cnt = evaluate_ambient_watchdogs(&store, now + 30).expect("watchdogs");
    assert!(watchdog_cnt >= 1);
}

#[test]
fn living_memory_supersession_conflict_resolution_cap_lift_dossier_brief_and_focus() {
    let db = TempDb::new("memory-100x");
    let mut store = HybridStore::open(&db.path).expect("open store");
    let now = chrono::Utc::now().timestamp();

    // 1. Lift >48 person cap: seed 55 distinct DM contacts
    for i in 0..55 {
        let sid = format!("dm-contact-{i:02}");
        let name = format!("伙伴{i:02}号");
        store.upsert_session(&sid, &name, false, 2, true, false).expect("dm");
        store
            .ingest_raw_message(
                &raw_msg(&format!("mc-{i}"), &sid, &name, &format!("u-{i}"), &name, now - 100 - i as i64, "预算确认 12万 方案沟通"),
                None,
            )
            .expect("msg");
    }

    // 2. Temporal supersession vs genuine conflict
    store.upsert_session("dm-super", "林总监", false, 2, true, false).expect("dm super");
    store
        .ingest_raw_message(
            &raw_msg("ms-1", "dm-super", "林总监", "u-lin", "林总监", now - 500, "初版报价确认 22万"),
            None,
        )
        .expect("ms1");
    store
        .ingest_raw_message(
            &raw_msg("ms-2", "dm-super", "林总监", "u-lin", "林总监", now - 200, "最新改为最终定版报价 26.8万"),
            None,
        )
        .expect("ms2");

    store.upsert_session("dm-conf", "张总", false, 2, true, false).expect("dm conf");
    store
        .ingest_raw_message(
            &raw_msg("mf-1", "dm-conf", "张总", "u-zhang", "张总", now - 400, "这边方案报价 18万"),
            None,
        )
        .expect("mf1");
    store
        .ingest_raw_message(
            &raw_msg("mf-2", "dm-conf", "张总", "u-zhang", "张总", now - 100, "另一套方案报价 24万"),
            None,
        )
        .expect("mf2");

    // Family session to verify strict privacy lock in brief / dossier / focus
    store.upsert_session("fam-home", "相亲相爱一家人", true, 4, true, false).expect("fam");
    store
        .ingest_raw_message(
            &raw_msg("m-fam-1", "fam-home", "相亲相爱一家人", "u-mom", "妈妈", now - 50, "明天下午3点去医院复查记得带卡？"),
            None,
        )
        .expect("mfam");
    let fam_sess = store.get_session("fam-home").expect("get").expect("some");
    let _ = evaluate_session_proactive_events(&store, &fam_sess, now, false).expect("fam pro");

    let written = synthesize_memories(&store, now).expect("synth");
    assert!(written >= 57, "must lift old 48-person cap, got {written}");

    let all_people = store
        .list_memory_profiles(Some(MemoryEntityKind::Person), "", true, 200)
        .expect("list people");
    assert!(all_people.len() >= 55, "expected >=55 person profiles, got {}", all_people.len());

    // Superseded quote (dm-super) MUST have 0 conflict alerts!
    let lin = all_people.iter().find(|p| p.title == "林总监").expect("lin");
    let lin_alerts = store
        .get_memory_conflict_alerts_stored(&lin.memory_id)
        .expect("lin alerts");
    assert!(
        lin_alerts.is_empty(),
        "temporal supersession ('最新改为') must clear old conflict: {lin_alerts:?}"
    );

    // Genuine conflict (dm-conf) MUST persist conflict alert & emit FactConflict proactive item
    let zhang = all_people.iter().find(|p| p.title == "张总").expect("zhang");
    let zhang_alerts = store
        .get_memory_conflict_alerts_stored(&zhang.memory_id)
        .expect("zhang alerts");
    assert!(!zhang_alerts.is_empty(), "genuine price conflict must populate conflict_alerts_json");
    let fc_items = store.list_proactive_items(None, false, 100).expect("open");
    assert!(
        fc_items
            .iter()
            .any(|i| i.kind == ProactiveKind::FactConflict && i.session_id == "dm-conf"),
        "expected FactConflict proactive item"
    );

    // Resolve conflict -> clears alerts & closes FactConflict card
    let res = resolve_fact_conflict(&store, &zhang.memory_id, None, "最终核定报价 24万", now + 10)
        .expect("resolve");
    assert_eq!(res["ok"], json!(true));
    assert!(
        store
            .get_memory_conflict_alerts_stored(&zhang.memory_id)
            .expect("after resolve")
            .is_empty()
    );

    // 3. Contact dossier returns complete 360 payload and blocks FamilyInner when include_family=false
    let _ = sync_knowledge_graph(store.raw_conn(), now + 15).expect("kg");
    let dossier = build_contact_dossier_data(&store, Some("dm-conf"), None, None, false, now + 20)
        .expect("dossier");
    assert_eq!(dossier["profile"]["title"], json!("张总"));
    assert!(!dossier["suggested_draft"].as_str().unwrap_or("").is_empty());
    assert!(
        build_contact_dossier_data(&store, Some("fam-home"), None, None, false, now + 20).is_err(),
        "FamilyInner dossier must fail-closed when include_family=false"
    );

    // 4. Daily rhythm brief caches locally and strictly strips family_care_local when include_family_local=false
    let brief_local = build_daily_rhythm_brief(&store, "morning", now + 20, true, false).expect("brief local");
    assert!(!brief_local.family_care_local.is_empty());
    let brief_ext = build_daily_rhythm_brief(&store, "morning", now + 20, false, false).expect("brief ext");
    assert!(brief_ext.family_care_local.is_empty());
    assert!(brief_ext.must_decide.iter().all(|i| i.session_id != "fam-home"));

    // 5. Session focus auto-resolves Chinese entity WITHOUT '@' and hides FamilyInner when include_family=false
    let t1 = ground_turn_focus_with_db(
        store.raw_conn(),
        &ConversationFocus::default(),
        "张总最近报价进度怎么样",
        "chief|dm|1",
        false,
        now + 30,
    );
    assert_eq!(t1.focus.entity_ids, vec!["张总".to_string()]);
    assert!(t1.focus.session_ids.iter().any(|s| s == "dm-conf"));

    let t2 = ground_turn_focus_with_db(
        store.raw_conn(),
        &t1.focus,
        "他上次报价多少？",
        "chief|dm|1",
        false,
        now + 60,
    );
    assert_eq!(t2.mode, FocusMode::FollowUp);
    assert!(t2.effective_query.contains("张总"));

    let t_fam = ground_turn_focus_with_db(
        store.raw_conn(),
        &ConversationFocus::default(),
        "相亲相爱一家人明天安排",
        "chief|dm|1",
        false,
        now + 90,
    );
    assert!(
        t_fam.focus.session_ids.is_empty(),
        "family session must not leak into non-family focus"
    );

    // Verify upgraded generate_followup_draft is strictly read-only
    let msg_before: i64 = store
        .raw_conn()
        .query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))
        .expect("cnt");
    let (draft, sources, _) =
        generate_followup_draft(store.raw_conn(), "dm-conf", true, false, now + 100).expect("draft");
    assert!(!draft.is_empty());
    assert!(!sources.is_empty());
    let msg_after: i64 = store
        .raw_conn()
        .query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))
        .expect("cnt2");
    assert_eq!(msg_before, msg_after, "Red Line #1: followup draft must never write messages");
}

#[test]
fn wave2b_rpc_contract_guarded_memory_feedback_loop_and_multi_handoff() {
    let db = TempDb::new("wave2b-rpc");
    let now = chrono::Utc::now().timestamp();
    {
        let mut store = HybridStore::open(&db.path).expect("open");
        store.upsert_session("dm-wang", "王总", false, 2, true, false).expect("dm");
        store.upsert_session("grp-ext", "外部项目群", true, 6, true, false).expect("grp");
        store
            .ingest_raw_message(
                &raw_msg("rw-1", "dm-wang", "王总", "u-wang", "王总", now - 300, "这边初版报价 18万，请明天给我反馈报价确认"),
                None,
            )
            .expect("rw1");
        store
            .ingest_raw_message(
                &raw_msg("rw-2", "dm-wang", "王总", "u-wang", "王总", now - 120, "另一套方案报价 24万，麻烦今天给我确认方案？"),
                None,
            )
            .expect("rw2");
        store
            .ingest_raw_message(
                &raw_msg("rw-3", "dm-wang", "王总", "self", "我", now - 60, "好 我今天下午把最新方案报价发你"),
                None,
            )
            .expect("rw3");
        let _ = synthesize_memories(&store, now).expect("synth");
        let sess = store.get_session("dm-wang").expect("get").expect("some");
        let msgs = store.get_session_messages("dm-wang", 20).expect("msgs");
        let mut owners = HashSet::new();
        owners.insert("self".to_string());
        owners.insert("我".to_string());
        let _ = extract_and_reconcile_commitments(&store, &sess, &msgs, &owners, now).expect("cmts");
    }

    // 1. commitments_radar RPC
    let radar = weslack_core::rpc::dispatch_rpc(
        &db.path,
        "commitments_radar",
        &json!({ "include_fulfilled_today": true }),
    );
    assert_eq!(radar["ok"], json!(true), "commitments_radar failed: {radar}");
    assert!(radar["data"]["counts"]["i_owe"].as_u64().unwrap_or(0) >= 1);

    // 2. get_daily_rhythm_brief RPC
    let brief = weslack_core::rpc::dispatch_rpc(
        &db.path,
        "get_daily_rhythm_brief",
        &json!({ "mode": "auto", "force_refresh": true }),
    );
    assert_eq!(brief["ok"], json!(true), "get_daily_rhythm_brief failed: {brief}");
    assert!(!brief["data"]["headline"].as_str().unwrap_or("").is_empty());

    // 3. get_contact_dossier RPC
    let dossier = weslack_core::rpc::dispatch_rpc(
        &db.path,
        "get_contact_dossier",
        &json!({ "session_id": "dm-wang" }),
    );
    assert_eq!(dossier["ok"], json!(true), "get_contact_dossier failed: {dossier}");
    assert_eq!(dossier["data"]["profile"]["title"], json!("王总"));

    // 4. upsert_memory RPC enforces PersonalOneToOne -> group monotonicity guard
    let wang_mid = dossier["data"]["profile"]["memory_id"]
        .as_str()
        .expect("wang memory_id")
        .to_string();
    let up = weslack_core::rpc::dispatch_rpc(
        &db.path,
        "upsert_memory",
        &json!({
            "memory_id": wang_mid,
            "kind": "person",
            "title": "王总",
            "linked_session_ids": ["dm-wang", "grp-ext"]
        }),
    );
    assert_eq!(up["ok"], json!(true), "upsert_memory failed: {up}");
    let linked = up["data"]["memory"]["linked_session_ids"]
        .as_array()
        .expect("linked_session_ids");
    assert!(
        linked.iter().all(|v| v.as_str() != Some("grp-ext")),
        "upsert_memory RPC must block PersonalOneToOne absorbing group session: {linked:?}"
    );

    // 5. resolve_fact_conflict RPC
    let resolved = weslack_core::rpc::dispatch_rpc(
        &db.path,
        "resolve_fact_conflict",
        &json!({ "memory_id": wang_mid, "winning_claim": "确认方案报价 24万" }),
    );
    assert_eq!(resolved["ok"], json!(true), "resolve_fact_conflict failed: {resolved}");
    assert_eq!(resolved["data"]["ok"], json!(true));

    // 6. Closed-loop feedback via session_draft_save -> learned_rules_list -> reset_learned_rule
    for _ in 0..2 {
        let _ = weslack_core::rpc::dispatch_rpc(
            &db.path,
            "session_draft_save",
            &json!({
                "session_id": "dm-wang",
                "draft_text": "您好，这边给你跟进下报价，方便时回我一声",
                "source_kind": "followup"
            }),
        );
        let _ = weslack_core::rpc::dispatch_rpc(
            &db.path,
            "session_draft_save",
            &json!({
                "session_id": "dm-wang",
                "draft_text": "好 我看下马上回你",
                "source_kind": "manual"
            }),
        );
    }
    let rules = weslack_core::rpc::dispatch_rpc(&db.path, "learned_rules_list", &json!({}));
    assert_eq!(rules["ok"], json!(true), "learned_rules_list failed: {rules}");
    let rule_arr = rules["data"]["rules"].as_array().expect("rules arr");
    assert!(
        !rule_arr.is_empty(),
        "repeated draft edits removing clichés must induce learned ban_phrase rule: {rules}"
    );
    assert!(
        !rule_arr[0]["description"].as_str().unwrap_or("").is_empty(),
        "learned_rules_list must include UI description alias"
    );
    let rid = rule_arr[0]["rule_id"].as_str().expect("rule_id");
    let reset = weslack_core::rpc::dispatch_rpc(
        &db.path,
        "reset_learned_rule",
        &json!({ "rule_id": rid }),
    );
    assert_eq!(reset["ok"], json!(true));
    assert_eq!(reset["data"]["ok"], json!(true));

    // 7. Multi-file agent_handoff_stage RPC (with WESLACK_NO_OSASCRIPT=1)
    let f1 = db.dir.join("quote.pdf");
    let f2 = db.dir.join("spec.txt");
    std::fs::write(&f1, b"%PDF-1.4\n").expect("f1");
    std::fs::write(&f2, b"spec").expect("f2");
    std::env::set_var("WESLACK_NO_OSASCRIPT", "1");
    let handoff = weslack_core::rpc::dispatch_rpc(
        &db.path,
        "agent_handoff_stage",
        &json!({
            "mode": "bundle_handoff",
            "session_id": "dm-wang",
            "text": "好 附件发你核对",
            "file_paths": [f1.to_string_lossy(), f2.to_string_lossy()]
        }),
    );
    assert_eq!(handoff["ok"], json!(true), "agent_handoff_stage failed: {handoff}");
    assert_eq!(handoff["data"]["staged"]["file_count"], json!(2));
}

#[test]
fn wave2b_filehelper_2way_commands_hygiene_dedup_and_daemon_tick_closure() {
    let db = TempDb::new("wave2b-fh-daemon");
    let now = chrono::Utc::now().timestamp();
    {
        let mut store = HybridStore::open(&db.path).expect("open");
        store.upsert_session("filehelper", "文件传输助手", false, 1, true, false).expect("fh");
        store.upsert_session("dm-chen", "陈经理", false, 2, true, false).expect("chen");
        store.upsert_session("fam-priv", "妈妈", false, 2, true, false).expect("fam");
        store.set_session_circle("fam-priv", CircleTier::FamilyInner, None).expect("fam tier");
        store
            .ingest_raw_message(
                &raw_msg("mc-1", "dm-chen", "陈经理", "u-chen", "陈经理", now - 200, "麻烦确认一下宁波港的储能报价方案？"),
                None,
            )
            .expect("mc1");
        store
            .ingest_raw_message(
                &raw_msg("mf-1", "fam-priv", "妈妈", "u-mom", "妈妈", now - 180, "家里银行卡密码别忘了"),
                None,
            )
            .expect("mf1");
        let chen_sess = store.get_session("dm-chen").expect("get").expect("some");
        let _ = evaluate_session_proactive_events(&store, &chen_sess, now - 150, false).expect("pro");
        let fam_sess = store.get_session("fam-priv").expect("get").expect("some");
        let _ = evaluate_session_proactive_events(&store, &fam_sess, now - 150, false).expect("fam pro");

        // Test 1: filehelper "今日简报" -> numbered items, zero FamilyInner leak
        store
            .ingest_raw_message(
                &raw_msg("fh-1", "filehelper", "文件传输助手", "self", "我", now - 100, "今日简报"),
                None,
            )
            .expect("fh1");
    }
    let r1 = weslack_core::personal_brain::process_filehelper_remote_commands(&db.path, now - 90, false, true)
        .expect("fh brief");
    assert_eq!(r1.len(), 1);
    assert!(r1[0].reply_preview.contains("#1"), "expected numbered brief: {}", r1[0].reply_preview);
    assert!(
        !r1[0].reply_preview.contains("银行卡密码") && !r1[0].reply_preview.contains("妈妈"),
        "filehelper brief must never leak FamilyInner: {}",
        r1[0].reply_preview
    );

    // Test 2: filehelper "#1 办妥", natural reminder, and draft staging
    {
        let mut store = HybridStore::open(&db.path).expect("open2");
        store
            .ingest_raw_message(
                &raw_msg("fh-2", "filehelper", "文件传输助手", "self", "我", now - 80, "#1 办妥"),
                None,
            )
            .expect("fh2");
        store
            .ingest_raw_message(
                &raw_msg("fh-3", "filehelper", "文件传输助手", "self", "我", now - 70, "提醒我明天下午3点跟陈经理复盘"),
                None,
            )
            .expect("fh3");
        store
            .ingest_raw_message(
                &raw_msg("fh-4", "filehelper", "文件传输助手", "self", "我", now - 60, "帮我回 陈经理"),
                None,
            )
            .expect("fh4");
    }
    let r2 = weslack_core::personal_brain::process_filehelper_remote_commands(&db.path, now - 50, false, false)
        .expect("fh actions");
    assert_eq!(r2.len(), 3);
    assert!(r2[0].reply_preview.contains("已办妥"), "expected #1 done: {}", r2[0].reply_preview);
    assert!(r2[1].reply_preview.contains("定时提醒"), "expected reminder: {}", r2[1].reply_preview);
    assert!(r2[2].reply_preview.contains("陈经理"), "expected staged draft: {}", r2[2].reply_preview);

    // Verify staged draft persisted in session_drafts
    {
        let store = HybridStore::open(&db.path).expect("open3");
        let staged = weslack_core::ops_engine::get_session_draft(store.raw_conn(), "dm-chen")
            .expect("get draft");
        assert!(staged.is_some(), "filehelper '帮我回 陈经理' must persist session_drafts");
    }

    // Test 3: Retry-safe cursor when recent voice fails to decode (<600s old)
    let cursor_before: String;
    {
        let mut store = HybridStore::open(&db.path).expect("open4");
        cursor_before = store
            .engine_get("filehelper_cmd_cursor")
            .expect("get cursor")
            .unwrap_or_default();
        store
            .ingest_raw_message(
                &RawChatMessage {
                    message_id: "fh-voice-pending".into(),
                    session_id: "filehelper".into(),
                    session_title: "文件传输助手".into(),
                    sender_id: "self".into(),
                    sender_name: "我".into(),
                    timestamp: now - 10,
                    msg_type: "voice".into(),
                    content: "<msg><voicemsg /></msg>".into(),
                    quoted_sender: None,
                    quoted_preview: None,
                    transcript: None,
                    source_channel: "mcp".into(),
                },
                None,
            )
            .expect("fh voice");
    }
    let r3 = weslack_core::personal_brain::process_filehelper_remote_commands(&db.path, now, false, false)
        .expect("fh voice retry");
    assert!(r3.is_empty(), "undecoded recent voice must wait for retry");
    {
        let store = HybridStore::open(&db.path).expect("open5");
        let cursor_after = store
            .engine_get("filehelper_cmd_cursor")
            .expect("get cursor after")
            .unwrap_or_default();
        assert_eq!(
            cursor_before, cursor_after,
            "cursor must NOT advance past recent undecoded media"
        );
    }

    // Test 4: sanitize_personal_agent_database deduplicates manual-reminder & daily-brief floods
    {
        let mut store = HybridStore::open(&db.path).expect("open6");
        for i in 0..3 {
            let dup_rem = weslack_core::models::ProactiveItem {
                item_id: format!("pi-rem-dup-{i}"),
                dedup_key: format!("manual-reminder:dup:{i}"),
                kind: ProactiveKind::ScheduledReminder,
                circle: CircleTier::NetworkNurture,
                priority: weslack_core::models::ProactivePriority::P0Urgent,
                status: ProactiveStatus::Pending,
                session_id: String::new(),
                session_title: "我的定时提醒".into(),
                title: "定时提醒：下午三点开会".into(),
                summary: "重复提醒".into(),
                evidence_excerpt: String::new(),
                suggested_reply: String::new(),
                matched_materials: Vec::new(),
                subscription_id: None,
                due_at_ts: Some(now + 3600),
                remind_at_ts: Some(now + 3600 + i),
                notified_at_ts: None,
                created_at_ts: now - 100 + i,
                updated_at_ts: now - 100 + i,
                waiting_on: "owner".into(),
            };
            let _ = store.upsert_proactive_item(&dup_rem, &[]);
        }
        for i in 0..2 {
            let dup_brief = weslack_core::models::ProactiveItem {
                item_id: format!("pi-brief-dup-{i}"),
                dedup_key: format!("daily-brief:2026-12-2{i}"),
                kind: ProactiveKind::DailyBrief,
                circle: CircleTier::NetworkNurture,
                priority: weslack_core::models::ProactivePriority::P1Important,
                status: ProactiveStatus::Pending,
                session_id: String::new(),
                session_title: "分身简报".into(),
                title: format!("今日简报 {i}"),
                summary: "简报".into(),
                evidence_excerpt: String::new(),
                suggested_reply: String::new(),
                matched_materials: Vec::new(),
                subscription_id: None,
                due_at_ts: None,
                remind_at_ts: Some(now),
                notified_at_ts: None,
                created_at_ts: now - 200 + i,
                updated_at_ts: now - 200 + i,
                waiting_on: "owner".into(),
            };
            let _ = store.upsert_proactive_item(&dup_brief, &[]);
        }
        let hyg = weslack_core::personal_brain::sanitize_personal_agent_database(&mut store, now)
            .expect("sanitize");
        assert!(hyg.resolved_proactive_items >= 3, "expected >=3 deduped items, got {hyg:?}");
        let open = store.list_proactive_items(None, false, 100).expect("open");
        let rem_cnt = open
            .iter()
            .filter(|i| i.title == "定时提醒：下午三点开会")
            .count();
        let brief_cnt = open
            .iter()
            .filter(|i| i.kind == ProactiveKind::DailyBrief)
            .count();
        assert_eq!(rem_cnt, 1, "duplicate manual reminders must collapse to 1");
        assert_eq!(brief_cnt, 1, "duplicate daily briefs must collapse to 1");
    }

    // Test 5: daemon::run_daemon_tick reconciles commitments + throttled KG sync
    {
        let mut store = HybridStore::open(&db.path).expect("open7");
        store
            .ingest_raw_message(
                &raw_msg("mc-2", "dm-chen", "陈经理", "self", "我", now - 5, "好 我今天把最新储能方案发你确认"),
                None,
            )
            .expect("mc2");
    }
    let _tick = weslack_core::daemon::run_daemon_tick(&db.path, now + 10, false, false)
        .expect("daemon tick");
    {
        let store = HybridStore::open(&db.path).expect("open8");
        assert!(
            store
                .engine_get("daemon_kg_last_sync_ts")
                .expect("kg ts")
                .is_some(),
            "daemon tick must trigger throttled KG sync on DB changes"
        );
        let cmts = weslack_core::ops_engine::list_commitments(
            store.raw_conn(),
            Some("session"),
            Some("dm-chen"),
            Some("active"),
            false,
        )
        .expect("list cmts");
        assert!(
            !cmts.is_empty(),
            "daemon tick must extract bidirectional commitments even when session is paused"
        );
    }
}
