//! 真 Personal Agent 核心闭环集成测试：
//! 1. 活体 Markdown 大脑初始化、`SOUL.md` 不可篡改、`USER.md`/`MEMORY.md` 硬字数预算；
//! 2. 自然语言自我配置（记事实 / 改口吻 / 静音群 / 立盯梢 / 标完成承诺 / 存技能）+ 1 键撤销回滚副作用；
//! 3. 静默心跳（`HEARTBEAT_OK` 零骚扰 -> 超期未回触发高信号拍板卡 / 对方已回静默闭环 / 关键词命中）；
//! 4. 闲时睡眠反思算力（14 天口语承诺回填 + 否定词守卫 + 双时态图谱软淘汰 + 100% 保留 `[你亲口说]`）；
//! 5. 统一单输入路由（`nl_config` / `grounded_qa` 零家人泄露 / `deep_delegate`）与非模板化语境拟复。

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use weslack_core::intel_graph::{graph_neighbors, soft_expire_superseded_edges, sync_knowledge_graph};
use weslack_core::living_brain::{
    assemble_frozen_brain_prompt, delete_watcher, ensure_living_brain_bootstrapped,
    evaluate_watchers_heartbeat, get_living_brain_snapshot, list_watchers, run_sleep_time_compute,
    save_living_brain_file, save_local_skill_recipe, undo_brain_revision, upsert_watcher,
    MEMORY_CHAR_BUDGET, OWNER_PROVENANCE_TAG, USER_CHAR_BUDGET,
};
use weslack_core::models::{
    CircleTier, RawChatMessage, WatcherUpsertInput, CHIEF_OF_STAFF_CHAT_ID,
};
use weslack_core::ops_engine::{
    close_commitment, generate_contextual_followup_draft, generate_followup_draft,
    list_commitments, mine_recent_commitments_backfill,
};
use weslack_core::personal_agent_loop::execute_personal_agent_turn;
use weslack_core::storage::HybridStore;

fn temp_db_path(tag: &str) -> (PathBuf, PathBuf) {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("weslack-tpa-{tag}-{nanos}"));
    let db = dir.join("weslack.db");
    (dir, db)
}

fn seed_msg(
    store: &mut HybridStore,
    id: &str,
    sid: &str,
    title: &str,
    sender_id: &str,
    sender_name: &str,
    ts: i64,
    content: &str,
) {
    let raw = RawChatMessage {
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
        source_channel: "mcp".to_string(),
    };
    store
        .ingest_raw_message(&raw, None)
        .expect("ingest message");
}

#[test]
fn living_brain_bootstrap_soul_immutable_and_char_budget_enforced() {
    let (dir, db) = temp_db_path("bootstrap-budget");
    let mut store = HybridStore::open(&db).expect("open store");
    let now_ts = 1_760_000_000;

    store
        .upsert_session("sess-cust-a", "优炜芯项目群", true, 5, true, false)
        .expect("session");
    seed_msg(
        &mut store,
        "m-o1",
        "sess-cust-a",
        "优炜芯项目群",
        "self",
        "Clark",
        now_ts - 600,
        "报价我看过了 明天上午发你最终版",
    );
    seed_msg(
        &mut store,
        "m-o2",
        "sess-cust-a",
        "优炜芯项目群",
        "self",
        "Clark",
        now_ts - 300,
        "收到 合同条款先按这版走",
    );

    ensure_living_brain_bootstrapped(&store, now_ts).expect("bootstrap brain");
    let snap = get_living_brain_snapshot(&store).expect("get snapshot");
    assert_eq!(snap.files.len(), 5);
    let soul_file = snap.files.iter().find(|f| f.key == "soul").expect("soul");
    assert!(soul_file.read_only);
    assert!(
        !soul_file.content.contains("FamilyInner") && !soul_file.content.contains("**"),
        "SOUL.md must stay plain Chinese without internal enum or raw ** markers"
    );
    assert!(snap.files.iter().any(|f| f.key == "user" && !f.read_only));
    assert!(snap.files.iter().any(|f| f.key == "memory" && !f.read_only));
    assert!(snap.files.iter().any(|f| f.key == "rules" && !f.read_only));
    assert!(snap.files.iter().any(|f| f.key == "routines" && !f.read_only));

    // SOUL.md 严禁被修改
    let soul_err = save_living_brain_file(&store, "soul", "覆盖宪章", "owner", "恶意测试", now_ts);
    assert!(soul_err.is_err(), "SOUL.md must be strictly immutable");

    // USER.md 超过 2,000 字上限必须被硬拒绝
    let too_long_user = "偏".repeat(USER_CHAR_BUDGET + 10);
    let budget_err = save_living_brain_file(&store, "user", &too_long_user, "owner", "超限", now_ts);
    assert!(budget_err.is_err(), "USER.md char budget must be enforced");

    // MEMORY.md 超过 4,000 字上限必须被硬拒绝
    let too_long_mem = "记".repeat(MEMORY_CHAR_BUDGET + 10);
    let mem_err = save_living_brain_file(&store, "memory", &too_long_mem, "owner", "超限", now_ts);
    assert!(mem_err.is_err(), "MEMORY.md char budget must be enforced");

    // 冻结提示词必须包含 5 份活体大脑核心区段与隐私隔离提示
    let prompt = assemble_frozen_brain_prompt(&store, false);
    assert!(prompt.contains("[SOUL · 身份与红线]"));
    assert!(prompt.contains("[USER · 主理人画像与说话口吻]"));
    assert!(prompt.contains("[MEMORY · 精选长期记忆]"));
    assert!(prompt.contains("[PRIVACY · 家人隔离]"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn nl_self_config_mutations_and_one_click_undo_rollback_side_effects() {
    let (dir, db) = temp_db_path("nl-config-undo");
    let store = HybridStore::open(&db).expect("open store");
    let now_ts = 1_760_010_000;

    store
        .upsert_session("sess-noise-1", "华东吹水闲聊群", true, 48, true, false)
        .expect("noise group");
    store
        .upsert_session("sess-zhang", "张总-采购对接", false, 2, true, false)
        .expect("zhang session");

    // 1. 自然语言记住事实 -> 写入 MEMORY.md 并打 [你亲口说] -> 一键撤销恢复
    let t_mem = execute_personal_agent_turn(
        &store,
        "记住张总下周三飞上海，优先约上午见面",
        None,
        "owner",
        now_ts,
    )
    .expect("remember fact");
    assert_eq!(t_mem.route, "nl_config");
    let mem_receipt = t_mem.diff_receipt.expect("memory diff receipt");
    assert_eq!(mem_receipt.file_key, "memory");
    assert_eq!(mem_receipt.char_budget, MEMORY_CHAR_BUDGET);
    assert!(mem_receipt.can_undo);

    // 1B. 沟通风格偏好（「记住我喜欢简短直接回复，不要套话」）精准归入 USER.md（关于我）
    let t_pref = execute_personal_agent_turn(
        &store,
        "记住我喜欢简短直接回复，不要套话",
        None,
        "owner",
        now_ts + 2,
    )
    .expect("user pref");
    assert_eq!(t_pref.route, "nl_config");
    let pref_receipt = t_pref.diff_receipt.expect("user pref receipt");
    assert_eq!(pref_receipt.file_key, "user");
    assert_eq!(pref_receipt.char_budget, USER_CHAR_BUDGET);
    undo_brain_revision(&store, &pref_receipt.revision_id, now_ts + 3).expect("undo pref");
    let snap1 = get_living_brain_snapshot(&store).expect("snap1");
    let mem_content = &snap1
        .files
        .iter()
        .find(|f| f.key == "memory")
        .expect("mem file")
        .content;
    assert!(mem_content.contains("张总下周三飞上海"));
    assert!(mem_content.contains(OWNER_PROVENANCE_TAG));

    let (restored_key, _) = undo_brain_revision(&store, &mem_receipt.revision_id, now_ts + 5)
        .expect("undo memory");
    assert_eq!(restored_key, "memory");
    let snap1_after = get_living_brain_snapshot(&store).expect("snap1 after");
    let mem_after = &snap1_after
        .files
        .iter()
        .find(|f| f.key == "memory")
        .expect("mem file")
        .content;
    assert!(!mem_after.contains("张总下周三飞上海"));

    // 2. 自然语言静音群 -> 改 RULES.md 且置 sessions.proactive_muted = 1 -> 撤销同时恢复 proactive_muted = 0
    let t_mute = execute_personal_agent_turn(
        &store,
        "以后华东吹水闲聊群别烦我",
        None,
        "owner",
        now_ts + 10,
    )
    .expect("mute group");
    assert_eq!(t_mute.route, "nl_config");
    assert!(t_mute.pulse_refresh_needed);
    let mute_receipt = t_mute.diff_receipt.expect("mute diff receipt");
    assert_eq!(mute_receipt.file_key, "rules");
    assert!(
        store
            .get_session("sess-noise-1")
            .expect("get sess")
            .expect("exists")
            .proactive_muted
    );

    undo_brain_revision(&store, &mute_receipt.revision_id, now_ts + 15).expect("undo mute");
    assert!(
        !store
            .get_session("sess-noise-1")
            .expect("get sess")
            .expect("exists")
            .proactive_muted,
        "undoing mute revision must also restore sessions.proactive_muted = 0"
    );

    // 2B. 「别再报这类提醒：<群名>」必须立即静音该会话并收口同群剩余待拍板卡，且撤销可还原静音状态
    let t_suppress = execute_personal_agent_turn(
        &store,
        "别再报这类提醒：华东吹水闲聊群（紧急待复）",
        None,
        "owner",
        now_ts + 17,
    )
    .expect("suppress kind");
    assert_eq!(t_suppress.route, "nl_config");
    let sup_receipt = t_suppress.diff_receipt.expect("suppress diff receipt");
    assert!(
        store
            .get_session("sess-noise-1")
            .expect("get sess")
            .expect("exists")
            .proactive_muted,
        "suppressing a session's alerts must mute it immediately so a 2nd card does not pop up"
    );
    undo_brain_revision(&store, &sup_receipt.revision_id, now_ts + 18).expect("undo suppress");
    assert!(
        !store
            .get_session("sess-noise-1")
            .expect("get sess")
            .expect("exists")
            .proactive_muted
    );

    // 3. 自然语言建盯梢守望者 -> 写入 agent_watchers + ROUTINES.md -> 撤销同步删除 watcher
    let t_watch = execute_personal_agent_turn(
        &store,
        "帮我盯着张总-采购对接明天下午5点前有没有回报价",
        None,
        "owner",
        now_ts + 20,
    )
    .expect("create watcher");
    assert_eq!(t_watch.route, "nl_config");
    let w_receipt = t_watch.diff_receipt.expect("watcher receipt");
    assert_eq!(w_receipt.file_key, "routines");
    let watchers = list_watchers(store.raw_conn()).expect("list watchers");
    assert_eq!(watchers.len(), 1);
    assert_eq!(watchers[0].kind, "no_reply_by");
    assert_eq!(watchers[0].target_session_id, "sess-zhang");

    undo_brain_revision(&store, &w_receipt.revision_id, now_ts + 25).expect("undo watcher");
    assert!(
        list_watchers(store.raw_conn()).expect("watchers after undo").is_empty(),
        "undoing watcher creation must remove the watcher row"
    );

    // 4. 技能沉淀 + 路径穿越防护
    let t_skill = execute_personal_agent_turn(
        &store,
        "把每周汇总客户询盘并核对价格存成技能",
        None,
        "owner",
        now_ts + 30,
    )
    .expect("save skill");
    assert_eq!(t_skill.route, "nl_config");
    let bad_slug = save_local_skill_recipe(&store, "../escape", "恶意", "内容", &[], now_ts);
    assert!(bad_slug.is_err(), "skill slug must reject path traversal");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn watchers_heartbeat_is_silent_by_default_triggers_overdue_and_resolves_on_reply() {
    let (dir, db) = temp_db_path("heartbeat");
    let mut store = HybridStore::open(&db).expect("open store");
    let now_ts = 1_760_020_000;

    store
        .upsert_session("sess-client-1", "王总-报价跟进", false, 2, true, false)
        .expect("client 1");
    store
        .upsert_session("sess-client-2", "李总-合同盖章", false, 2, true, false)
        .expect("client 2");

    // 守望 1：截止在 1 小时后，目前尚未到期 -> 必须返回 HEARTBEAT_OK（0 触发）
    let (w1, _) = upsert_watcher(
        &store,
        WatcherUpsertInput {
            watcher_id: None,
            title: "王总回报价".to_string(),
            kind: "no_reply_by".to_string(),
            target_session_id: Some("sess-client-1".to_string()),
            target_name: Some("王总-报价跟进".to_string()),
            condition_text: "王总是否回复最新报价单".to_string(),
            schedule_expr: None,
            due_at_ts: Some(now_ts + 3600),
            enabled: Some(true),
        },
        "owner",
        now_ts,
    )
    .expect("w1");

    let hb_quiet = evaluate_watchers_heartbeat(&store, now_ts + 600).expect("quiet hb");
    assert_eq!(hb_quiet.status, "HEARTBEAT_OK");
    assert_eq!(hb_quiet.triggered_count, 0);

    // 到期后仍未回复 -> 触发 1 张高信号拍板卡
    let hb_due = evaluate_watchers_heartbeat(&store, now_ts + 3660).expect("due hb");
    assert_eq!(hb_due.status, "TRIGGERED");
    assert_eq!(hb_due.triggered_count, 1);
    assert_eq!(hb_due.triggered_watcher_ids, vec![w1.watcher_id.clone()]);
    assert_eq!(hb_due.created_item_ids.len(), 1);

    // 守望 2：对方已回复 -> 心跳静默自动闭环（零打扰 HEARTBEAT_OK）
    let (w2, _) = upsert_watcher(
        &store,
        WatcherUpsertInput {
            watcher_id: None,
            title: "李总回合同".to_string(),
            kind: "no_reply_by".to_string(),
            target_session_id: Some("sess-client-2".to_string()),
            target_name: Some("李总-合同盖章".to_string()),
            condition_text: "李总盖章回传".to_string(),
            schedule_expr: None,
            due_at_ts: Some(now_ts + 7200),
            enabled: Some(true),
        },
        "owner",
        now_ts + 4000,
    )
    .expect("w2");
    seed_msg(
        &mut store,
        "m-li-reply",
        "sess-client-2",
        "李总-合同盖章",
        "wxid-li",
        "李总",
        now_ts + 4500,
        "盖章扫描件发你邮箱了，请查收",
    );
    let hb_resolved = evaluate_watchers_heartbeat(&store, now_ts + 7500).expect("resolved hb");
    assert_eq!(hb_resolved.status, "HEARTBEAT_OK");
    assert_eq!(hb_resolved.triggered_count, 0);
    let watchers = list_watchers(store.raw_conn()).expect("watchers");
    let w2_after = watchers
        .iter()
        .find(|w| w.watcher_id == w2.watcher_id)
        .expect("w2 row");
    assert_eq!(w2_after.status, "resolved");

    // 删除守望者
    assert!(delete_watcher(&store, &w1.watcher_id, now_ts + 7600).expect("delete w1"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn sleep_time_compute_mines_colloquial_commitments_expires_kg_edges_and_preserves_owner_memory() {
    let (dir, db) = temp_db_path("sleep-compute");
    let mut store = HybridStore::open(&db).expect("open store");
    let now_ts = 1_760_050_000;

    store
        .upsert_session("sess-deal", "华兴科技对接群", true, 4, true, false)
        .expect("deal sess");
    // 主理人口语承诺 + 客户口语承诺 + 明确取消句（必须被否定词/取消守卫拦截）
    seed_msg(
        &mut store,
        "m-c1",
        "sess-deal",
        "华兴科技对接群",
        "self",
        "Clark",
        now_ts - 86_400,
        "好 明天发你更新后的整机报价方案",
    );
    seed_msg(
        &mut store,
        "m-c2",
        "sess-deal",
        "华兴科技对接群",
        "wxid-chen",
        "陈总监",
        now_ts - 43_200,
        "收到 确认好通知您 这边下周给您反馈最终采购量",
    );
    seed_msg(
        &mut store,
        "m-c3-neg",
        "sess-deal",
        "华兴科技对接群",
        "self",
        "Clark",
        now_ts - 3_600,
        "那个旧方案先不用发了 取消吧",
    );

    // 先由主理人亲口记住一条重要事实
    let rem = execute_personal_agent_turn(
        &store,
        "记住华兴科技财务每月25号统一对账打款",
        None,
        "owner",
        now_ts - 100,
    )
    .expect("owner remember");
    assert_eq!(rem.route, "nl_config");

    // 跑 Sleep-Time Compute：应挖出 2 条口语承诺（排除取消句）、保留 100% [你亲口说]、文案无技术黑话
    let report = run_sleep_time_compute(&store, true, now_ts).expect("sleep compute");
    assert!(report.ok);
    assert!(!report.skipped);
    assert!(!report.summary.contains("软淘汰"));
    assert_eq!(report.commitments_mined, 2);

    let active_cmts = list_commitments(store.raw_conn(), None, None, Some("active"), false)
        .expect("list active cmts");
    assert_eq!(active_cmts.len(), 2);
    assert!(active_cmts.iter().any(|c| c.waiting_on == "owner"));
    assert!(active_cmts.iter().any(|c| c.waiting_on == "counterparty"));

    // 确认 [你亲口说] 100% 未被闲时整理抹掉
    let snap = get_living_brain_snapshot(&store).expect("snap after sleep");
    let mem_text = &snap
        .files
        .iter()
        .find(|f| f.key == "memory")
        .expect("memory file")
        .content;
    assert!(mem_text.contains("华兴科技财务每月25号统一对账打款"));
    assert!(mem_text.contains(OWNER_PROVENANCE_TAG));

    // 双时态 KG 软淘汰验证：先同步图谱产生 commitment_in 边 -> 履约关闭承诺 -> 软淘汰边 -> 邻域不再返回失效边，但库内保留 invalid_at_ts 审计
    sync_knowledge_graph(store.raw_conn(), now_ts).expect("sync kg");
    let target_cmt = &active_cmts[0];
    close_commitment(
        store.raw_conn(),
        &target_cmt.commitment_id,
        "fulfilled",
        "done_test",
        now_ts + 60,
    )
    .expect("close cmt");
    let expired = soft_expire_superseded_edges(store.raw_conn(), now_ts + 120)
        .expect("soft expire edges");
    assert!(expired >= 1, "fulfilled commitment edge must be soft-expired");

    let hood = graph_neighbors(
        store.raw_conn(),
        Some(&format!("commitment:{}", target_cmt.commitment_id)),
        None,
        &[],
        1,
        false,
        true,
        20,
    )
    .expect("graph neighbors");
    assert!(
        hood.edges.is_empty(),
        "soft-expired edge must be excluded from active graph_neighbors"
    );

    // 直接验证回填函数幂等（重复跑不重复挖出同一批）
    let (re_mined, _) = mine_recent_commitments_backfill(&store, 14, now_ts + 200).expect("remine");
    assert_eq!(re_mined, 0);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn unified_loop_routes_qa_delegate_and_drafts_are_contextual_not_canned() {
    std::env::set_var("WESLACK_BRAIN_MODE", "deterministic");
    let (dir, db) = temp_db_path("routes-drafts");
    let mut store = HybridStore::open(&db).expect("open store");
    let now_ts = 1_760_060_000;

    store
        .upsert_session("sess-quote", "星河设备采购", false, 2, true, false)
        .expect("quote sess");
    store
        .upsert_session("sess-contract", "海川物流合同", false, 2, true, false)
        .expect("contract sess");
    store
        .upsert_session("sess-family", "一家人小群", true, 4, true, false)
        .expect("family sess");
    store
        .set_session_circle("sess-family", CircleTier::FamilyInner, None)
        .expect("set family circle");

    seed_msg(
        &mut store,
        "mq-1",
        "sess-quote",
        "星河设备采购",
        "wxid-q",
        "周经理",
        now_ts - 600,
        "你好，工业相机 50 台含税单价报价能给到多少？",
    );
    seed_msg(
        &mut store,
        "mc-1",
        "sess-contract",
        "海川物流合同",
        "wxid-c",
        "赵总监",
        now_ts - 500,
        "最新版年度运输合同条款发你了，请核对盖章页",
    );
    seed_msg(
        &mut store,
        "mf-1",
        "sess-family",
        "一家人小群",
        "wxid-fam",
        "家人",
        now_ts - 400,
        "周六家里私密聚餐暗号FAMILY_SECRET_9988",
    );

    // 1. 深度多步任务路由 -> deep_delegate
    let del = execute_personal_agent_turn(
        &store,
        "帮我写一份给星河设备的完整报价单文档",
        None,
        "owner",
        now_ts,
    )
    .expect("delegate turn");
    assert_eq!(del.route, "deep_delegate");
    assert_eq!(
        del.delegated_chat_id.as_deref(),
        Some(CHIEF_OF_STAFF_CHAT_ID)
    );

    // 2. 跨全微信取证问答 -> grounded_qa，带原话引用且绝不泄露家人私密内容
    let qa = execute_personal_agent_turn(&store, "星河设备周经理最近问了什么报价？", None, "owner", now_ts)
        .expect("qa turn");
    assert_eq!(qa.route, "grounded_qa");
    let inv = qa.investigation.expect("investigation report");
    assert!(!inv.citations.is_empty());
    assert!(qa.reply_text.contains("周经理") || qa.reply_text.contains("星河设备"));
    assert!(!qa.reply_text.contains("FAMILY_SECRET_9988"));

    let fam_qa = execute_personal_agent_turn(&store, "周六家里私密聚餐有什么安排？", None, "owner", now_ts)
        .expect("family isolation qa");
    let fam_inv = fam_qa.investigation.expect("family investigation");
    assert!(
        fam_inv.citations.is_empty(),
        "FamilyInner messages must never appear in grounded_qa citations"
    );
    assert!(!fam_qa.reply_text.contains("FAMILY_SECRET_9988"));

    // 3. 语境拟复必须针对具体消息生成不同内容，杜绝相同 10 字死模板
    let (draft_quote, _, _) =
        generate_followup_draft(store.raw_conn(), "sess-quote", true, false, now_ts)
            .expect("quote draft");
    let (draft_contract, _, _) =
        generate_contextual_followup_draft(&store, "sess-contract", false, now_ts)
            .expect("contract draft");
    assert_ne!(draft_quote, draft_contract);
    assert!(draft_quote.contains("报价"), "quote draft was: {draft_quote}");
    assert!(
        draft_contract.contains("合同") || draft_contract.contains("条款"),
        "contract draft was: {draft_contract}"
    );

    std::env::remove_var("WESLACK_BRAIN_MODE");
    let _ = fs::remove_dir_all(&dir);
}
