use std::path::PathBuf;
use weslack_core::channels::{
    assign_span_to_channel, confirm_proposed_channel, rebuild_virtual_channels,
};
use weslack_core::models::{
    ChannelKind, CircleTier, ContactEntry, RawChatMessage, VisibilityLane,
    FAMILY_PRIVATE_CHANNEL_ID, TRIAGE_INBOX_CHANNEL_ID,
};
use weslack_core::storage::HybridStore;

fn temp_db(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "weslack-vch-{}-{}",
        tag,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::create_dir_all(&dir);
    dir.join("weslack.db")
}

fn msg(
    id: &str,
    sid: &str,
    stitle: &str,
    sender: &str,
    ts: i64,
    msg_type: &str,
    content: &str,
) -> RawChatMessage {
    RawChatMessage {
        message_id: id.to_string(),
        session_id: sid.to_string(),
        session_title: stitle.to_string(),
        sender_id: format!("u-{}", sender),
        sender_name: sender.to_string(),
        timestamp: ts,
        msg_type: msg_type.to_string(),
        content: content.to_string(),
        quoted_sender: None,
        quoted_preview: None,
        transcript: None,
        source_channel: "wechat_vault".to_string(),
    }
}

/// 黄金回归测试：完整复现 2026-12-07 潘立锋（销售渠道合作伙伴）6 小时内 4 个独立话题混杂于同一私聊的场景：
/// 1) 09:30–10:06 优炜芯报价（需与客户专群「优炜芯全球品牌增长」跨会话合流，并区分台面/幕后底牌泳道）；
/// 2) 11:12–11:23 中企动力个人官司求助（归入伙伴协同，不污染客户频道）；
/// 3) 11:37–14:56 Grace Qian 转发 + geoz.com.cn 工具域名干扰 + 通话 + zyjcxs.com（枣阳军创）；
/// 4) 15:01–15:18 whdsbio.com + 通话 + 15:16 无主语问价 + 15:18「德晟的」（湖北新德晟）。
/// 严格验证决策 2.B：陌生域名不静默自动建频道，先入 #待归属收件箱 + 一键建档，且两家客户域名互斥永不串台。
#[test]
fn golden_panlifeng_four_interleaved_topics_demultiplex_and_2b_triage() {
    let db = temp_db("golden-pan");
    let mut store = HybridStore::open(&db).expect("open store");

    // 1. 建立 1 个客户专群（优炜芯）+ 1 个渠道合作伙伴枢纽私聊（潘立锋）
    store
        .upsert_session("grp-uvledtek", "优炜芯全球品牌增长", true, 6, true, false)
        .expect("upsert dedicated group");
    store
        .upsert_session("dm-pan", "潘立锋（销售渠道合作伙伴）", false, 2, true, false)
        .expect("upsert partner dm");
    store
        .upsert_contact(&ContactEntry {
            contact_id: "dm-pan".to_string(),
            display_name: "潘立锋".to_string(),
            organization_hint: Some("外部销售渠道合作伙伴".to_string()),
            role_hint: Some("销售渠道合作伙伴".to_string()),
        })
        .expect("upsert partner contact");

    let t0 = 1_796_607_000i64; // 09:30

    // 客户专群对客台面消息
    let _ = store
        .ingest_raw_message(
            &msg(
                "uv-grp-1",
                "grp-uvledtek",
                "优炜芯全球品牌增长",
                "潘立锋",
                t0 + 60,
                "text",
                "@Anita，翟总，下午我们把优炜芯年度增长方案和明细发群里确认。",
            ),
            None,
        )
        .expect("ingest grp");

    // 潘立锋私聊：Topic 1 优炜芯（09:30–10:06）
    let dm_records = vec![
        msg("p-1783", "dm-pan", "潘立锋", "潘立锋", t0 + 100, "text", "范总，优炜芯的报价您上午可以出来吗？"),
        msg("p-1786", "dm-pan", "潘立锋", "沐言AI", t0 + 2160, "text", "[文件] uvledtek-growth-quotation-268k.pdf"),
        msg("p-1787", "dm-pan", "潘立锋", "沐言AI", t0 + 2188, "text", "报了 26.8 万 其中 10 万是广告费"),
        // Topic 2 个人申诉（11:12–11:23，间隔 >65 分钟）
        msg("p-1789", "dm-pan", "潘立锋", "潘立锋", t0 + 6160, "text", "范总，能不能请您帮个忙，表明这家公司是怎么对待他的老员工的，取消他们的代理资格？"),
        msg("p-1790", "dm-pan", "潘立锋", "潘立锋", t0 + 6187, "text", "不然我这个官司没完没了"),
        // Topic 3 枣阳军创（14:06 Grace Qian 转发 + 14:54 通话 + 14:56 zyjcxs.com + 工具域名 geoz.com.cn 干扰）
        msg("p-1794", "dm-pan", "潘立锋", "潘立锋", t0 + 16587, "forward", "<recorditem><title>Grace Qian和潘立锋18971207773的聊天记录</title></recorditem>"),
        msg("p-1795", "dm-pan", "潘立锋", "沐言AI", t0 + 16673, "text", "这是另一家也开始做GEO优化网站改造 是吧？还拿 https://geoz.com.cn/ 测了个68分"),
        msg("p-1796", "dm-pan", "潘立锋", "潘立锋", t0 + 19455, "call", "[通话] 通话时长 15:09"),
        msg("p-1798", "dm-pan", "潘立锋", "沐言AI", t0 + 19578, "text", "http://www.zyjcxs.com/这个是他们在用的官网吗？"),
        // Topic 4 湖北新德晟（15:01 whdsbio.com + 15:14 通话 + 15:16 无主语问价 + 15:18 补「德晟的」）
        msg("p-1799", "dm-pan", "潘立锋", "潘立锋", t0 + 19881, "text", "https://www.whdsbio.com/product/107/"),
        msg("p-1800", "dm-pan", "潘立锋", "潘立锋", t0 + 19894, "text", "https://www.whdsbio.com/product/9/"),
        msg("p-1801", "dm-pan", "潘立锋", "潘立锋", t0 + 20677, "call", "[通话] 通话时长 16:58"),
        msg("p-1802", "dm-pan", "潘立锋", "潘立锋", t0 + 20776, "text", "不同的价位 都有哪些服务 都麻烦列一下哈"),
        msg("p-1803", "dm-pan", "潘立锋", "潘立锋", t0 + 20893, "text", "德晟的"),
    ];
    for r in &dm_records {
        let _ = store.ingest_raw_message(r, None).expect("ingest dm");
    }

    // 2. 运行虚拟频道解纠缠引擎
    let channels = rebuild_virtual_channels(&mut store).expect("rebuild channels");

    // 断言 A：专群自举出「#优炜芯」，且潘立锋私聊中的优炜芯报价自动跨会话合流进来，同时保留台面 vs 幕后底牌双泳道
    let uv_ch = channels
        .iter()
        .find(|c| c.display_name.contains("优炜芯"))
        .expect("should bootstrap #优炜芯 from dedicated group");
    let uv_spans = store.list_channel_spans(&uv_ch.channel_id, 20).expect("uv spans");
    assert!(
        uv_spans.iter().any(|s| s.session_id == "grp-uvledtek" && s.visibility_lane == VisibilityLane::CustomerFacing),
        "customer group span must be customer_facing"
    );
    assert!(
        uv_spans.iter().any(|s| s.session_id == "dm-pan"
            && s.visibility_lane == VisibilityLane::InternalBackchannel
            && s.message_ids.contains(&"p-1787".to_string())),
        "partner DM uvledtek pricing must merge into #优炜芯 as internal_backchannel"
    );

    // 断言 B：个人官司归入「#潘立锋 · 渠道协同」，不污染任何客户频道
    let partner_ch = channels
        .iter()
        .find(|c| c.kind == ChannelKind::PartnerOps)
        .expect("should create PartnerOps channel");
    let partner_spans = store
        .list_channel_spans(&partner_ch.channel_id, 20)
        .expect("partner spans");
    assert!(partner_spans.iter().any(|s| s.message_ids.contains(&"p-1789".to_string())));

    // 断言 C：工具域名 geoz.com.cn 被黑名单过滤，严禁建出假频道或污染提案域名
    assert!(
        !channels
            .iter()
            .any(|c| c.primary_domain.as_deref() == Some("geoz.com.cn")),
        "geoz.com.cn must never become a customer channel"
    );

    // 断言 D（决策 2.B）：未建档的 zyjcxs.com 与 whdsbio.com 不自动建频道，先安全进入 #待归属收件箱，
    // 且物理互斥切分（zyjcxs.com 与 whdsbio.com 绝不在同一 span！）
    assert!(!channels.iter().any(|c| c.primary_domain.as_deref() == Some("zyjcxs.com")));
    assert!(!channels.iter().any(|c| c.primary_domain.as_deref() == Some("whdsbio.com")));

    let triage_spans = store
        .list_channel_spans(TRIAGE_INBOX_CHANNEL_ID, 30)
        .expect("triage spans");
    let zy_span = triage_spans
        .iter()
        .find(|s| s.message_ids.contains(&"p-1798".to_string()))
        .expect("zyjcxs.com span should be in triage inbox");
    let ds_span = triage_spans
        .iter()
        .find(|s| s.message_ids.contains(&"p-1799".to_string()))
        .expect("whdsbio.com span should be in triage inbox");
    assert_ne!(zy_span.span_id, ds_span.span_id, "conflicting customer domains must never merge");
    assert!(!zy_span.message_ids.contains(&"p-1799".to_string()));
    assert!(!ds_span.message_ids.contains(&"p-1798".to_string()));

    // 断言 E：zyjcxs.com 建档建议自动关联到前序合并转发的外部联系人 Grace Qian；
    // whdsbio.com 话轮已通过后置补语「德晟的」自动回溯吸附 15:16 问价，并给出「德晟」建议名
    let zy_prop = zy_span
        .proposed_channel
        .as_ref()
        .expect("zyjcxs span should carry 2.B channel proposal");
    assert_eq!(zy_prop.primary_domain, "zyjcxs.com");
    assert!(
        zy_prop.candidate_people.iter().any(|p| p.contains("Grace Qian")),
        "anaphoric linking should attach Grace Qian to zyjcxs.com proposal, got {:?}",
        zy_prop.candidate_people
    );

    assert!(
        ds_span.message_ids.contains(&"p-1802".to_string())
            && ds_span.message_ids.contains(&"p-1803".to_string()),
        "trailing clarifier '德晟的' must absorb 15:16 pricing request into whdsbio.com span"
    );
    let ds_prop = ds_span
        .proposed_channel
        .as_ref()
        .expect("whdsbio span should carry 2.B channel proposal");
    assert_eq!(ds_prop.primary_domain, "whdsbio.com");
    assert_eq!(ds_prop.suggested_name, "德晟");

    // 3. 执行决策 2.B 一键建档：把 zyjcxs.com 建档为「#枣阳军创」并绑定 Grace Qian
    let (jc_ch, create_op) = confirm_proposed_channel(
        &mut store,
        &zy_span.span_id,
        "枣阳军创",
        Some("zyjcxs.com"),
        &["Grace Qian".to_string()],
        &["军创".to_string()],
    )
    .expect("confirm zyjcxs channel");

    // 断言 F：建档后，14:06 的 Grace Qian 转发话轮（p-1794）与 14:56 的 zyjcxs.com 话轮（p-1798）自动全部归入 #枣阳军创，
    // 而 whdsbio.com + 德晟（p-1799..p-1803）毫发无损地留在待归属收件箱，零串台！
    let jc_spans = store.list_channel_spans(&jc_ch.channel_id, 20).expect("jc spans");
    let jc_all_msgs: Vec<String> = jc_spans
        .iter()
        .flat_map(|s| s.message_ids.clone())
        .collect();
    assert!(jc_all_msgs.contains(&"p-1798".to_string()));
    assert!(
        jc_all_msgs.contains(&"p-1794".to_string()),
        "Grace Qian sibling span must auto-snap into #枣阳军创 after learning external_person anchor"
    );
    assert!(!jc_all_msgs.contains(&"p-1799".to_string()));
    assert!(!jc_all_msgs.contains(&"p-1803".to_string()));

    // 4. 原子撤销测试：撤销建档操作，验证新频道与学到的 Grace Qian 锚点同步回滚
    let _ = store.undo_channel_bind_op(Some(create_op.op_id)).expect("undo create");
    assert!(store.get_virtual_channel(&jc_ch.channel_id).expect("check gone").is_none());
    let _ = rebuild_virtual_channels(&mut store).expect("rebuild after undo");
    let triage_after_undo = store
        .list_channel_spans(TRIAGE_INBOX_CHANNEL_ID, 30)
        .expect("triage after undo");
    assert!(triage_after_undo.iter().any(|s| s.message_ids.contains(&"p-1798".to_string())));

    // 5. 再次建档两家客户，并测试人工拆分话轮（split_span_at_message）与重算锁定保护
    let (jc_ch2, _) = confirm_proposed_channel(
        &mut store,
        &zy_span.span_id,
        "枣阳军创",
        Some("zyjcxs.com"),
        &["Grace Qian".to_string()],
        &[],
    )
    .expect("re-confirm jc");
    let (ds_ch, _) = confirm_proposed_channel(
        &mut store,
        &ds_span.span_id,
        "湖北新德晟",
        Some("whdsbio.com"),
        &[],
        &["德晟".to_string()],
    )
    .expect("confirm ds");
    assert_ne!(jc_ch2.channel_id, ds_ch.channel_id);

    // 拆分湖北新德晟话轮并验证可撤销
    let (head, tail, split_op) = store
        .split_span_at_message(&ds_span.span_id, "p-1802", None)
        .expect("split span");
    assert!(head.message_ids.contains(&"p-1799".to_string()));
    assert!(tail.message_ids.contains(&"p-1802".to_string()));
    assert_eq!(tail.channel_id, TRIAGE_INBOX_CHANNEL_ID);
    let _ = store.undo_channel_bind_op(Some(split_op.op_id)).expect("undo split");
    let restored = store
        .get_message_span(&ds_span.span_id)
        .expect("get restored")
        .expect("restored exists");
    assert!(restored.message_ids.contains(&"p-1802".to_string()));

    let _ = std::fs::remove_dir_all(db.parent().unwrap_or(&db));
}

#[test]
fn family_locked_channel_blocks_cross_binding() {
    let db = temp_db("family-lock");
    let mut store = HybridStore::open(&db).expect("open store");

    store
        .upsert_session("grp-family", "老范一家", true, 5, true, false)
        .expect("upsert family");
    store
        .set_session_circle("grp-family", CircleTier::FamilyInner, None)
        .expect("set family circle");
    store
        .upsert_session("grp-biz", "迪凯光电 GEO 优化 VIP", true, 9, true, false)
        .expect("upsert biz");

    let t0 = 1_796_610_000i64;
    let _ = store
        .ingest_raw_message(
            &msg("f-1", "grp-family", "老范一家", "妈妈", t0, "text", "周末回家吃饭，炖了排骨汤"),
            None,
        )
        .expect("ingest family");
    let _ = store
        .ingest_raw_message(
            &msg("b-1", "grp-biz", "迪凯光电 GEO 优化 VIP", "胡升", t0 + 10, "text", "好的，明天把资料发群里"),
            None,
        )
        .expect("ingest biz");

    let channels = rebuild_virtual_channels(&mut store).expect("rebuild");
    let biz_ch = channels
        .iter()
        .find(|c| c.display_name.contains("迪凯光电"))
        .expect("biz channel");
    let fam_spans = store
        .list_channel_spans(FAMILY_PRIVATE_CHANNEL_ID, 10)
        .expect("fam spans");
    assert_eq!(fam_spans.len(), 1);
    let biz_spans = store
        .list_channel_spans(&biz_ch.channel_id, 10)
        .expect("biz spans");
    assert_eq!(biz_spans.len(), 1);

    // 家人话轮严禁改绑入商业频道
    let err1 = assign_span_to_channel(&mut store, &fam_spans[0].span_id, &biz_ch.channel_id, &[], &[]);
    assert!(err1.is_err(), "family span must never bind into business channel");

    // 商业话轮严禁混入家人私密频道
    let err2 = assign_span_to_channel(
        &mut store,
        &biz_spans[0].span_id,
        FAMILY_PRIVATE_CHANNEL_ID,
        &[],
        &[],
    );
    assert!(err2.is_err(), "business span must never mix into family private channel");

    let _ = std::fs::remove_dir_all(db.parent().unwrap_or(&db));
}
