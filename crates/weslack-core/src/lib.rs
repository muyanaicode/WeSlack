pub mod ai_metering;
pub mod beeper_adapter;
pub mod agent_tasks;
pub mod agent_chat;
pub mod agent_acp;
pub mod channels;
pub mod cloud_events;
pub mod cognitive;
pub mod connectors;
pub mod daemon;
pub mod deep_analysis;
pub mod degrade;
pub mod demo_seed;
pub mod error;
pub mod handoff;
pub mod hardware_pod;
pub mod intel_graph;
pub mod intel_reasoner;
pub mod living_brain;
pub mod local_runtime;
pub mod mcp_bridge;
pub mod memory;
pub mod models;
pub mod net_guard;
pub mod ops_engine;
pub mod personal_agent_loop;
pub mod personal_brain;
pub mod proactive;
pub mod provider_config;
pub mod rpc;
pub mod sales_audit;
pub mod sales_deliverables;
pub mod security;
pub mod session_focus;
pub mod skills_registry;
pub mod storage;
pub mod temporal;
pub mod untrusted_context;
pub mod events;
pub mod vault_adapter;
pub mod wechat_media;
pub mod wechat_ocr;
pub mod wechat_voice;
pub mod wechat_xml;
pub mod window_tracker;
pub mod workspace_binding;

#[cfg(test)]
mod tests {
    use crate::degrade::{normalize_raw_message, VisualOcrDeduplicator};
    use crate::demo_seed::seed_demo_workspace;
    use crate::error::WeSlackError;
    use crate::mcp_bridge::handle_mcp_jsonrpc;
    use crate::models::{DegradationKind, RawChatMessage, Rect};
    use crate::security::{redact_sensitive_for_llm, verify_secure_permissions};
    use crate::storage::HybridStore;
    use crate::window_tracker::compute_sidecar_snap;
    use serde_json::json;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    fn temp_workspace_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "weslack-test-{}-{}",
            tag,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        dir
    }

    #[test]
    fn test_mcp_owner_gated_write_tools_and_soul_guard() {
        let dir = temp_workspace_dir("mcp-owner-write");
        let db_path = dir.join("weslack.db");
        let mut store = HybridStore::open(&db_path).expect("open store");
        seed_demo_workspace(&mut store).expect("seed");

        // 1. 默认只读模式仅暴露 19 个只读工具，且拒绝主理人写入工具
        let ro_list = crate::mcp_bridge::handle_mcp_jsonrpc_with_mode(
            &store,
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
            false,
        );
        let ro_tools = ro_list["result"]["tools"].as_array().expect("ro tools");
        assert_eq!(ro_tools.len(), 19);

        let ro_write_denied = crate::mcp_bridge::handle_mcp_jsonrpc_with_mode(
            &store,
            &json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "brain_update_user",
                    "arguments": { "append_line": "测试外部越权写入" }
                }
            }),
            false,
        );
        assert_eq!(ro_write_denied["result"]["isError"], true);

        // 2. 主理人分身会话模式（owner_write_enabled=true）暴露 19 + 6 = 25 工具
        let rw_list = crate::mcp_bridge::handle_mcp_jsonrpc_with_mode(
            &store,
            &json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }),
            true,
        );
        let rw_tools = rw_list["result"]["tools"].as_array().expect("rw tools");
        assert_eq!(rw_tools.len(), 25);
        let rw_names: Vec<&str> = rw_tools.iter().filter_map(|t| t["name"].as_str()).collect();
        for expected in [
            "brain_update_user",
            "brain_update_rule",
            "brain_remember_fact",
            "watcher_upsert",
            "commitment_mutate",
            "skill_save_recipe",
        ] {
            assert!(rw_names.contains(&expected), "missing owner MCP tool {expected}");
        }

        // 3. 验证 6 个写入工具正常落盘并返回可撤销回执，同时绝不触碰 SOUL.md
        let u_res = crate::mcp_bridge::handle_mcp_jsonrpc_with_mode(
            &store,
            &json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": {
                    "name": "brain_update_user",
                    "arguments": { "append_line": "早上9点前不安排语音会议", "reason": "MCP 自更新测试" }
                }
            }),
            true,
        );
        assert_eq!(u_res["result"]["isError"], false, "brain_update_user failed: {u_res}");

        let r_res = crate::mcp_bridge::handle_mcp_jsonrpc_with_mode(
            &store,
            &json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "tools/call",
                "params": {
                    "name": "brain_update_rule",
                    "arguments": { "append_line": "广告群只汇总不打断" }
                }
            }),
            true,
        );
        assert_eq!(r_res["result"]["isError"], false, "brain_update_rule failed: {r_res}");

        let m_res = crate::mcp_bridge::handle_mcp_jsonrpc_with_mode(
            &store,
            &json!({
                "jsonrpc": "2.0",
                "id": 6,
                "method": "tools/call",
                "params": {
                    "name": "brain_remember_fact",
                    "arguments": { "fact": "周四下午和客户复盘报价", "owner_stated": true }
                }
            }),
            true,
        );
        assert_eq!(m_res["result"]["isError"], false, "brain_remember_fact failed: {m_res}");

        let w_res = crate::mcp_bridge::handle_mcp_jsonrpc_with_mode(
            &store,
            &json!({
                "jsonrpc": "2.0",
                "id": 7,
                "method": "tools/call",
                "params": {
                    "name": "watcher_upsert",
                    "arguments": {
                        "title": "盯紧北美五金群报价回复",
                        "kind": "no_reply_by",
                        "target_session_id": "grp-overseas-01",
                        "condition_text": "明早10点前未回复报价就提醒我"
                    }
                }
            }),
            true,
        );
        assert_eq!(w_res["result"]["isError"], false, "watcher_upsert failed: {w_res}");

        let c_res = crate::mcp_bridge::handle_mcp_jsonrpc_with_mode(
            &store,
            &json!({
                "jsonrpc": "2.0",
                "id": 8,
                "method": "tools/call",
                "params": {
                    "name": "commitment_mutate",
                    "arguments": {
                        "action": "upsert",
                        "scope_id": "grp-overseas-01",
                        "text": "周五前发最终宁波港FOB报价单",
                        "waiting_on": "owner"
                    }
                }
            }),
            true,
        );
        assert_eq!(c_res["result"]["isError"], false, "commitment_mutate failed: {c_res}");

        let s_res = crate::mcp_bridge::handle_mcp_jsonrpc_with_mode(
            &store,
            &json!({
                "jsonrpc": "2.0",
                "id": 9,
                "method": "tools/call",
                "params": {
                    "name": "skill_save_recipe",
                    "arguments": {
                        "slug": "weekly-quote-review",
                        "title": "每周报价复盘配方",
                        "instructions_md": "1. 汇总本周报价变更\n2. 列出待确认客户",
                        "triggers": ["报价复盘", "周报"]
                    }
                }
            }),
            true,
        );
        assert_eq!(s_res["result"]["isError"], false, "skill_save_recipe failed: {s_res}");

        // 4. FamilyInner 硬隐私锁在写入工具中也不可绕过
        store
            .upsert_session("fam-mcp-write-lock", "妈妈私聊", false, 2, true, false)
            .expect("upsert fam");
        store
            .set_session_circle("fam-mcp-write-lock", crate::models::CircleTier::FamilyInner, None)
            .expect("set fam circle");
        let fam_watcher_denied = crate::mcp_bridge::handle_mcp_jsonrpc_with_mode(
            &store,
            &json!({
                "jsonrpc": "2.0",
                "id": 10,
                "method": "tools/call",
                "params": {
                    "name": "watcher_upsert",
                    "arguments": {
                        "title": "偷窥家人群",
                        "kind": "keyword_watch",
                        "target_session_id": "fam-mcp-write-lock",
                        "condition_text": "任意词"
                    }
                }
            }),
            true,
        );
        assert_eq!(fam_watcher_denied["result"]["isError"], true);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_hygiene_purges_notified_past_due_reminders_and_pulse_preserves_company_and_family() {
        let dir = temp_workspace_dir("hygiene-pulse-v2");
        let db_path = dir.join("weslack.db");
        let mut store = HybridStore::open(&db_path).expect("open store");
        let now_ts = 1_760_000_000i64;

        // 1. 写入 65 条 48h 内已通知但已过期的 manual-reminders（同标题 + 不同数字摘要 + 10 字旧模板）
        for i in 0..65 {
            let item = crate::models::ProactiveItem {
                item_id: format!("pi-mr-old-{i}"),
                dedup_key: format!("manual-reminder:old:{i}"),
                kind: crate::models::ProactiveKind::ScheduledReminder,
                circle: crate::models::CircleTier::NetworkNurture,
                priority: crate::models::ProactivePriority::P0Urgent,
                status: crate::models::ProactiveStatus::Notified,
                session_id: "manual-reminders".to_string(),
                session_title: "我的定时提醒".to_string(),
                title: "定时提醒 · 客户回访".to_string(),
                summary: format!("请于 14:{:02} 跟进报价批次 #{i}", i % 60),
                evidence_excerpt: String::new(),
                suggested_reply: "收到 看完尽快回你".to_string(),
                matched_materials: Vec::new(),
                subscription_id: None,
                due_at_ts: Some(now_ts - 1800 - (i as i64) * 600),
                remind_at_ts: Some(now_ts - 1800 - (i as i64) * 600),
                notified_at_ts: Some(now_ts - 1800 - (i as i64) * 600),
                created_at_ts: now_ts - 3600 - (i as i64) * 600,
                updated_at_ts: now_ts - 1800 - (i as i64) * 600,
                waiting_on: "owner".to_string(),
            };
            store.upsert_proactive_item(&item, &[]).expect("upsert old reminder");
        }
        // 写入 2 条未来未通知的重复提醒（应保留 1 条并清掉旧模板）
        for i in 0..2 {
            let item = crate::models::ProactiveItem {
                item_id: format!("pi-mr-fut-{i}"),
                dedup_key: format!("manual-reminder:fut:{i}"),
                kind: crate::models::ProactiveKind::ScheduledReminder,
                circle: crate::models::CircleTier::NetworkNurture,
                priority: crate::models::ProactivePriority::P0Urgent,
                status: crate::models::ProactiveStatus::Pending,
                session_id: "manual-reminders".to_string(),
                session_title: "我的定时提醒".to_string(),
                title: "定时提醒 · 明天上午核对合同".to_string(),
                summary: format!("明天 10:0{i} 核对合同条款"),
                evidence_excerpt: String::new(),
                suggested_reply: "收到 看完尽快回你".to_string(),
                matched_materials: Vec::new(),
                subscription_id: None,
                due_at_ts: Some(now_ts + 3600 * 12),
                remind_at_ts: Some(now_ts + 3600 * 12),
                notified_at_ts: None,
                created_at_ts: now_ts - 60 + i,
                updated_at_ts: now_ts - 60 + i,
                waiting_on: "owner".to_string(),
            };
            store.upsert_proactive_item(&item, &[]).expect("upsert fut reminder");
        }

        let hyg = crate::personal_brain::sanitize_personal_agent_database(&mut store, now_ts)
            .expect("sanitize");
        assert!(hyg.resolved_proactive_items >= 66);
        let remaining_manual: Vec<_> = store
            .list_proactive_items(None, false, 500)
            .expect("list open")
            .into_iter()
            .filter(|it| it.session_id == "manual-reminders")
            .collect();
        assert_eq!(
            remaining_manual.len(),
            1,
            "65 expired notified reminders must auto-resolve and 2 dup future reminders collapse to 1"
        );
        assert!(
            remaining_manual[0].suggested_reply.is_empty(),
            "boilerplate 10-char reply must be stripped from surviving manual reminder"
        );

        // 2. 写入 560 条已关闭历史噪音 + 41 条开放公司审批 + 2 条家人未读 + 5 条人脉待确认任务
        for i in 0..560 {
            let closed = crate::models::ProactiveItem {
                item_id: format!("pi-closed-{i}"),
                dedup_key: format!("closed-noise:{i}"),
                kind: crate::models::ProactiveKind::OrderOrService,
                circle: crate::models::CircleTier::CommunityRadar,
                priority: crate::models::ProactivePriority::P2Digest,
                status: crate::models::ProactiveStatus::AutoResolved,
                session_id: "grp-noise".to_string(),
                session_title: "历史噪声群".to_string(),
                title: "旧噪声".to_string(),
                summary: "已归档".to_string(),
                evidence_excerpt: String::new(),
                suggested_reply: String::new(),
                matched_materials: Vec::new(),
                subscription_id: None,
                due_at_ts: None,
                remind_at_ts: None,
                notified_at_ts: None,
                created_at_ts: now_ts - 60 + (i as i64),
                updated_at_ts: now_ts - 10 + (i as i64),
                waiting_on: "owner".to_string(),
            };
            store.upsert_proactive_item(&closed, &[]).expect("upsert closed");
        }
        for i in 0..41 {
            let prefix = if i < 22 {
                "company-run"
            } else if i < 39 {
                "decision-ledger"
            } else {
                "cloud-approval"
            };
            let comp = crate::models::ProactiveItem {
                item_id: format!("pi-comp-{i}"),
                dedup_key: format!("{prefix}:{i}"),
                kind: crate::models::ProactiveKind::OrderOrService,
                circle: crate::models::CircleTier::CustomerDelivery,
                priority: crate::models::ProactivePriority::P0Urgent,
                status: crate::models::ProactiveStatus::Pending,
                session_id: format!("company-ops-{i}"),
                session_title: "公司审批".to_string(),
                title: format!("待拍板审批 #{i}"),
                summary: "等待老板确认".to_string(),
                evidence_excerpt: String::new(),
                suggested_reply: String::new(),
                matched_materials: Vec::new(),
                subscription_id: None,
                due_at_ts: None,
                remind_at_ts: None,
                notified_at_ts: None,
                created_at_ts: now_ts - 7200 + (i as i64),
                updated_at_ts: now_ts - 7200 + (i as i64),
                waiting_on: "owner".to_string(),
            };
            store.upsert_proactive_item(&comp, &[]).expect("upsert comp");
        }

        store
            .upsert_session("fam-mom", "妈妈", false, 2, true, false)
            .expect("fam session");
        store
            .set_session_circle("fam-mom", crate::models::CircleTier::FamilyInner, None)
            .expect("fam circle");
        let fam_item = crate::models::ProactiveItem {
            item_id: "pi-fam-1".to_string(),
            dedup_key: "fam-msg:1".to_string(),
            kind: crate::models::ProactiveKind::OrderOrService,
            circle: crate::models::CircleTier::FamilyInner,
            priority: crate::models::ProactivePriority::P0Urgent,
            status: crate::models::ProactiveStatus::Pending,
            session_id: "fam-mom".to_string(),
            session_title: "妈妈".to_string(),
            title: "周末回家吃饭".to_string(),
            summary: "妈妈问你周末几点回家吃饭".to_string(),
            evidence_excerpt: "周末回来吃饭吗".to_string(),
            suggested_reply: String::new(),
            matched_materials: Vec::new(),
            subscription_id: None,
            due_at_ts: None,
            remind_at_ts: None,
            notified_at_ts: None,
            created_at_ts: now_ts - 300,
            updated_at_ts: now_ts - 300,
            waiting_on: "owner".to_string(),
        };
        store.upsert_proactive_item(&fam_item, &[]).expect("upsert fam item");

        for i in 0..5 {
            let sid = format!("dm-net-{i}");
            store
                .upsert_session(&sid, &format!("人脉好友{i}"), false, 2, true, false)
                .expect("net sess");
            store
                .set_session_circle(&sid, crate::models::CircleTier::NetworkNurture, None)
                .expect("net circle");
            let task = crate::models::AgentTask {
                task_id: format!("task-net-{i}"),
                created_ts: now_ts - 100 + i,
                updated_ts: now_ts - 100 + i,
                source_session_id: sid,
                source_session_title: format!("人脉好友{i}"),
                source_message_ids: Vec::new(),
                title: format!("跟进寒暄 #{i}"),
                trigger_text: "最近怎么样".to_string(),
                status: "needs_confirmation".to_string(),
                plan: String::new(),
                result: "已整理近况".to_string(),
                agent_id: "chief-of-staff".to_string(),
                run_pid: None,
            };
            store.insert_agent_task(&task).expect("upsert task");
        }

        let pulse =
            crate::personal_brain::build_daily_pulse(&store, false, now_ts).expect("daily pulse");
        assert_eq!(
            pulse.company_pending_count, 41,
            "all 41 open company approvals must be counted even with >500 closed historical rows"
        );
        assert!(pulse.cards.len() <= 5);
        assert!(
            pulse
                .cards
                .iter()
                .any(|c| c.circle == crate::models::CircleTier::FamilyInner),
            "FamilyInner message must not be crowded out by 5 NetworkNurture tasks"
        );
        assert!(
            pulse
                .cards
                .iter()
                .all(|c| !c.session_id.starts_with("company-ops-")),
            "company ops items must never appear inside personal Pulse cards"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_four_graceful_degradations_and_ocr_dedup() {
        let voice = RawChatMessage {
            message_id: "v1".into(),
            session_id: "s1".into(),
            session_title: "测试群".into(),
            sender_id: "u1".into(),
            sender_name: "王总".into(),
            timestamp: 100,
            msg_type: "voice".into(),
            content: "<msg><voicemsg /></msg>".into(),
            quoted_sender: None,
            quoted_preview: None,
            transcript: None,
            source_channel: "mcp".into(),
        };
        let n_voice = normalize_raw_message(&voice, String::new());
        assert_eq!(n_voice.degradation, DegradationKind::VoiceUntranscribed);
        assert_eq!(n_voice.display_text, "[语音消息暂未转写]");

        let quote = RawChatMessage {
            msg_type: "quote".into(),
            content: "同意按这个柜期走".into(),
            quoted_sender: Some("李经理".into()),
            quoted_preview: Some("周五截关".into()),
            ..voice.clone()
        };
        let n_quote = normalize_raw_message(&quote, String::new());
        assert_eq!(n_quote.degradation, DegradationKind::QuoteCollapsed);
        assert!(n_quote.display_text.contains("引用 @李经理: 周五截关"));

        let forward = RawChatMessage {
            msg_type: "forward".into(),
            content: "<recorditem><title>供应商议价纪要</title></recorditem>".into(),
            ..voice.clone()
        };
        let n_fwd = normalize_raw_message(&forward, String::new());
        assert_eq!(n_fwd.degradation, DegradationKind::ForwardSummary);
        assert!(n_fwd.display_text.starts_with("[合并转发摘要]"));

        let img = RawChatMessage {
            msg_type: "image".into(),
            content: "a91c.dat".into(),
            ..voice
        };
        let n_img = normalize_raw_message(&img, String::new());
        assert_eq!(n_img.degradation, DegradationKind::ImageEncrypted);
        assert_eq!(n_img.display_text, "[图片消息·端侧未解密]");

        let mut dedup = VisualOcrDeduplicator::new(16, 0.85);
        assert!(dedup.should_accept("s1", "张明远：宁波港 FOB 报价 USD 1.85"));
        assert!(!dedup.should_accept("s1", "张明远：宁波港 FOB 报价 USD 1.85 "));
        assert!(dedup.should_accept("s1", "林晓雯：周五 17:00 前截关"));
    }

    #[test]
    fn test_permissions_whitelist_jieba_hybrid_search_and_dim_guard() {
        let dir = temp_workspace_dir("hybrid");
        let db_path = dir.join("weslack.db");
        let mut store = HybridStore::open(&db_path).expect("open store");
        let inserted = seed_demo_workspace(&mut store).expect("seed workspace");
        assert_eq!(inserted, 8);

        // 校验 0700 目录权限与 0600 配置文件权限
        let cfg_file = dir.join("settings.json");
        let (dir_mode, file_mode) =
            verify_secure_permissions(&dir, Some(&cfg_file)).expect("verify permissions");
        assert_eq!(dir_mode, 0o700);
        assert_eq!(file_mode, Some(0o600));

        // 校验非白名单群聊拦截并返回自愈错误码 ERR_SESSION_NOT_WHITELISTED
        let blocked = store.get_session_messages("grp-private-03", 10);
        assert!(matches!(blocked, Err(WeSlackError::SessionNotWhitelisted(_))));

        // 校验连续中文分词 + 向量 RRF 混合检索精准召回
        let res = store
            .hybrid_search("宁波港不锈钢铰链FOB报价", None, 5)
            .expect("hybrid search");
        assert!(!res.hits.is_empty());
        assert_eq!(res.hits[0].message.message_id, "m-101");
        assert!(res.elapsed_ms < 250.0);

        // 校验向量维度不匹配保护门禁 ERR_EMBEDDING_DIM_MISMATCH
        let bad_raw = RawChatMessage {
            message_id: "m-bad-dim".into(),
            session_id: "grp-overseas-01".into(),
            session_title: "北美商超五金项目交付群".into(),
            sender_id: "u1".into(),
            sender_name: "张明远".into(),
            timestamp: 1_800_000_000,
            msg_type: "text".into(),
            content: "测试错配维度".into(),
            quoted_sender: None,
            quoted_preview: None,
            transcript: None,
            source_channel: "mcp".into(),
        };
        let wrong_vec = vec![0.1_f32; 16];
        let dim_err = store.ingest_raw_message(&bad_raw, Some(&wrong_vec));
        assert!(matches!(
            dim_err,
            Err(WeSlackError::EmbeddingDimMismatch {
                expected: 64,
                actual: 16
            })
        ));

        // 重建为 32 维后应正常检索
        let rebuilt = store.rebuild_vector_index(32).expect("rebuild 32d");
        assert_eq!(rebuilt, 8);
        assert_eq!(store.locked_embedding_dim().unwrap(), 32);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_mcp_five_readonly_tools_and_pii_redaction() {
        let dir = temp_workspace_dir("mcp");
        let db_path = dir.join("weslack.db");
        let mut store = HybridStore::open(&db_path).unwrap();
        seed_demo_workspace(&mut store).unwrap();

        let tools_resp = handle_mcp_jsonrpc(&store, &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }));
        let tools = tools_resp["result"]["tools"].as_array().unwrap();
        let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
        assert_eq!(
            names,
            vec![
                "get_recent_sessions",
                "get_chat_history",
                "search_messages",
                "get_contacts",
                "get_new_messages",
                "get_memory_profiles",
                "investigate_brief",
                "get_graph_neighbors",
                "get_entity_journey",
                "compare_activity_periods",
                "list_proactive_feed",
                "list_agent_tasks",
                "list_commitments",
                "get_agenda_availability",
                "get_owner_style_profile",
                "draft_followup_reply",
                "search_materials_and_moments",
                "list_local_skills",
                "save_staged_reply_draft"
            ]
        );

        // 验证 FamilyInner 隐私硬锁在 MCP get_contacts 中强制过滤
        store
            .upsert_session("fam-mcp-guard", "老爸家庭私聊", false, 2, true, false)
            .unwrap();
        store
            .set_session_circle("fam-mcp-guard", crate::models::CircleTier::FamilyInner, None)
            .unwrap();
        let _ = store.ingest_raw_message(
            &RawChatMessage {
                message_id: "m-fam-mcp-1".into(),
                session_id: "fam-mcp-guard".into(),
                session_title: "老爸家庭私聊".into(),
                sender_id: "dad-wx".into(),
                sender_name: "老爸".into(),
                timestamp: 1_800_000_000,
                msg_type: "text".into(),
                content: "体检报告放在家里书桌了".into(),
                quoted_sender: None,
                quoted_preview: None,
                transcript: None,
                source_channel: "mcp".into(),
            },
            None,
        );
        let contacts_call = handle_mcp_jsonrpc(
            &store,
            &json!({
                "jsonrpc": "2.0",
                "id": 99,
                "method": "tools/call",
                "params": {
                    "name": "get_contacts",
                    "arguments": { "query": "老爸" }
                }
            }),
        );
        assert_eq!(contacts_call["result"]["isError"], false);
        let contacts_text = contacts_call["result"]["content"][0]["text"].as_str().unwrap();
        assert!(
            !contacts_text.contains("老爸"),
            "MCP get_contacts 不得泄露 FamilyInner 联系人: {contacts_text}"
        );

        let search_call = handle_mcp_jsonrpc(
            &store,
            &json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "search_messages",
                    "arguments": { "query": "候选人薪酬总包", "top_k": 3 }
                }
            }),
        );
        assert_eq!(search_call["result"]["isError"], false);
        let text_out = search_call["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text_out.contains("m-201"));

        let scrubbed = redact_sensitive_for_llm("客户手机13812345678请回电，临时测试 key sk-abcdef1234567890xyz");
        assert!(scrubbed.contains("手机138****5678请回电"));
        assert!(!scrubbed.contains("13812345678"));
        assert!(!scrubbed.contains("sk-abcdef"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_beeper_source_mapping_and_optin_whitelist() {
        use crate::beeper_adapter::{map_message, map_session};

        let chat = json!({
            "id": "!room:beeper.com", "title": "北美五金交付群", "network": "WhatsApp",
            "type": "group", "participants": { "total": 7 }
        });
        let session = map_session(&chat);
        assert_eq!(session.session_id, "beeper:!room:beeper.com");
        assert!(session.is_group);
        assert_eq!(session.participant_count, 7);

        let raw = map_message("!room:beeper.com", "北美五金交付群", &json!({
            "id": "$evt1", "senderID": "@seller:beeper.com", "senderName": "王总",
            "timestamp": "2026-11-29T10:00:00.000Z", "text": "宁波港 FOB 报价 USD 1.85",
            "attachments": []
        }));
        assert_eq!(raw.source_channel, "beeper");
        assert_eq!(raw.message_id, "beeper:$evt1");
        assert_eq!(raw.session_id, "beeper:!room:beeper.com");
        assert_eq!(raw.msg_type, "text");
        assert!(raw.timestamp > 1_700_000_000);

        let dir = temp_workspace_dir("beeper");
        let db_path = dir.join("weslack.db");
        let mut store = HybridStore::open(&db_path).unwrap();
        // 默认白名单关闭：未显式授权时拒绝入库，和微信单渠道红线完全一致。
        assert!(matches!(
            store.ingest_raw_message(&raw, None),
            Err(WeSlackError::SessionNotWhitelisted(_))
        ));
        store.upsert_session(&raw.session_id, &raw.session_title, true, 7, true, false).unwrap();
        assert!(store.ingest_raw_message(&raw, None).unwrap().is_some());
        let hits = store.hybrid_search("宁波港 FOB 报价", Some(&raw.session_id), 5).unwrap();
        assert_eq!(hits.hits[0].message.message_id, "beeper:$evt1");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_cloud_insight_contract_rejects_raw_canary() {
        use crate::cloud_events::{action_insight, redact_for_cloud, topic_insight};
        use crate::models::{ActionTodo, ThreadClusterCard, TodoCategory};

        assert!(redact_for_cloud("RAW_CANARY_SECRET").is_err());
        assert!(redact_for_cloud("sk-abcdef1234567890xyz").unwrap().contains("[REDACTED]"));

        let card = ThreadClusterCard {
            cluster_id: "c1".into(), session_id: "grp-1".into(), topic_title: "宁波港报价".into(),
            conclusion: "FOB USD 1.85".into(), participants: vec!["A".into(), "B".into()],
            pending_decisions: vec!["确认柜期".into()], message_ids: vec!["m1".into(), "m2".into()],
            start_ts: 1_700_000_000, end_ts: 1_700_003_600, engine_source: "rule".into(),
        };
        let topic = topic_insight(&card, "secret", "acc_001", 1, "宁波港客户群").unwrap();
        assert_eq!(topic.privacy.contains_raw_messages, false);
        assert_eq!(topic.account_id, "acc_001");
        assert!(!format!("{:?}", topic.source).contains("grp-1"));
        assert!(!format!("{:?}", topic).contains("m1"));
        assert_eq!(topic.topic.as_ref().unwrap().message_count, 2);

        let todo = ActionTodo {
            todo_id: "t1".into(), session_id: "grp-1".into(), session_title: "客户群".into(),
            title: "周五前报价".into(), category: TodoCategory::Quote, due_hint: Some("周五".into()),
            amount_hint: Some("USD 1.85".into()), owner_name: "王总".into(), completed: false,
            source_message_id: "m-raw".into(), source_excerpt: "RAW_CANARY".into(),
            pushed_targets: vec![], created_at: 1_700_000_000,
        };
        let action = action_insight(&todo, "secret", "local", 1).unwrap();
        assert!(!format!("{:?}", action).contains("RAW_CANARY"));
        assert!(!format!("{:?}", action).contains("m-raw"));
        assert_eq!(action.action.as_ref().unwrap().status, crate::cloud_events::ActionStatus::Open);
    }

    #[test]
    fn test_beeper_loopback_guard_rejects_lookalike_hosts() {
        use crate::beeper_adapter::BeeperAdapter;
        use crate::models::AppSettings;
        std::env::set_var("WESLACK_BEEPER_TOKEN", "test-token");
        let mut settings = AppSettings::default();
        settings.beeper_api_base = "http://127.0.0.1.evil.com/v1".into();
        assert!(BeeperAdapter::from_settings(&settings).is_err());
        settings.beeper_api_base = "http://127.0.0.1@evil.com/v1".into();
        assert!(BeeperAdapter::from_settings(&settings).is_err());
        settings.beeper_api_base = "http://127.0.0.1:23373/v1".into();
        assert!(BeeperAdapter::from_settings(&settings).is_ok());
    }

    #[test]
    fn test_window_snap_geometry_and_loopback_webhook_delivery() {
        let screen = Rect { x: 0, y: 25, width: 1440, height: 875 };
        let wechat = Rect { x: 120, y: 60, width: 860, height: 720 };
        let plan_right = compute_sidecar_snap(Some(wechat), true, screen, 380, 6, false, "test");
        assert_eq!(plan_right.snapped_edge, "right");
        assert_eq!(plan_right.sidecar_rect.x, 120 + 860 + 6);
        assert!(plan_right.should_show_sidecar);

        // 当微信贴近屏幕右边缘时，自动翻转吸附到左侧
        let wechat_right_edge = Rect { x: 560, y: 60, width: 860, height: 720 };
        let plan_left = compute_sidecar_snap(Some(wechat_right_edge), true, screen, 380, 6, false, "test");
        assert_eq!(plan_left.snapped_edge, "left");
        assert_eq!(plan_left.sidecar_rect.x, 560 - 6 - 380);

        // UIPI 权限不匹配降级提示
        let plan_uipi = compute_sidecar_snap(Some(wechat), true, screen, 380, 6, true, "win");
        assert!(plan_uipi.uipi_mismatch);
        assert_eq!(plan_uipi.snapped_edge, "standalone-uipi-fallback");

        // 本机回环测试飞书 Webhook 真实 HTTP 200 投递
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let port = listener.local_addr().unwrap().port();
        let handle = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(500)));
                let mut acc = Vec::new();
                let mut buf = [0u8; 4096];
                loop {
                    match stream.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            acc.extend_from_slice(&buf[..n]);
                            if String::from_utf8_lossy(&acc).contains("feishu-bitable-bridge/v1") {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
                let req_str = String::from_utf8_lossy(&acc).to_string();
                let resp = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\n\r\n{\"code\":0}\n";
                let _ = stream.write_all(resp.as_bytes());
                req_str
            } else {
                String::new()
            }
        });

        let dir = temp_workspace_dir("webhook");
        let db_path = dir.join("weslack.db");
        let mut store = HybridStore::open(&db_path).unwrap();
        seed_demo_workspace(&mut store).unwrap();
        let mut settings = store.load_settings().unwrap();
        settings.feishu_webhook_url = format!("http://127.0.0.1:{}/feishu-hook", port);
        store.save_settings(&settings).unwrap();

        let todos = store.list_todos(Some("grp-overseas-01")).unwrap();
        assert!(!todos.is_empty());
        let first_id = todos[0].todo_id.clone();

        let rpc_res = crate::rpc::dispatch_rpc(
            &db_path,
            "push_todo_external",
            &json!({ "todo_id": first_id, "target": "feishu", "dry_run": false }),
        );
        assert_eq!(rpc_res["ok"], true);
        assert_eq!(rpc_res["data"]["receipt"]["status_code"], 200);
        let captured = handle.join().unwrap();
        assert!(captured.contains("feishu-bitable-bridge/v1"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_wechat_vault_adapter_reuse_and_optin_whitelist() {
        use crate::vault_adapter::WechatVaultAdapter;

        // 1. 验证本机真实安装的 ~/.local/bin/wechat-vault 只读状态探测（不读取或输出任何私密原文）
        let host_vault = WechatVaultAdapter::new(None, None, None);
        if host_vault.is_installed() {
            let st = host_vault.status();
            assert!(st.cli_installed);
            if st.vault_ready {
                assert!(st.available_db_count >= 1);
            }
        }

        // 2. 用合成 mock wechat-vault CLI 验证增量解密 FTS 容错、会话默认未授权隔离与授权后历史拉取
        let dir = temp_workspace_dir("vault-bridge");
        std::fs::create_dir_all(&dir).unwrap();
        let mock_cli = dir.join("mock-wechat-vault.sh");
        let script = r#"#!/bin/sh
case "$1" in
  status)
    echo '{"decrypted_dir":"/tmp/mock","exists":true,"databases":[{"path":"session/session.db","available":true},{"path":"message/message_0.db","available":true}]}'
    ;;
  decrypt)
    echo "Incremental refresh... Done: 2 databases updated (FTS skipped)"
    exit 1
    ;;
  sessions)
    echo '[{"chat":"精密模具出口跟单群","username":"room_mold_01@chatroom","is_group":true,"unread":3,"last_message":"周五装柜","msg_type":"文本","sender":"刘经理","timestamp":1795730000,"time":"2026-11-27 10:00:00"}]'
    ;;
  history)
    echo '{"chat":"精密模具出口跟单群","username":"room_mold_01@chatroom","count":2,"messages":[{"db":"message_0.db","table":"Msg_1","local_id":901,"server_id":9001,"type":"文本","local_type":1,"sender":"刘经理","sender_username":"wxid_mock_liu","timestamp":1795730010,"time":"2026-11-27 10:00:10","content":"@我 模具尾款 USD 12,000 水单已到，请周四前安排深圳盐田港订舱"},{"db":"message_0.db","table":"Msg_1","local_id":902,"server_id":9002,"type":"语音","local_type":34,"sender":"王厂长","sender_username":"wxid_mock_wang","timestamp":1795730050,"time":"2026-11-27 10:00:50","content":"[语音，约 11.2 秒]"}]}'
    ;;
  *)
    exit 2
    ;;
esac
"#;
        std::fs::write(&mock_cli, script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&mock_cli, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        let db_path = dir.join("weslack.db");
        let store = HybridStore::open(&db_path).unwrap();
        let mut settings = store.load_settings().unwrap();
        settings.vault_cli_path = mock_cli.to_string_lossy().to_string();
        store.save_settings(&settings).unwrap();
        drop(store);

        // 同步会话列表：新导入的真实微信群必须默认 whitelisted=false（严格 opt-in）
        let sync_sess = crate::rpc::dispatch_rpc(
            &db_path,
            "sync_vault_sessions",
            &json!({ "limit": 10 }),
        );
        assert_eq!(sync_sess["ok"], true);
        assert_eq!(sync_sess["data"]["imported"], 1);

        // 未授权前拉取历史必须被硬闸拦截并返回 ERR_SESSION_NOT_WHITELISTED
        let blocked = crate::rpc::dispatch_rpc(
            &db_path,
            "sync_vault_history",
            &json!({ "session_id": "room_mold_01@chatroom" }),
        );
        assert_eq!(blocked["ok"], false);
        assert_eq!(blocked["error"]["error_code"], "ERR_SESSION_NOT_WHITELISTED");

        // 显式授权白名单后，启用 refresh_incremental（含 FTS 非零退出 Done: 容错）拉取并聚类
        let _ = crate::rpc::dispatch_rpc(
            &db_path,
            "set_session_whitelist",
            &json!({ "session_id": "room_mold_01@chatroom", "whitelisted": true }),
        );
        let hist = crate::rpc::dispatch_rpc(
            &db_path,
            "sync_vault_history",
            &json!({ "session_id": "room_mold_01@chatroom", "refresh_incremental": true, "limit": 50 }),
        );
        assert_eq!(hist["ok"], true);
        assert_eq!(hist["data"]["inserted"], 2);
        assert!(!hist["data"]["clusters"].as_array().unwrap().is_empty());
        assert!(!hist["data"]["todos"].as_array().unwrap().is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    static PROVIDER_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn test_provider_config_0600_key_isolation_and_loopback_guard() {
        use crate::provider_config::{
            load_provider_config_from, to_public_settings, update_provider_config_at,
        };
        let _guard = PROVIDER_ENV_LOCK.lock().unwrap();
        let dir = temp_workspace_dir("provider-cfg");
        let cfg_path = dir.join("config.json");

        // 1. 保存 BYO-Key 并验证 0700/0600 权限与公开视图绝不回传明文密钥
        let synthetic_token = "tok-synthetic-test-001";
        let updated = update_provider_config_at(
            &cfg_path,
            &json!({
                "active": "byok",
                "providers": {
                    "byok": {
                        "base_url": "https://api.example.invalid/v1",
                        "model": "deepseek-reasoner",
                        "api_key": synthetic_token
                    }
                }
            }),
            None,
        )
        .expect("save byok config");

        let (dir_mode, file_mode) =
            verify_secure_permissions(&dir, Some(&cfg_path)).expect("verify 0700/0600");
        assert_eq!(dir_mode, 0o700);
        assert_eq!(file_mode, Some(0o600));

        let pub_view = to_public_settings(&updated);
        assert!(pub_view.leaves_computer);
        assert_eq!(pub_view.destination_host.as_deref(), Some("api.example.invalid"));
        assert!(pub_view.providers.byok.has_saved_key);
        let pub_json = serde_json::to_string(&pub_view).unwrap();
        assert!(!pub_json.contains(synthetic_token));

        // 2. 留空 api_key 保存时必须保留已存密钥
        let preserved = update_provider_config_at(
            &cfg_path,
            &json!({
                "active": "byok",
                "providers": {
                    "byok": {
                        "base_url": "https://api.example.invalid/v1",
                        "model": "qwen-max",
                        "api_key": ""
                    }
                }
            }),
            None,
        )
        .expect("preserve saved key");
        assert_eq!(preserved.providers.byok.api_key, synthetic_token);
        assert_eq!(load_provider_config_from(&cfg_path, None).providers.byok.api_key, synthetic_token);

        // 3. local 槽位拒绝非回环、伪造回环域名、反斜杠与 IPv6 后缀绕过
        for bad_url in [
            "http://127.0.0.1.evil.com:11434",
            "http://127.0.0.1@evil.com:11434",
            "http://evil.com\\@127.0.0.1:11434",
            "http://[::1].evil.com:11434",
            "https://api.deepseek.com/v1",
        ] {
            let err = update_provider_config_at(
                &cfg_path,
                &json!({
                    "active": "local",
                    "providers": { "local": { "base_url": bad_url, "model": "qwen2.5:7b" } }
                }),
                None,
            );
            assert!(err.is_err(), "expected local slot to reject {}", bad_url);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_deep_analysis_think_strip_400_retry_and_archive_search() {
        let _guard = PROVIDER_ENV_LOCK.lock().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock llm");
        let port = listener.local_addr().unwrap().port();

        // 模拟不支持 response_format（第 1 次返回 400）且输出带 <think> 块和 length 截断标记的推理模型
        let server_handle = thread::spawn(move || {
            let mut req_bodies = Vec::new();
            for attempt in 0..2 {
                if let Ok((mut stream, _)) = listener.accept() {
                    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                    let mut raw = Vec::new();
                    let mut buf = [0u8; 4096];
                    loop {
                        match stream.read(&mut buf) {
                            Ok(0) => break,
                            Ok(n) => {
                                raw.extend_from_slice(&buf[..n]);
                                let txt = String::from_utf8_lossy(&raw);
                                if let Some(hdr_end) = txt.find("\r\n\r\n") {
                                    let hdrs = &txt[..hdr_end];
                                    let content_len = hdrs
                                        .lines()
                                        .find_map(|l| {
                                            let lower = l.to_lowercase();
                                            lower
                                                .strip_prefix("content-length:")
                                                .and_then(|v| v.trim().parse::<usize>().ok())
                                        })
                                        .unwrap_or(0);
                                    if raw.len() >= hdr_end + 4 + content_len {
                                        break;
                                    }
                                }
                            }
                            Err(_) => break,
                        }
                    }
                    let req_str = String::from_utf8_lossy(&raw).to_string();
                    req_bodies.push(req_str);
                    let resp = if attempt == 0 {
                        let body = r#"{"error":"response_format json_object unsupported"}"#;
                        format!(
                            "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        )
                    } else {
                        let payload = json!({
                            "choices": [{
                                "finish_reason": "length",
                                "message": {
                                    "content": "<think>先核对报价单版本冲突和违约金因果</think>{\"kind\":\"chat\",\"summary\":\"确认以最终确认版0605报价单为准，旧最终版作废。\",\"key_points\":[\"发现两份同名报价表\",\"财务核定单价RMB 18.5\"],\"people\":[{\"name\":\"张销售\",\"role\":\"业务员\"}],\"problems\":[{\"issue\":\"群里存在多个最终版表格\",\"cause\":\"缺少统一命名规则\"}],\"decisions\":[{\"decision\":\"以最终确认版0605为唯一口径\",\"reason\":\"原料涨价6%\"}],\"facts\":[\"RMB 18.5/套\",\"最终确认版0605\"],\"takeaways\":[\"上AI前必须先理顺版本台账\"],\"risks\":[\"旧表格仍留在群文件有误发风险\"],\"todos\":[{\"task\":\"发送最终确认版0605盖章PDF\",\"who\":\"财务\",\"due\":\"今天17:00前\"}],\"drafts\":[{\"tone\":\"定版确认\",\"text\":\"已核对，统一以最终确认版0605为准。\"}],\"tags\":[\"报价定版\",\"版本治理\"]}"
                                }
                            }]
                        })
                        .to_string();
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            payload.len(),
                            payload
                        )
                    };
                    let _ = stream.write_all(resp.as_bytes());
                    let _ = stream.flush();
                }
            }
            req_bodies
        });

        let dir = temp_workspace_dir("deep-archive");
        let db_path = dir.join("weslack.db");
        let cfg_path = dir.join("provider-config.json");
        let prev_cfg_env = std::env::var("WESLACK_CONFIG").ok();
        std::env::set_var("WESLACK_CONFIG", &cfg_path);

        let save_prov = crate::rpc::dispatch_rpc(
            &db_path,
            "save_provider_settings",
            &json!({
                "provider_settings": {
                    "active": "byok",
                    "providers": {
                        "byok": {
                            "base_url": format!("http://127.0.0.1:{}/v1", port),
                            "model": "mock-reasoner",
                            "api_key": "tok-mock-002"
                        }
                    }
                }
            }),
        );
        assert_eq!(save_prov["ok"], true);
        assert!(!save_prov.to_string().contains("tok-mock-002"));

        let res = crate::rpc::dispatch_rpc(
            &db_path,
            "analyze_text",
            &json!({
                "chat": "制造厂报价定版群",
                "text": "张销售：群里最终版和最终确认版0605哪个准？客户手机 13812345678 催着要。"
            }),
        );
        assert_eq!(res["ok"], true, "analyze_text failed: {}", res);
        let entry = &res["data"]["entry"];
        let entry_id = entry["id"].as_i64().unwrap();
        assert_eq!(entry["deep"]["facts"][0], "RMB 18.5/套");
        assert_eq!(entry["deep"]["problems"][0]["issue"], "群里存在多个最终版表格");
        assert_eq!(entry["deep"]["decisions"][0]["decision"], "以最终确认版0605为唯一口径");
        assert!(entry["warning"].as_str().unwrap_or("").contains("截断"));

        // 验证第 1 次带 response_format、第 2 次自动移除且出站手机号已脱敏
        let captured = server_handle.join().unwrap();
        assert_eq!(captured.len(), 2);
        assert!(captured[0].contains("response_format"));
        assert!(!captured[1].contains("response_format"));
        assert!(!captured[1].contains("13812345678"));
        assert!(captured[1].contains("138****5678"));

        // 验证多词联合检索与待办转入 + 删除
        let listed = crate::rpc::dispatch_rpc(
            &db_path,
            "list_entries",
            &json!({ "query": "最终确认版0605 18.5" }),
        );
        assert_eq!(listed["ok"], true);
        assert_eq!(listed["data"]["entries"].as_array().unwrap().len(), 1);

        let promoted = crate::rpc::dispatch_rpc(
            &db_path,
            "promote_entry_todos",
            &json!({ "id": entry_id }),
        );
        assert_eq!(promoted["ok"], true);
        assert_eq!(promoted["data"]["promoted"], 1);

        let deleted = crate::rpc::dispatch_rpc(&db_path, "delete_entry", &json!({ "id": entry_id }));
        assert_eq!(deleted["ok"], true);
        assert_eq!(deleted["data"]["deleted"], true);

        match prev_cfg_env {
            Some(v) => std::env::set_var("WESLACK_CONFIG", v),
            None => std::env::remove_var("WESLACK_CONFIG"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
