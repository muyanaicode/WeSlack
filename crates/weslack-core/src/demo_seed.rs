use crate::cognitive::analyze_session_messages;
use crate::deep_analysis::{analyze_text_deterministic, DraftAnalysisEntry};
use crate::error::Result;
use crate::models::{
    CircleTier, ContactEntry, MaterialAsset, MaterialKind, RawChatMessage, WatchSubscription,
};
use crate::proactive::evaluate_session_proactive_events;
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

    // 使用当前时间作为演示数据基准，确保 24 小时窗口内的主动事件能被正确识别。
    let base_ts: i64 = chrono::Utc::now().timestamp() - 3600;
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

    let now_ts = chrono::Utc::now().timestamp();
    if store.list_materials("", 1)?.is_empty() {
        let sample_materials = [
            MaterialAsset {
                asset_id: "mat-intro-01".into(),
                title: "产品能力与标杆交付案例总览".into(),
                kind: MaterialKind::Snippet,
                file_path: String::new(),
                content_or_url: "您好，这是我们最新整理的《产品能力与标杆交付案例总览》，涵盖核心交付周期、质检标准与同行业客户实证案例，方便您快速评估，需要哪一块细节随时沟通。".into(),
                tags: "案例 介绍 合作 能力 报价 评估".into(),
                use_count: 3,
                last_used_ts: now_ts - 3600,
                updated_at: now_ts,
            },
            MaterialAsset {
                asset_id: "mat-spec-02".into(),
                title: "304不锈钢铰链盐雾测试与箱单规格说明".into(),
                kind: MaterialKind::Snippet,
                file_path: String::new(),
                content_or_url: "附件口径同步：304不锈钢铰链壁厚 2.0mm，72 小时盐雾测试全项达标，美标彩盒包装，宁波港 FOB 单价 USD 1.85，标准箱单与商检资料可随时提供。".into(),
                tags: "铰链 报价 FOB 盐雾 规格 箱单 截关".into(),
                use_count: 2,
                last_used_ts: now_ts - 7200,
                updated_at: now_ts,
            },
            MaterialAsset {
                asset_id: "mat-talent-03".into(),
                title: "高端研发岗位薪酬结构与面试协同清单".into(),
                kind: MaterialKind::Snippet,
                file_path: String::new(),
                content_or_url: "同步候选人评估要点：涵盖技术评分、总包结构拆分、过往专利清单与竞业协议核查项，便于用人部门与 HRBP 一键对齐终面安排。".into(),
                tags: "候选人 薪酬 总包 终面 专利 竞业".into(),
                use_count: 1,
                last_used_ts: now_ts - 10800,
                updated_at: now_ts,
            },
        ];
        for asset in &sample_materials {
            let _ = store.upsert_material(asset)?;
        }
    }

    if store.list_subscriptions()?.is_empty() {
        let default_subs = [
            WatchSubscription {
                sub_id: "sub-opp-01".into(),
                name: "合作寻源与报价接单雷达".into(),
                intent_query: "求推荐 找团队 合作 询价 报价 预算 供应商 渠道 锁价".into(),
                exclude_keywords: "拼团 砍价 闲聊广告".into(),
                scope_circles: vec![
                    CircleTier::CommunityRadar,
                    CircleTier::ProspectFollowup,
                    CircleTier::CustomerDelivery,
                    CircleTier::NetworkNurture,
                ],
                notify_level: "p1_important".into(),
                enabled: true,
                hit_count: 0,
                created_at: now_ts,
            },
            WatchSubscription {
                sub_id: "sub-talent-02".into(),
                name: "核心岗位与高端人才引荐".into(),
                intent_query: "候选人 总包 终面 研发总监 寻访 推荐 专利".into(),
                exclude_keywords: "外包群发".into(),
                scope_circles: vec![
                    CircleTier::CommunityRadar,
                    CircleTier::ProspectFollowup,
                    CircleTier::NetworkNurture,
                ],
                notify_level: "p1_important".into(),
                enabled: true,
                hit_count: 0,
                created_at: now_ts,
            },
        ];
        for sub in &default_subs {
            let _ = store.upsert_subscription(sub)?;
        }
    }

    let sessions = store.list_sessions()?;
    for session in sessions.iter().filter(|s| s.whitelisted && !s.blacklisted) {
        // 首次种子数据：rescan_all=true 绕过 24 小时窗口，确保演示环境能生成主动事件。
        let _ = evaluate_session_proactive_events(store, session, now_ts, true)?;
    }

    let _ = crate::channels::rebuild_virtual_channels(store)?;
    let _ = crate::memory::synthesize_memories(store, now_ts)?;

    Ok(inserted)
}
