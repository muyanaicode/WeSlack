//! Wave 1 · P0-1 销售回复大脑核心升级端到端验证测试：
//! 1. `#1..#N` 会话内连续消息编号 + `#37` 标 `QuoteCollapsed` / `ImageEncrypted` 反幻觉透传；
//! 2. `memory.rs` 金额正则全量抽取（`2w`/`4w`/`20万`/`5k`/`1.5万`/`¥`/`$`）+ 跨消息报价矛盾预警（`#21` vs `#22`）；
//! 3. `audit_reply_commitments` 确定性承诺词红警与纯共情放行；
//! 4. 150 条长聊天 6 维履约欠账收拢 + 模糊交期（「本月/尽快」）纠偏；
//! 5. `DualStrategyReplyBundle` 序列化/反序列化向后兼容、外贸双语「中文意思」与 RPC 严格只读验证。

use serde_json::json;
use std::time::{SystemTime, UNIX_EPOCH};
use weslack_core::memory::{detect_fact_conflicts, extract_all_amounts};
use weslack_core::models::{DegradationKind, DualStrategyReplyBundle, RawChatMessage};
use weslack_core::ops_engine::{
    build_contextual_reply_prompt, build_numbered_session_transcript,
    generate_dual_strategy_replies,
};
use weslack_core::rpc::dispatch_rpc;
use weslack_core::sales_audit::{
    audit_fulfillment_debts, audit_reply_commitments, audit_session_transcript,
    detect_cross_message_price_conflicts, DEFAULT_SALES_AUDIT_WINDOW,
};
use weslack_core::storage::HybridStore;

struct TempDbGuard {
    dir: std::path::PathBuf,
    db_path: std::path::PathBuf,
}

impl TempDbGuard {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "weslack-p01-{tag}-{}-{nanos}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let db_path = dir.join("weslack.db");
        Self { dir, db_path }
    }
}

impl Drop for TempDbGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn raw_msg(
    session_id: &str,
    session_title: &str,
    idx: usize,
    sender_id: &str,
    sender_name: &str,
    ts: i64,
    msg_type: &str,
    content: &str,
) -> RawChatMessage {
    RawChatMessage {
        message_id: format!("m-{session_id}-{idx:03}"),
        session_id: session_id.to_string(),
        session_title: session_title.to_string(),
        sender_id: sender_id.to_string(),
        sender_name: sender_name.to_string(),
        timestamp: ts,
        msg_type: msg_type.to_string(),
        content: content.to_string(),
        quoted_sender: None,
        quoted_preview: None,
        transcript: None,
        source_channel: "wechat_vault".to_string(),
    }
}

#[test]
fn test_price_regex_and_cross_message_conflict_21_vs_22() {
    // 1. 单条消息内全量抽取与中英文简写归一化
    let a21 = extract_all_amounts("方案A和B分别是2w和4w，另加5k运费");
    let keys_21: Vec<&str> = a21.iter().map(|x| x.normalized_key.as_str()).collect();
    assert_eq!(keys_21, vec!["CNY:20000", "CNY:40000", "CNY:5000"]);

    let a22 = extract_all_amounts("直接4万和20万，美金按$1.5k或USD 1500算，另含1.5万开发费与¥268,000");
    let keys_22: Vec<&str> = a22.iter().map(|x| x.normalized_key.as_str()).collect();
    assert_eq!(
        keys_22,
        vec![
            "CNY:40000",
            "CNY:200000",
            "USD:1500",
            "USD:1500",
            "CNY:15000",
            "CNY:268000"
        ]
    );

    // 2. 非金额单位（2week / 5kg / 4watt / v2w）零误报
    assert!(extract_all_amounts("交期2week，单箱5kg，功率4watt，固件v2w").is_empty());

    // 3. 等价写法（2w vs 2万）不误报冲突，真实差异（2w和4w vs 4万和20万）精准报警
    assert!(detect_fact_conflicts(&["报价 2w".to_string(), "确认 2万".to_string()]).is_empty());
    let mem_conflicts = detect_fact_conflicts(&[
        "第一版报价2w和4w".to_string(),
        "第二版写成了4万和20万".to_string(),
    ]);
    assert_eq!(mem_conflicts.len(), 1);
    assert!(mem_conflicts[0].contains("多版本金额口径"));

    // 4. 真实 SQLite 会话内 #21("2w和4w") vs #22("4万和20万") 实时跨消息矛盾预警
    let guard = TempDbGuard::new("price-conflict");
    let mut store = HybridStore::open(&guard.db_path).expect("open store");
    store
        .upsert_session("cust-quote", "星河五金采购群", true, 4, true, false)
        .expect("upsert");

    let base_ts = 1_796_100_000i64;
    for i in 1..=25 {
        let (sid, sname, text) = match i {
            21 => ("u-buyer", "陈总", "刚才说的两档是2w和4w对吧"),
            22 => ("u-buyer", "陈总", "不对，我这边记成直接4万和20万了"),
            _ => ("u-buyer", "陈总", "收到，继续核对需求细节"),
        };
        store
            .ingest_raw_message(
                &raw_msg("cust-quote", "星河五金采购群", i, sid, sname, base_ts + (i as i64) * 30, "text", text),
                None,
            )
            .expect("ingest");
    }

    let transcript = build_numbered_session_transcript(&store, "cust-quote", 150).expect("transcript");
    assert_eq!(transcript.len(), 25);
    assert_eq!(transcript[20].seq_no, 21);
    assert_eq!(transcript[21].seq_no, 22);

    let conflicts = detect_cross_message_price_conflicts(&transcript);
    assert_eq!(conflicts.len(), 1, "expected exactly 1 conflict between #21 and #22: {conflicts:?}");
    assert_eq!(conflicts[0].seq_a, 21);
    assert_eq!(conflicts[0].seq_b, 22);
    assert!(conflicts[0].summary.contains("#21"));
    assert!(conflicts[0].summary.contains("#22"));
    assert!(conflicts[0].summary.contains("人工确认"));

    let bundle = generate_dual_strategy_replies(
        &store,
        "cust-quote",
        None,
        None,
        false,
        false,
        base_ts + 2000,
    )
    .expect("dual bundle");
    assert_eq!(bundle.price_conflicts.len(), 1);
    assert_eq!(bundle.strategies.len(), 2);
    let clarify = bundle
        .strategies
        .iter()
        .find(|s| s.strategy_id == "clarify_first")
        .expect("clarify strategy");
    assert!(clarify.reply.contains("#21") && clarify.reply.contains("#22"));
    assert!(bundle
        .meta_recommendation
        .as_deref()
        .unwrap_or("")
        .contains("#21"));
}

#[test]
fn test_quote_collapsed_and_image_encrypted_anti_hallucination_in_prompt_and_bundle() {
    let guard = TempDbGuard::new("unseen-ref");
    let mut store = HybridStore::open(&guard.db_path).expect("open store");
    store
        .upsert_session("cust-quote-ref", "华东外贸对接", false, 2, true, false)
        .expect("upsert");

    let base_ts = 1_796_200_000i64;
    for i in 1..=40 {
        let msg = match i {
            37 => raw_msg(
                "cust-quote-ref",
                "华东外贸对接",
                i,
                "u-client",
                "林总",
                base_ts + (i as i64) * 20,
                "quote",
                "按这条发了吗？",
            ),
            38 => raw_msg(
                "cust-quote-ref",
                "华东外贸对接",
                i,
                "u-client",
                "林总",
                base_ts + (i as i64) * 20,
                "image",
                "enc_9981.dat",
            ),
            _ => raw_msg(
                "cust-quote-ref",
                "华东外贸对接",
                i,
                "u-client",
                "林总",
                base_ts + (i as i64) * 20,
                "text",
                "同步一下常规进度",
            ),
        };
        store.ingest_raw_message(&msg, None).expect("ingest");
    }

    let transcript =
        build_numbered_session_transcript(&store, "cust-quote-ref", 150).expect("transcript");
    assert_eq!(transcript.len(), 40);
    assert_eq!(transcript[36].seq_no, 37);
    assert_eq!(transcript[36].degradation, DegradationKind::QuoteCollapsed);
    assert!(transcript[36].invisible_notice.is_some());
    assert_eq!(transcript[37].seq_no, 38);
    assert_eq!(transcript[37].degradation, DegradationKind::ImageEncrypted);
    assert!(transcript[37].invisible_notice.is_some());

    let audit = audit_session_transcript("cust-quote-ref", &transcript);
    assert!(audit
        .unseen_references
        .iter()
        .any(|u| u.seq_no == 37 && u.kind == DegradationKind::QuoteCollapsed));
    assert!(audit
        .unseen_references
        .iter()
        .any(|u| u.seq_no == 38 && u.kind == DegradationKind::ImageEncrypted));

    let session = store.get_session("cust-quote-ref").unwrap().unwrap();
    let (sys_prompt, user_prompt) =
        build_contextual_reply_prompt(&session, &transcript, &audit, "简短直接，少客套", None);
    assert!(
        sys_prompt.contains("记录里看不到/未知") && sys_prompt.contains("严禁脑补"),
        "system prompt must contain explicit anti-hallucination rule: {sys_prompt}"
    );
    assert!(
        user_prompt.contains("#37") && user_prompt.contains("不可见警告"),
        "user prompt must pass through #37 unseen notice: {user_prompt}"
    );
    assert!(user_prompt.contains("#38"), "user prompt must include #38 encrypted image");

    let bundle = generate_dual_strategy_replies(
        &store,
        "cust-quote-ref",
        None,
        None,
        false,
        false,
        base_ts + 5000,
    )
    .expect("bundle");
    assert!(bundle.unseen_references.iter().any(|u| u.seq_no == 37));
    let clarify = bundle
        .strategies
        .iter()
        .find(|s| s.strategy_id == "clarify_first")
        .expect("clarify");
    assert!(
        clarify.reply.contains("#37") && clarify.reply.contains("看不到"),
        "clarify reply should explicitly avoid hallucinating #37: {}",
        clarify.reply
    );
}

#[test]
fn test_audit_reply_commitments_zh_en_and_empathy_pass() {
    // 1. 中文软硬承诺词精准命中
    let (zh_warns, zh_note) =
        audit_reply_commitments("好的，今天安排财务处理，保证本周一定发货，立刻同步单号");
    assert!(zh_note.is_none());
    let zh_phrases: Vec<&str> = zh_warns.iter().map(|w| w.trigger_phrase.as_str()).collect();
    for expected in ["今天", "保证", "本周", "一定发货", "立刻"] {
        assert!(
            zh_phrases.contains(&expected),
            "missing expected commitment phrase `{expected}` in {zh_phrases:?}"
        );
    }
    let today_warn = zh_warns
        .iter()
        .find(|w| w.trigger_phrase == "今天")
        .expect("today warning");
    assert_eq!(
        today_warn.warning_text,
        "注意：回复里的「今天」是承诺，发之前请确认真能按时处理"
    );

    // 2. 英文承诺词精准命中
    let (en_warns, en_note) = audit_reply_commitments(
        "We guarantee delivery tomorrow and will handle the refund immediately.",
    );
    assert!(en_note.is_none());
    let en_phrases: Vec<&str> = en_warns.iter().map(|w| w.trigger_phrase.as_str()).collect();
    for expected in ["guarantee", "tomorrow", "immediately", "refund"] {
        assert!(
            en_phrases.contains(&expected),
            "missing expected English phrase `{expected}` in {en_phrases:?}"
        );
    }

    // 3. 模糊交期提醒
    let (vague_warns, _) = audit_reply_commitments("这批货我们本月尽量安排，尽快给你消息");
    assert!(vague_warns.iter().any(|w| w.trigger_phrase == "本月"));
    assert!(vague_warns.iter().any(|w| w.trigger_phrase == "尽快"));

    // 4. 纯共情无承诺话术放行
    let (empathy_warns, empathy_note) =
        audit_reply_commitments("理解你的担心，确实让你久等了，我先向仓库核实清楚后再同步你");
    assert!(
        empathy_warns.is_empty(),
        "pure empathy reply should have zero warnings: {empathy_warns:?}"
    );
    assert_eq!(
        empathy_note.as_deref(),
        Some("本条不含具体交期或价格承诺")
    );

    // 5. 显式否定语境不误报
    let (neg_warns, _) = audit_reply_commitments("目前暂不保证具体到货日，核实清楚再确认");
    assert!(
        neg_warns.iter().all(|w| w.trigger_phrase != "保证"),
        "negated phrase should not falsely trigger guarantee alert: {neg_warns:?}"
    );
}

#[test]
fn test_long_window_150_messages_six_dimension_fulfillment_debts() {
    let guard = TempDbGuard::new("fulfillment-150");
    let mut store = HybridStore::open(&guard.db_path).expect("open store");
    store
        .upsert_session("cust-fulfill", "欧美大客户跟单群", true, 5, true, false)
        .expect("upsert");

    let base_ts = 1_796_300_000i64;
    for i in 1..=150 {
        let (msg_type, content) = match i {
            12 => ("text", "之前说本月发货，到现在已经延期一周了"),
            36 => ("text", "交期到底什么时候能出货？别再只说尽快了"),
            67 => ("text", "请发一下外箱装箱尺寸、毛重净重和总方数CBM"),
            97 => ("text", "产品缺图，还差正面实拍照片和最新规格书图纸"),
            101 => ("text", "上周送去做的防水IP68测试和样品检验结果一直没回复"),
            105 => ("text", "你给的物流货代电话打不通，单号和清关联系方式麻烦重发"),
            109 => ("text", "这个月发票额度够吗？尾款水单和开票资料什么时候对账"),
            _ => ("text", "日常沟通确认常规事项"),
        };
        store
            .ingest_raw_message(
                &raw_msg(
                    "cust-fulfill",
                    "欧美大客户跟单群",
                    i,
                    "u-buyer",
                    "周总",
                    base_ts + (i as i64) * 60,
                    msg_type,
                    content,
                ),
                None,
            )
            .expect("ingest 150");
    }

    let transcript = build_numbered_session_transcript(
        &store,
        "cust-fulfill",
        DEFAULT_SALES_AUDIT_WINDOW,
    )
    .expect("transcript 150");
    assert_eq!(transcript.len(), 150);

    let debts = audit_fulfillment_debts(&transcript);
    let dims: Vec<&str> = debts.iter().map(|d| d.dimension.as_str()).collect();
    for expected_dim in [
        "delivery_delay",
        "packing_spec",
        "missing_media",
        "unanswered_test",
        "logistics_contact",
        "invoice_payment",
    ] {
        assert!(
            dims.contains(&expected_dim),
            "missing fulfillment dimension `{expected_dim}` in {dims:?}"
        );
    }

    let delay = debts
        .iter()
        .find(|d| d.dimension == "delivery_delay")
        .expect("delivery_delay");
    assert!(delay.seq_nos.contains(&12) && delay.seq_nos.contains(&36));
    assert!(
        delay.guidance.as_deref().unwrap_or("").contains("本月"),
        "expected vague deadline guidance for delivery_delay: {delay:?}"
    );
    assert!(debts
        .iter()
        .find(|d| d.dimension == "packing_spec")
        .unwrap()
        .seq_nos
        .contains(&67));
    assert!(debts
        .iter()
        .find(|d| d.dimension == "missing_media")
        .unwrap()
        .seq_nos
        .contains(&97));
    assert!(debts
        .iter()
        .find(|d| d.dimension == "unanswered_test")
        .unwrap()
        .seq_nos
        .contains(&101));
    assert!(debts
        .iter()
        .find(|d| d.dimension == "logistics_contact")
        .unwrap()
        .seq_nos
        .contains(&105));
    assert!(debts
        .iter()
        .find(|d| d.dimension == "invoice_payment")
        .unwrap()
        .seq_nos
        .contains(&109));
}

#[test]
fn test_dual_strategy_bundle_serde_backward_compat_foreign_meaning_and_readonly_rpcs() {
    // 1. 旧版仅含 suggested_reply 的 JSON 无损反序列化
    let legacy_json = r#"{"suggested_reply":"好的，确认好发你"}"#;
    let parsed_legacy: DualStrategyReplyBundle =
        serde_json::from_str(legacy_json).expect("deserialize legacy");
    assert_eq!(parsed_legacy.suggested_reply.as_deref(), Some("好的，确认好发你"));
    assert!(parsed_legacy.strategies.is_empty());
    assert!(parsed_legacy.meta_recommendation.is_none());

    // 2. 外贸英文会话端到端生成双策略 + 外贸「中文意思」+ RPC 只读验证
    let guard = TempDbGuard::new("foreign-rpc");
    let mut store = HybridStore::open(&guard.db_path).expect("open store");
    store
        .upsert_session("export-us-01", "North America Buyer", false, 2, true, false)
        .expect("upsert export");
    let t0 = 1_796_400_000i64;
    store
        .ingest_raw_message(
            &raw_msg(
                "export-us-01",
                "North America Buyer",
                1,
                "u-us",
                "Alex",
                t0,
                "text",
                "Hi, please confirm the FOB quote $5k and carton packing weight for 500 pcs.",
            ),
            None,
        )
        .expect("ingest export 1");
    store
        .ingest_raw_message(
            &raw_msg(
                "export-us-01",
                "North America Buyer",
                2,
                "u-us",
                "Alex",
                t0 + 60,
                "text",
                "Wait, your previous sheet said USD 6500—can you check which price is valid?",
            ),
            None,
        )
        .expect("ingest export 2");
    drop(store);

    let before_count: i64 = HybridStore::open(&guard.db_path)
        .unwrap()
        .raw_conn()
        .query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))
        .unwrap();

    // followup_draft_generate 向后兼容旧字段并附加 bundle
    let rpc_old = dispatch_rpc(
        &guard.db_path,
        "followup_draft_generate",
        &json!({ "session_id": "export-us-01", "save": true }),
    );
    assert_eq!(rpc_old["ok"], json!(true), "followup_draft_generate failed: {rpc_old}");
    assert!(!rpc_old["data"]["draft"].as_str().unwrap_or("").is_empty());
    let bundle_val = rpc_old["data"]["bundle"].clone();
    let bundle: DualStrategyReplyBundle =
        serde_json::from_value(bundle_val).expect("deserialize bundle from followup_draft_generate");
    assert!(bundle.suggested_reply.is_some());
    assert_eq!(bundle.strategies.len(), 2);
    assert!(bundle.meta_recommendation.is_some());
    assert_eq!(bundle.price_conflicts.len(), 1);
    for strat in &bundle.strategies {
        assert!(!strat.chinese_meaning.trim().is_empty());
        assert_ne!(
            strat.chinese_meaning, "已是中文，无需翻译",
            "English reply must include translated Chinese meaning: {strat:?}"
        );
    }

    // 完整序列化 -> 反序列化无损 roundtrip
    let encoded = serde_json::to_string(&bundle).expect("serialize bundle");
    let decoded: DualStrategyReplyBundle =
        serde_json::from_str(&encoded).expect("roundtrip deserialize");
    assert_eq!(bundle, decoded);

    // generate_dual_strategy_replies 与 session_sales_audit RPC 正常返回
    let rpc_dual = dispatch_rpc(
        &guard.db_path,
        "generate_dual_strategy_replies",
        &json!({ "session_id": "export-us-01", "use_llm": false, "save": false }),
    );
    assert_eq!(rpc_dual["ok"], json!(true), "generate_dual_strategy_replies failed: {rpc_dual}");

    let rpc_audit = dispatch_rpc(
        &guard.db_path,
        "session_sales_audit",
        &json!({ "session_id": "export-us-01", "window_limit": 150 }),
    );
    assert_eq!(rpc_audit["ok"], json!(true), "session_sales_audit failed: {rpc_audit}");
    assert_eq!(rpc_audit["data"]["report"]["scanned_messages"], json!(2));

    // 红线 #1：严格只读，消息表行数绝不增加
    let after_count: i64 = HybridStore::open(&guard.db_path)
        .unwrap()
        .raw_conn()
        .query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))
        .unwrap();
    assert_eq!(before_count, after_count);
}
