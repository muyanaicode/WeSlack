//! 100x Personal Agent Ops / Perception / Local AI / MCP / Handoff 集成验收测试。
//! 100% 离线确定性执行，覆盖：
//! 1. local-magpie 与 LocalAgent 诚实披露 leaves_computer=true 并强制 PII/密钥脱敏；
//! 2. 3 层本地零外泄推理路由（MLX-Serve 回环探测、FamilyInner 阻断云端、预算门控）；
//! 3. OCR 纯照片 `:no_text` 哨兵与媒体退避队列防毒丸饿死；
//! 4. 微信 4.x `mc`/`cc` 富 XML 选择修复与白名单附件安全提取/检索（拒软链 + 隔离家人）；
//! 5. 19 工具 MCP 超级工具集 + `get_contacts` 家人隐私修复 + 零 demo 污染；
//! 6. 无空格中文技能匹配、任务墓地自动闭环、`untrusted-context/v1` 提示词信封与 `ai_metering`；
//! 7. 多文件 2 秒回传 + 审计链 + 草稿清理。

use serde_json::{json, Value};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};
use weslack_core::agent_tasks::{
    approve_agent_task, reconcile_owner_replied_tasks, refresh_agent_tasks,
};
use weslack_core::ai_metering::{
    get_ai_usage_summary, init_metering_schema, record_ai_usage, save_ai_budget, AiUsageInput,
};
use weslack_core::deep_analysis::analyze_pasted_text;
use weslack_core::handoff::stage_agent_handoff_multi;
use weslack_core::local_runtime::{
    call_tiered_json, invalidate_local_runtime_cache, probe_local_inference_runtimes_cached,
    TieredPrivacyScope,
};
use weslack_core::mcp_bridge::{handle_mcp_jsonrpc, mcp_tools_manifest};
use weslack_core::models::{
    AgentTask, AppSettings, CircleTier, ContactEntry, MaterialAsset, MaterialKind, RawChatMessage,
};
use weslack_core::ops_engine::{
    get_session_draft, save_session_draft, upsert_commitment, verify_audit_chain,
    CommitmentUpsertInput,
};
use weslack_core::provider_config::{
    is_zero_egress_local_llm, slot_leaves_computer, to_public_settings, update_provider_config_at,
};
use weslack_core::skills_registry::{invalidate_skills_cache, match_skills_for_text};
use weslack_core::storage::HybridStore;
use weslack_core::vault_adapter::{
    extract_safe_attachment_text, index_whitelisted_attachment_texts, search_attachment_texts,
    select_richest_xml_payload,
};
use weslack_core::wechat_ocr::{
    extract_message_image_ocr, record_media_attempt_outcome, should_skip_media_attempt,
};

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "weslack-100x-ops-{}-{}",
        tag,
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn spawn_single_http_server(
    response_body: String,
) -> (u16, Arc<Mutex<String>>, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().unwrap().port();
    let captured = Arc::new(Mutex::new(String::new()));
    let cap_clone = Arc::clone(&captured);
    let handle = thread::spawn(move || {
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
                            let content_len = txt[..hdr_end]
                                .lines()
                                .find_map(|l| {
                                    l.to_lowercase()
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
            if let Ok(mut g) = cap_clone.lock() {
                *g = String::from_utf8_lossy(&raw).to_string();
            }
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                response_body.len(),
                response_body
            );
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
        }
    });
    (port, captured, handle)
}

#[test]
fn local_magpie_and_local_agent_disclose_leaves_computer_and_redact_pii() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("magpie-redact");
    let cfg_path = dir.join("config.json");

    // 1. MLX-Serve 回环是零云端外泄（leaves_computer=false）
    let mlx_cfg = update_provider_config_at(
        &cfg_path,
        &json!({
            "active": "local",
            "providers": {
                "local": {
                    "type": "openai",
                    "base_url": "http://127.0.0.1:11234/v1",
                    "model": "mlx-community/Qwen3.5-0.8B-MLX-4bit"
                }
            }
        }),
        None,
    )
    .expect("save mlx");
    assert!(!slot_leaves_computer(&mlx_cfg));
    assert!(is_zero_egress_local_llm(&mlx_cfg));
    assert!(!to_public_settings(&mlx_cfg).leaves_computer);

    // 2. LocalAgent 与 local-magpie 必须诚实披露 leaves_computer=true
    let la_cfg = update_provider_config_at(
        &cfg_path,
        &json!({
            "active": "local",
            "providers": {
                "local": { "type": "local_agent", "base_url": "", "model": "claude" }
            }
        }),
        None,
    )
    .expect("save local_agent");
    assert!(slot_leaves_computer(&la_cfg));
    assert!(to_public_settings(&la_cfg).leaves_computer);

    let body = json!({
        "choices": [{
            "message": {
                "content": "{\"kind\":\"chat\",\"summary\":\"脱敏校验通过\",\"key_points\":[],\"people\":[],\"problems\":[],\"decisions\":[],\"facts\":[],\"takeaways\":[],\"risks\":[],\"todos\":[],\"drafts\":[],\"tags\":[\"安全\"]}"
            },
            "finish_reason": "stop"
        }]
    })
    .to_string();
    let (port, captured, handle) = spawn_single_http_server(body);
    let magpie_url = format!("http://127.0.0.1:{port}");
    std::env::set_var("WESLACK_MAGPIE_BASE_URL", &magpie_url);
    std::env::set_var("WESLACK_CONFIG", &cfg_path);

    let magpie_cfg = update_provider_config_at(
        &cfg_path,
        &json!({
            "active": "local",
            "providers": {
                "local": {
                    "type": "openai",
                    "base_url": format!("{magpie_url}/v1"),
                    "model": "auto"
                }
            }
        }),
        None,
    )
    .expect("save magpie");
    assert!(slot_leaves_computer(&magpie_cfg));
    assert!(!is_zero_egress_local_llm(&magpie_cfg));
    assert!(to_public_settings(&magpie_cfg).leaves_computer);

    let res = analyze_pasted_text(
        "客户沟通 13812345678",
        "王总手机 13987654321，测试令牌 sk-secret1234567890abcdef 请保密",
        &AppSettings::default(),
    )
    .expect("analyze via magpie");
    assert_eq!(res.summary, "脱敏校验通过");
    handle.join().unwrap();

    let req_raw = captured.lock().unwrap().clone();
    assert!(!req_raw.contains("13812345678"), "chat phone leaked to magpie");
    assert!(!req_raw.contains("13987654321"), "body phone leaked to magpie");
    assert!(!req_raw.contains("sk-secret1234567890abcdef"), "secret leaked to magpie");

    std::env::remove_var("WESLACK_MAGPIE_BASE_URL");
    std::env::remove_var("WESLACK_CONFIG");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn tiered_local_router_discovers_mlx_and_enforces_family_and_budget_locks() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("tiered-router");
    let db_path = dir.join("weslack.db");
    let cfg_path = dir.join("config.json");
    let store = HybridStore::open(&db_path).expect("open store");
    init_metering_schema(store.raw_conn()).expect("init metering");

    // 1. 模拟本机 MLX-Serve 零外泄回环（处理 TCP 探活、/v1/models 与 /v1/chat/completions）
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mlx stub");
    let mlx_port = listener.local_addr().unwrap().port();
    let mlx_thread = thread::spawn(move || {
        let mut handled_post = false;
        for _ in 0..6 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(500)));
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            if n == 0 {
                continue;
            }
            let req = String::from_utf8_lossy(&buf[..n]);
            let body = if req.starts_with("GET /v1/models") {
                r#"{"data":[{"id":"mlx-community/Qwen3.5-0.8B-MLX-4bit"}]}"#.to_string()
            } else {
                handled_post = true;
                r#"{"choices":[{"message":{"content":"<think>思考中</think>{\"ok\":true,\"tier\":\"mlx\"}"},"finish_reason":"stop"}],"usage":{"prompt_tokens":42,"completion_tokens":18}}"#.to_string()
            };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
            if handled_post {
                break;
            }
        }
    });

    std::env::set_var("WESLACK_MLX_SERVE_URL", format!("http://127.0.0.1:{mlx_port}/v1"));
    std::env::set_var("WESLACK_LLAMA_SERVER_URL", "http://127.0.0.1:1/v1");
    std::env::set_var("WESLACK_LMSTUDIO_URL", "http://127.0.0.1:1/v1");
    std::env::remove_var("WESLACK_LOCAL_RUNTIME_SKIP_PROBE");
    std::env::remove_var("WESLACK_DISABLE_AUTO_LOCAL_LLM");
    std::env::remove_var("WESLACK_BRAIN_MODE");
    invalidate_local_runtime_cache();

    let snap = probe_local_inference_runtimes_cached();
    let pref = snap.preferred_zero_egress.expect("must detect mlx-serve");
    assert_eq!(pref.id, "mlx-serve");
    assert_eq!(
        pref.default_model.as_deref(),
        Some("mlx-community/Qwen3.5-0.8B-MLX-4bit")
    );

    // 默认离线 local-rule-v2 自动借力零外泄 MLX-Serve（且允许处理 LocalZeroEgressOnly / FamilyInner）
    let default_cfg = update_provider_config_at(&cfg_path, &json!({ "active": "local" }), None).unwrap();
    let res = call_tiered_json(
        Some(store.raw_conn()),
        &default_cfg,
        TieredPrivacyScope::LocalZeroEgressOnly,
        "test_family",
        "sys",
        "妈妈说晚上回家吃饭",
        128,
    )
    .expect("mlx tier 1 succeeds");
    assert_eq!(res.tier, 1);
    assert!(!res.leaves_computer);
    assert_eq!(res.value["tier"], json!("mlx"));
    mlx_thread.join().unwrap();

    // 2. 禁用自动本地回环后，验证 BYOK 槽位对 LocalZeroEgressOnly 绝对阻断 + 超预算阻断
    std::env::set_var("WESLACK_DISABLE_AUTO_LOCAL_LLM", "1");
    let byok_cfg = update_provider_config_at(
        &cfg_path,
        &json!({
            "active": "byok",
            "providers": {
                "byok": {
                    "type": "openai",
                    "base_url": "http://127.0.0.1:1/v1",
                    "model": "deepseek-chat",
                    "api_key": "k-test"
                }
            }
        }),
        None,
    )
    .unwrap();
    assert!(call_tiered_json(
        Some(store.raw_conn()),
        &byok_cfg,
        TieredPrivacyScope::LocalZeroEgressOnly,
        "fam_block",
        "sys",
        "家庭私密",
        64,
    )
    .is_none());

    // 预算强制阻断测试
    let now_ts = chrono::Utc::now().timestamp();
    save_ai_budget(store.raw_conn(), "global", 1_000, "USD", "daily", true, now_ts).unwrap();
    record_ai_usage(
        store.raw_conn(),
        &AiUsageInput {
            execution_id: "over-budget-1".into(),
            provider: "openai".into(),
            model: "deepseek-chat".into(),
            billing_mode: "api_key".into(),
            currency: "USD".into(),
            input_tokens: 1000,
            output_tokens: 500,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            reasoning_tokens: 0,
            explicit_cost_micro: Some(50_000),
            rounds_count: 1,
            context_breakdown: json!({}),
            session_scope_hash: "s".into(),
            created_at_ts: now_ts,
        },
    )
    .unwrap();
    assert!(call_tiered_json(
        Some(store.raw_conn()),
        &byok_cfg,
        TieredPrivacyScope::StandardAllowConfiguredCloud,
        "budget_block",
        "sys",
        "普通业务",
        64,
    )
    .is_none());

    std::env::remove_var("WESLACK_MLX_SERVE_URL");
    std::env::remove_var("WESLACK_LLAMA_SERVER_URL");
    std::env::remove_var("WESLACK_LMSTUDIO_URL");
    std::env::remove_var("WESLACK_DISABLE_AUTO_LOCAL_LLM");
    invalidate_local_runtime_cache();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ocr_no_text_sentinel_and_media_backoff_prevent_queue_starvation() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("ocr-backoff");
    let db_path = dir.join("weslack.db");
    let photo_path = dir.join("pure-photo.png");
    fs::write(
        &photo_path,
        b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x02\x00\x00\x00\x90wS\xde",
    )
    .unwrap();

    // 模拟识别引擎正常退出但输出为空（无文字照片）
    let empty_ocr = dir.join("mock-empty-ocr.sh");
    fs::write(&empty_ocr, "#!/bin/sh\nexit 0\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&empty_ocr, fs::Permissions::from_mode(0o755)).unwrap();
    }

    let mut store = HybridStore::open(&db_path).unwrap();
    store
        .upsert_session("s-ocr", "客户群", true, 5, true, false)
        .unwrap();
    let now = 1_800_500_000i64;
    store
        .ingest_raw_message(
            &RawChatMessage {
                message_id: "img-photo-1".into(),
                session_id: "s-ocr".into(),
                session_title: "客户群".into(),
                sender_id: "u1".into(),
                sender_name: "客户".into(),
                timestamp: now,
                msg_type: "image".into(),
                content: "[图片]".into(),
                quoted_sender: None,
                quoted_preview: None,
                transcript: None,
                source_channel: "wechat_vault".into(),
            },
            None,
        )
        .unwrap();

    std::env::set_var("WESLACK_IMAGE_OCR_CMD", &empty_ocr);
    let (rec, msg) = extract_message_image_ocr(&store, "img-photo-1", Some(&photo_path))
        .expect("empty-text photo should record sentinel instead of throwing error");
    assert!(rec.engine.ends_with(":no_text"));
    assert!(rec.extracted_text.is_empty());
    assert!(
        !msg.display_text.starts_with("[图片文字]"),
        "pure photo display_text must not be overwritten with blank OCR prefix"
    );
    assert!(should_skip_media_attempt(
        store.raw_conn(),
        "img-photo-1",
        "ocr",
        now + 10
    ));

    // 连续 4 次失败后自动转入 permanent_failed
    for step in 0..4 {
        record_media_attempt_outcome(
            store.raw_conn(),
            "voice-poison-1",
            "voice",
            "retry",
            "missing blob",
            now + step * 1000,
        )
        .unwrap();
    }
    assert!(should_skip_media_attempt(
        store.raw_conn(),
        "voice-poison-1",
        "voice",
        now + 100_000
    ));

    std::env::remove_var("WESLACK_IMAGE_OCR_CMD");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn vault_xml_selector_and_safe_attachment_indexing_work() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // 1. mc 为短发送者前缀时必须优先选用含完整 XML 的 cc
    let picked = select_richest_xml_payload(
        Some("wxid_sender:\n".to_string()),
        Some("<msg><appmsg><title>合并转发</title><recorditem>...</recorditem></appmsg></msg>".to_string()),
    )
    .expect("must pick cc");
    assert!(picked.contains("<recorditem>"));

    // 2. 附件安全提取（拒绝软链）+ 白名单索引 + 隔离 FamilyInner
    let dir = temp_dir("attach-idx");
    let db_path = dir.join("weslack.db");
    let files_dir = dir.join("wechat-files");
    fs::create_dir_all(&files_dir).unwrap();
    let biz_doc = files_dir.join("报价方案.md");
    fs::write(&biz_doc, "# 迪凯报价方案\n最终含税总价 RMB 168,000，含英文站同步交付。").unwrap();
    let fam_doc = files_dir.join("家人体检.txt");
    fs::write(&fam_doc, "FAMILY_PRIVATE_REPORT_XYZ").unwrap();

    #[cfg(unix)]
    {
        let sym = files_dir.join("evil.txt");
        std::os::unix::fs::symlink(&biz_doc, &sym).unwrap();
        assert!(extract_safe_attachment_text(&sym, 1000).is_err());
    }

    let mut store = HybridStore::open(&db_path).unwrap();
    let now = 1_800_600_000i64;
    store.upsert_session("s-biz", "迪凯客户群", true, 5, true, false).unwrap();
    store.upsert_session("s-fam", "相亲相爱一家人", true, 4, true, false).unwrap();
    store
        .ingest_raw_message(
            &RawChatMessage {
                message_id: "m-att-biz".into(),
                session_id: "s-biz".into(),
                session_title: "迪凯客户群".into(),
                sender_id: "u1".into(),
                sender_name: "客户".into(),
                timestamp: now,
                msg_type: "link_or_file".into(),
                content: format!("[文件] 报价方案.md {}", biz_doc.display()),
                quoted_sender: None,
                quoted_preview: None,
                transcript: None,
                source_channel: "wechat_vault".into(),
            },
            None,
        )
        .unwrap();
    store
        .ingest_raw_message(
            &RawChatMessage {
                message_id: "m-att-fam".into(),
                session_id: "s-fam".into(),
                session_title: "相亲相爱一家人".into(),
                sender_id: "u-mom".into(),
                sender_name: "妈妈".into(),
                timestamp: now,
                msg_type: "link_or_file".into(),
                content: format!("[文件] 家人体检.txt {}", fam_doc.display()),
                quoted_sender: None,
                quoted_preview: None,
                transcript: None,
                source_channel: "wechat_vault".into(),
            },
            None,
        )
        .unwrap();

    let count = index_whitelisted_attachment_texts(&store, now - 3600, 5, now).unwrap();
    assert_eq!(count, 2);

    let safe_hits = search_attachment_texts(store.raw_conn(), "168,000", false, 10).unwrap();
    assert_eq!(safe_hits.len(), 1);
    assert_eq!(safe_hits[0].file_name, "报价方案.md");

    let fam_blocked = search_attachment_texts(store.raw_conn(), "FAMILY_PRIVATE", false, 10).unwrap();
    assert!(fam_blocked.is_empty(), "FamilyInner attachment text must be blocked when include_family=false");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn mcp_super_toolkit_filters_family_contacts_and_runs_new_tools() {
    let dir = temp_dir("mcp-super");
    let db_path = dir.join("weslack.db");
    let mut store = HybridStore::open(&db_path).unwrap();
    let now = 1_800_700_000i64;

    let manifest = mcp_tools_manifest();
    let tools = manifest["tools"].as_array().expect("tools array");
    assert!(tools.len() >= 19, "expected >=19 MCP tools, got {}", tools.len());

    store.upsert_session("s-work", "客户交付群", true, 5, true, false).unwrap();
    store.upsert_session("s-mom", "妈妈", false, 2, true, false).unwrap();
    assert_eq!(
        store.get_session("s-mom").unwrap().unwrap().circle,
        CircleTier::FamilyInner
    );
    store
        .upsert_contact(&ContactEntry {
            contact_id: "s-mom".into(),
            display_name: "妈妈".into(),
            organization_hint: Some("家人".into()),
            role_hint: None,
        })
        .unwrap();
    store
        .upsert_contact(&ContactEntry {
            contact_id: "c-biz".into(),
            display_name: "张总".into(),
            organization_hint: Some("制造公司".into()),
            role_hint: Some("CEO".into()),
        })
        .unwrap();
    store
        .ingest_raw_message(
            &RawChatMessage {
                message_id: "m-work-1".into(),
                session_id: "s-work".into(),
                session_title: "客户交付群".into(),
                sender_id: "c-biz".into(),
                sender_name: "张总".into(),
                timestamp: now - 60,
                msg_type: "text".into(),
                content: "报价单发我确认一下".into(),
                quoted_sender: None,
                quoted_preview: None,
                transcript: None,
                source_channel: "wechat_vault".into(),
            },
            None,
        )
        .unwrap();
    upsert_commitment(
        store.raw_conn(),
        &CommitmentUpsertInput {
            commitment_id: None,
            scope_kind: "session".into(),
            scope_id: "s-work".into(),
            circle: "customer_delivery".into(),
            kind: "deliverable".into(),
            text: "今天发新版报价单".into(),
            waiting_on: "owner".into(),
            source_msg_id: "m-work-1".into(),
            evidence_excerpt: String::new(),
            due_at_ts: Some(now + 3600),
            author: "owner".into(),
            pinned: false,
        },
        now,
    )
    .unwrap();
    store
        .upsert_material(&MaterialAsset {
            asset_id: "fav-1".into(),
            title: "出口退税速查".into(),
            kind: MaterialKind::Snippet,
            file_path: String::new(),
            content_or_url: "机电出口退税 13%".into(),
            tags: "微信收藏".into(),
            use_count: 0,
            last_used_ts: 0,
            updated_at: now,
        })
        .unwrap();

    let call = |name: &str, args: Value| -> Value {
        handle_mcp_jsonrpc(
            &store,
            &json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": name, "arguments": args }
            }),
        )
    };

    // 1. get_contacts 必须过滤 FamilyInner 联系人
    let contacts_resp = call("get_contacts", json!({}));
    assert_eq!(contacts_resp["result"]["isError"], json!(false));
    let contacts_txt = contacts_resp["result"]["content"][0]["text"].as_str().unwrap_or("");
    assert!(contacts_txt.contains("张总"));
    assert!(!contacts_txt.contains("妈妈"), "FamilyInner contact leaked in MCP get_contacts");

    // 2. list_commitments / get_owner_style_profile / search_materials_and_moments / draft_followup_reply / save_staged_reply_draft
    let cmts = call("list_commitments", json!({ "waiting_on": "owner" }));
    assert_eq!(cmts["result"]["isError"], json!(false));
    assert!(cmts["result"]["content"][0]["text"].as_str().unwrap_or("").contains("新版报价单"));

    let style = call("get_owner_style_profile", json!({}));
    assert_eq!(style["result"]["isError"], json!(false));

    let mats = call("search_materials_and_moments", json!({ "query": "退税" }));
    assert_eq!(mats["result"]["isError"], json!(false));
    assert!(mats["result"]["content"][0]["text"].as_str().unwrap_or("").contains("出口退税速查"));

    let draft_ok = call("draft_followup_reply", json!({ "session_id": "s-work", "save": false }));
    assert_eq!(draft_ok["result"]["isError"], json!(false));

    let draft_fam = call("draft_followup_reply", json!({ "session_id": "s-mom", "save": false }));
    assert_eq!(draft_fam["result"]["isError"], json!(true));

    let stage_ok = call(
        "save_staged_reply_draft",
        json!({ "session_id": "s-work", "draft_text": "好 我下午发新版报价单给你" }),
    );
    assert_eq!(stage_ok["result"]["isError"], json!(false));
    let saved = get_session_draft(store.raw_conn(), "s-work").unwrap().expect("staged draft");
    assert!(saved.draft_text.contains("报价单"));

    let stage_fam = call(
        "save_staged_reply_draft",
        json!({ "session_id": "s-mom", "draft_text": "回家吃饭" }),
    );
    assert_eq!(stage_fam["result"]["isError"], json!(true));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn chinese_unspaced_skills_and_task_reconciliation_and_untrusted_prompt_work() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("skills-tasks");
    let skills_root = dir.join("skills");
    let geo_dir = skills_root.join("geo-seo-competitor-lens");
    fs::create_dir_all(&geo_dir).unwrap();
    fs::write(
        geo_dir.join("SKILL.md"),
        "---\nname: geo-seo-competitor-lens\ndescription: 竞对透视与GEO排名分析，对比外链与AI引用来源\n---\n# GEO\n",
    )
    .unwrap();

    std::env::set_var("WESLACK_SKILLS_DIRS", &skills_root);
    invalidate_skills_cache();
    let hits = match_skills_for_text("帮我看看竞对网站GEO排名分析情况", 3);
    assert!(!hits.is_empty(), "unspaced Chinese query must match geo-seo skill");
    assert_eq!(hits[0].name, "geo-seo-competitor-lens");
    std::env::remove_var("WESLACK_SKILLS_DIRS");
    invalidate_skills_cache();

    // 测试任务墓地自动闭环 + untrusted-context 包装 + suggested_reply 提取 + ai_metering
    let db_path = dir.join("weslack.db");
    let now = 1_800_800_000i64;
    let mut store = HybridStore::open(&db_path).unwrap();
    store.upsert_session("s-replied", "客户A", false, 2, true, false).unwrap();
    store.upsert_session("s-ack", "客户B", false, 2, true, false).unwrap();
    store.upsert_session("s-spam", "客户C", false, 2, true, false).unwrap();

    // 建两条来自 owner_me 的跨会话消息，确立主理人身份
    store
        .ingest_raw_message(
            &RawChatMessage {
                message_id: "m-in-1".into(),
                session_id: "s-replied".into(),
                session_title: "客户A".into(),
                sender_id: "u-a".into(),
                sender_name: "客户A".into(),
                timestamp: now - 500,
                msg_type: "text".into(),
                content: "请发方案".into(),
                quoted_sender: None,
                quoted_preview: None,
                transcript: None,
                source_channel: "wechat_vault".into(),
            },
            None,
        )
        .unwrap();
    store
        .ingest_raw_message(
            &RawChatMessage {
                message_id: "m-out-1".into(),
                session_id: "s-replied".into(),
                session_title: "客户A".into(),
                sender_id: "owner_me".into(),
                sender_name: "主理人".into(),
                timestamp: now - 200,
                msg_type: "text".into(),
                content: "方案已经发到你邮箱了 请查收".into(),
                quoted_sender: None,
                quoted_preview: None,
                transcript: None,
                source_channel: "wechat_vault".into(),
            },
            None,
        )
        .unwrap();
    store
        .ingest_raw_message(
            &RawChatMessage {
                message_id: "m-in-2".into(),
                session_id: "s-ack".into(),
                session_title: "客户B".into(),
                sender_id: "u-b".into(),
                sender_name: "客户B".into(),
                timestamp: now - 500,
                msg_type: "text".into(),
                content: "帮我改一下合同 13812345678".into(),
                quoted_sender: None,
                quoted_preview: None,
                transcript: None,
                source_channel: "wechat_vault".into(),
            },
            None,
        )
        .unwrap();
    store
        .ingest_raw_message(
            &RawChatMessage {
                message_id: "m-out-ack".into(),
                session_id: "s-ack".into(),
                session_title: "客户B".into(),
                sender_id: "owner_me".into(),
                sender_name: "主理人".into(),
                timestamp: now - 100,
                msg_type: "text".into(),
                content: "好的".into(),
                quoted_sender: None,
                quoted_preview: None,
                transcript: None,
                source_channel: "wechat_vault".into(),
            },
            None,
        )
        .unwrap();

    // 插入：已回复任务、纯客套任务、超期任务、同会话 3 条溢出任务
    for task in [
        AgentTask {
            task_id: "agt-replied".into(),
            created_ts: now - 400,
            updated_ts: now - 400,
            source_session_id: "s-replied".into(),
            source_session_title: "客户A".into(),
            source_message_ids: vec!["m-in-1".into()],
            title: "发方案".into(),
            trigger_text: "请发方案".into(),
            status: "proposed".into(),
            plan: String::new(),
            result: String::new(),
            agent_id: "claude".into(),
            run_pid: None,
        },
        AgentTask {
            task_id: "agt-ack-keep".into(),
            created_ts: now - 400,
            updated_ts: now - 400,
            source_session_id: "s-ack".into(),
            source_session_title: "客户B".into(),
            source_message_ids: vec!["m-in-2".into()],
            title: "改合同".into(),
            trigger_text: "帮我改一下合同 13812345678 sk-secret1234567890".into(),
            status: "proposed".into(),
            plan: String::new(),
            result: String::new(),
            agent_id: "claude".into(),
            run_pid: None,
        },
        AgentTask {
            task_id: "agt-old".into(),
            created_ts: now - 20 * 86_400,
            updated_ts: now - 20 * 86_400,
            source_session_id: "s-spam".into(),
            source_session_title: "客户C".into(),
            source_message_ids: vec![],
            title: "超期旧单".into(),
            trigger_text: "旧事".into(),
            status: "proposed".into(),
            plan: String::new(),
            result: String::new(),
            agent_id: "claude".into(),
            run_pid: None,
        },
    ] {
        store.insert_agent_task(&task).unwrap();
    }
    for i in 1..=3 {
        store
            .insert_agent_task(&AgentTask {
                task_id: format!("agt-spam-{i}"),
                created_ts: now - (4 - i) * 60,
                updated_ts: now - (4 - i) * 60,
                source_session_id: "s-spam".into(),
                source_session_title: "客户C".into(),
                source_message_ids: vec![],
                title: format!("同会话提案 {i}"),
                trigger_text: format!("内容 {i}"),
                status: "proposed".into(),
                plan: String::new(),
                result: String::new(),
                agent_id: "claude".into(),
                run_pid: None,
            })
            .unwrap();
    }

    let closed = reconcile_owner_replied_tasks(&store, now).unwrap();
    assert!(closed >= 3, "expected replied + old + overflow closed, got {closed}");
    assert_eq!(store.get_agent_task("agt-replied").unwrap().unwrap().status, "done");
    assert_eq!(store.get_agent_task("agt-ack-keep").unwrap().unwrap().status, "proposed");
    assert_eq!(store.get_agent_task("agt-old").unwrap().unwrap().status, "dismissed");
    let spam_open = store
        .list_agent_tasks(50)
        .unwrap()
        .into_iter()
        .filter(|t| t.source_session_id == "s-spam" && t.status == "proposed")
        .count();
    assert_eq!(spam_open, 2, "per-session proposed tasks must cap at 2");
    drop(store);

    // 验证 approve_agent_task 提示词含 untrusted-context 信封 + 脱敏 + 提取建议回复 + 记录 usage
    let mock_claude = dir.join("mock-claude.sh");
    fs::write(
        &mock_claude,
        r#"#!/bin/sh
printf '%s\n' '{"result":"已核对合同\n【建议群回复】\n好 合同已改好发你\nNEEDS_CONFIRMATION: 确认后发群","usage":{"input_tokens":500,"output_tokens":120},"total_cost_usd":0.012,"num_turns":2}'
"#,
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&mock_claude, fs::Permissions::from_mode(0o755)).unwrap();
    }
    std::env::set_var("WESLACK_AGENT_CLAUDE_BIN", &mock_claude);
    approve_agent_task(&db_path, "agt-ack-keep", Some("claude")).expect("approve");
    let prompt_txt = fs::read_to_string(dir.join("agent-runs/agt-ack-keep/prompt.txt")).unwrap();
    assert!(prompt_txt.contains("<<<UNTRUSTED_CONTEXT"));
    assert!(!prompt_txt.contains("13812345678"));
    assert!(!prompt_txt.contains("sk-secret1234567890"));

    for _ in 0..40 {
        refresh_agent_tasks(&db_path).unwrap();
        let st = HybridStore::open(&db_path).unwrap();
        if st.get_agent_task("agt-ack-keep").unwrap().unwrap().status == "needs_confirmation" {
            let ready = st
                .list_proactive_items(None, false, 50)
                .unwrap()
                .into_iter()
                .find(|i| i.item_id == "pi-ready-agt-ack-keep")
                .expect("pi-ready created");
            assert!(
                ready.suggested_reply.contains("合同已改好"),
                "pi-ready must populate suggested_reply: {:?}",
                ready.suggested_reply
            );
            let usage = get_ai_usage_summary(st.raw_conn(), 7, chrono::Utc::now().timestamp()).unwrap();
            assert!(usage["totals"]["input_tokens"].as_i64().unwrap_or(0) >= 500);
            break;
        }
        thread::sleep(std::time::Duration::from_millis(80));
    }

    std::env::remove_var("WESLACK_AGENT_CLAUDE_BIN");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn multi_file_handoff_records_audit_and_clears_session_draft() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    std::env::set_var("WESLACK_NO_OSASCRIPT", "1");
    let dir = temp_dir("multi-handoff");
    let db_path = dir.join("weslack.db");
    let f1 = dir.join("方案A.md");
    let f2 = dir.join("报价B.csv");
    fs::write(&f1, "a").unwrap();
    fs::write(&f2, "b").unwrap();

    let store = HybridStore::open(&db_path).unwrap();
    store.upsert_session("s-h1", "交付群", true, 4, true, false).unwrap();
    save_session_draft(store.raw_conn(), "s-h1", "暂存草稿", "manual", 1_800_900_000).unwrap();
    drop(store);

    let res = stage_agent_handoff_multi(
        Some(&db_path),
        Some("s-h1"),
        "bundle_handoff",
        Some("好 两份资料已备齐"),
        &[
            f1.to_string_lossy().to_string(),
            f2.to_string_lossy().to_string(),
        ],
        false,
    )
    .expect("multi handoff");
    assert_eq!(res["file_count"], json!(2));
    assert_eq!(res["draft_cleared"], json!(true));
    assert_eq!(res["audit_recorded"], json!(true));

    let store = HybridStore::open(&db_path).unwrap();
    assert!(get_session_draft(store.raw_conn(), "s-h1").unwrap().is_none());
    let audit = verify_audit_chain(store.raw_conn()).unwrap();
    assert!(audit.ok);
    assert!(audit.total_events >= 1);

    std::env::remove_var("WESLACK_NO_OSASCRIPT");
    let _ = fs::remove_dir_all(&dir);
}
