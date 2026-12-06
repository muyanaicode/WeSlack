use crate::cognitive::analyze_session_messages;
use crate::deep_analysis::{analyze_text_deterministic, DraftAnalysisEntry};
use crate::error::Result;
use crate::models::{ContactEntry, RawChatMessage};
use crate::storage::HybridStore;

/// 写入脱敏单兵真实工作流样本（外贸供应链群 + 猎头寻访群 + 未授权生活群），完整覆盖四类降级占位。
pub fn seed_demo_workspace(store: &mut HybridStore) -> Result<usize> {
    store.upsert_session(
        "grp-overseas-01",
        "北美商超五金项目交付群",
        true,
        8,
        true,
        false,
    )?;
    store.upsert_session(
        "grp-talent-02",
        "华东具身智能研发总监寻访群",
        true,
        5,
        true,
        false,
    )?;
    store.upsert_session(
        "grp-private-03",
        "周六浦东羽毛球约球群",
        true,
        19,
        false,
        false,
    )?;

    let contacts = [
        ContactEntry {
            contact_id: "u-zhang".into(),
            display_name: "张明远（采购总监）".into(),
            organization_hint: Some("HarborLine Hardware".into()),
            role_hint: Some("北美渠道买手".into()),
        },
        ContactEntry {
            contact_id: "u-lin".into(),
            display_name: "林晓雯（船务单证）".into(),
            organization_hint: Some("宏达国际货运".into()),
            role_hint: Some("海运订舱".into()),
        },
        ContactEntry {
            contact_id: "u-chen".into(),
            display_name: "陈工（结构打样）".into(),
            organization_hint: Some("宁波精密制造厂".into()),
            role_hint: Some("工程主管".into()),
        },
        ContactEntry {
            contact_id: "u-zhou".into(),
            display_name: "周岚（HRBP）".into(),
            organization_hint: Some("星海机器人".into()),
            role_hint: Some("用人部门接口人".into()),
        },
    ];
    for c in &contacts {
        store.upsert_contact(c)?;
    }

    let base_ts: i64 = 1_795_720_000;
    let raw_messages = vec![
        RawChatMessage {
            message_id: "m-101".into(),
            session_id: "grp-overseas-01".into(),
            session_title: "北美商超五金项目交付群".into(),
            sender_id: "u-zhang".into(),
            sender_name: "张明远（采购总监）".into(),
            timestamp: base_ts + 60,
            msg_type: "text".into(),
            content: "各位早，304不锈钢铰链首批 40HQ 柜子我们最终核定宁波港 FOB 单价 USD 1.85，含美标彩盒包装，请今天确认能否锁价？".into(),
            quoted_sender: None,
            quoted_preview: None,
            transcript: None,
            source_channel: "visual_ocr".into(),
        },
        RawChatMessage {
            message_id: "m-102".into(),
            session_id: "grp-overseas-01".into(),
            session_title: "北美商超五金项目交付群".into(),
            sender_id: "u-chen".into(),
            sender_name: "陈工（结构打样）".into(),
            timestamp: base_ts + 180,
            msg_type: "quote".into(),
            content: "盐雾测试 72 小时报告刚出来全部达标，大货铰链壁厚维持 2.0mm 不变，明天上午我安排寄两套封样去上海办。".into(),
            quoted_sender: Some("张明远（采购总监）".into()),
            quoted_preview: Some("304不锈钢铰链首批 40HQ 柜子最终核定".into()),
            transcript: None,
            source_channel: "mcp_readonly".into(),
        },
        RawChatMessage {
            message_id: "m-103".into(),
            session_id: "grp-overseas-01".into(),
            session_title: "北美商超五金项目交付群".into(),
            sender_id: "u-lin".into(),
            sender_name: "林晓雯（船务单证）".into(),
            timestamp: base_ts + 310,
            msg_type: "text".into(),
            content: "@我 美西长滩快船本周五 17:00前截关，务必在周三前把箱单发票与商检通关单发群里确认。".into(),
            quoted_sender: None,
            quoted_preview: None,
            transcript: None,
            source_channel: "visual_ocr".into(),
        },
        RawChatMessage {
            message_id: "m-104".into(),
            session_id: "grp-overseas-01".into(),
            session_title: "北美商超五金项目交付群".into(),
            sender_id: "u-zhang".into(),
            sender_name: "张明远（采购总监）".into(),
            timestamp: base_ts + 420,
            msg_type: "voice".into(),
            content: "<msg><voicemsg length=\"18500\" /></msg>".into(),
            quoted_sender: None,
            quoted_preview: None,
            transcript: None,
            source_channel: "mcp_readonly".into(),
        },
        RawChatMessage {
            message_id: "m-105".into(),
            session_id: "grp-overseas-01".into(),
            session_title: "北美商超五金项目交付群".into(),
            sender_id: "u-chen".into(),
            sender_name: "陈工（结构打样）".into(),
            timestamp: base_ts + 510,
            msg_type: "image".into(),
            content: "dat_v2://202611/enc_98a1f.dat".into(),
            quoted_sender: None,
            quoted_preview: None,
            transcript: None,
            source_channel: "mcp_readonly".into(),
        },
        RawChatMessage {
            message_id: "m-106".into(),
            session_id: "grp-overseas-01".into(),
            session_title: "北美商超五金项目交付群".into(),
            sender_id: "u-lin".into(),
            sender_name: "林晓雯（船务单证）".into(),
            timestamp: base_ts + 600,
            msg_type: "forward".into(),
            content: "<recorditem><title>上月宁波港订舱装柜要求与唛头核对记录</title></recorditem>".into(),
            quoted_sender: None,
            quoted_preview: None,
            transcript: None,
            source_channel: "mcp_readonly".into(),
        },
        RawChatMessage {
            message_id: "m-201".into(),
            session_id: "grp-talent-02".into(),
            session_title: "华东具身智能研发总监寻访群".into(),
            sender_id: "u-zhou".into(),
            sender_name: "周岚（HRBP）".into(),
            timestamp: base_ts + 720,
            msg_type: "text".into(),
            content: "候选人赵博士二面技术评分 A，期望总包 RMB 120万，请下周二前确认薪酬结构方案并安排业务负责人终面。".into(),
            quoted_sender: None,
            quoted_preview: None,
            transcript: None,
            source_channel: "visual_ocr".into(),
        },
        RawChatMessage {
            message_id: "m-202".into(),
            session_id: "grp-talent-02".into(),
            session_title: "华东具身智能研发总监寻访群".into(),
            sender_id: "u-zhou".into(),
            sender_name: "周岚（HRBP）".into(),
            timestamp: base_ts + 840,
            msg_type: "text".into(),
            content: "@我 请今天把候选人过往专利清单与竞业协议核查要点同步到飞书多维表格。".into(),
            quoted_sender: None,
            quoted_preview: None,
            transcript: None,
            source_channel: "visual_ocr".into(),
        },
    ];

    let mut inserted = 0;
    for raw in &raw_messages {
        if store.ingest_raw_message(raw, None)?.is_some() {
            inserted += 1;
        }
    }

    let settings = store.load_settings()?;
    for sid in ["grp-overseas-01", "grp-talent-02"] {
        let msgs = store.get_session_messages(sid, 100)?;
        let out = analyze_session_messages(sid, &msgs, &settings)?;
        store.save_clusters(sid, &out.clusters)?;
        for todo in &out.todos {
            store.upsert_todo(todo)?;
        }
    }

    if store.list_analysis_entries("", 1)?.is_empty() {
        let sample_chat = "五金件报价定版与老系统台账核对";
        let sample_raw = "张销售（一线销售）：客户老王上周刚因为群里发错「最终版」Excel 报价单差点产生违约赔付，现在群里同时挂着「最终审核版」和「最终确认版0605」两份表，新单价到底是 RMB 18.5/套 还是 RMB 17.8/套？\n陈财务（成本核算）：昨晚和老板核定过，304 铰链含税单价定死为 RMB 18.5/套，因为原料不锈钢涨价 6%，旧的「最终版」表格已作废。\n李IT（系统运维）：老 OA 审批库没有对外接口，当年外包公司已倒闭，目前决定干脆走只读导表每日同步台账。\n张销售（一线销售）：收到，请财务今天 17:00前把「最终确认版0605」盖章 PDF 发群里确认，我再把口头语音约定和手机备忘录一起补齐到台账。";
        let (summary, todos, drafts, deep) = analyze_text_deterministic(sample_chat, sample_raw);
        let _ = store.save_analysis_entry(&DraftAnalysisEntry {
            chat: sample_chat.to_string(),
            raw: sample_raw.to_string(),
            summary,
            todos,
            drafts,
            deep,
            engine_source: "local-rule-v2".to_string(),
            warning: None,
        })?;
    }

    Ok(inserted)
}
