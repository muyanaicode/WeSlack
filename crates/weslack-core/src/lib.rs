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
pub mod local_runtime;
pub mod mcp_bridge;
pub mod memory;
pub mod models;
pub mod net_guard;
pub mod ops_engine;
pub mod personal_brain;
pub mod proactive;
pub mod provider_config;
pub mod rpc;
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
                "compare_activity_periods"
            ]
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
