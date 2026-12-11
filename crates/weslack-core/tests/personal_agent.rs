//! Personal Agent × 微信全模态感知、长期记忆、技能发现与 2 秒回传闭环集成测试。

use rusqlite::{params, Connection};
use serde_json::json;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use weslack_core::handoff::{extract_deliverables, stage_agent_handoff};
use weslack_core::mcp_bridge::handle_mcp_jsonrpc;
use weslack_core::memory::{
    format_memories_for_prompt, recall_memories_for_agent, synthesize_memories,
};
use weslack_core::models::{
    CircleTier, DegradationKind, MemoryEntityKind, MemoryProfile, RawChatMessage,
};
use weslack_core::rpc::dispatch_rpc;
use weslack_core::skills_registry::{discover_local_skills, match_skills_for_text};
use weslack_core::storage::HybridStore;
use weslack_core::wechat_voice::wrap_s16le_pcm_as_wav;

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn temp_dir(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "weslack-pa-{}-{}",
        tag,
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}

#[test]
fn merged_forward_deep_unpack_is_searchable_and_title_only_stays_compatible() {
    let dir = temp_dir("forward");
    let db_path = dir.join("weslack.db");
    let mut store = HybridStore::open(&db_path).expect("open store");
    store
        .upsert_session("wxid_pan_1", "潘立锋", false, 2, true, false)
        .expect("upsert session");

    let rich_forward_xml = r#"<msg><appmsg><title>Grace Qian和潘立锋的聊天记录</title><type>19</type><recorditem><![CDATA[<recordinfo><title>Grace Qian和潘立锋的聊天记录</title><datalist count="2"><dataitem datatype="1"><sourcename>Grace Qian</sourcename><sourcetime>12-07 14:01</sourcetime><datadesc>中企动力给了 49,980 五年方案，需要对比报价</datadesc></dataitem><dataitem datatype="8"><sourcename>潘立锋</sourcename><sourcetime>12-07 14:03</sourcetime><datatitle>军创产品目录.pdf</datatitle><datafmt>pdf</datafmt><datadesc>同步发你</datadesc></dataitem></datalist></recordinfo>]]></recorditem></appmsg></msg>"#;
    let raw = RawChatMessage {
        message_id: "fwd-rich-1".into(),
        session_id: "wxid_pan_1".into(),
        session_title: "潘立锋".into(),
        sender_id: "wxid_pan_1".into(),
        sender_name: "潘立锋".into(),
        timestamp: 1_800_000_100,
        msg_type: "forward".into(),
        content: rich_forward_xml.into(),
        quoted_sender: None,
        quoted_preview: None,
        transcript: None,
        source_channel: "wechat_vault".into(),
    };
    let stored = store
        .ingest_raw_message(&raw, None)
        .expect("ingest")
        .expect("stored");
    assert_eq!(stored.degradation, DegradationKind::None);
    assert!(stored.display_text.starts_with("[合并转发展开·共 2 条]"));
    assert!(stored.display_text.contains("中企动力给了 49,980 五年方案"));
    assert!(stored.display_text.contains("[附件: 军创产品目录.pdf]"));

    let search = store
        .hybrid_search("军创产品目录 49,980", Some("wxid_pan_1"), 5)
        .expect("search");
    assert!(!search.hits.is_empty());
    assert_eq!(search.hits[0].message.message_id, "fwd-rich-1");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn voice_transcription_enforces_whitelist_and_updates_hybrid_index() {
    let _guard = ENV_LOCK.lock().unwrap();
    let dir = temp_dir("voice");
    let db_path = dir.join("weslack.db");
    let dec_dir = dir.join("decrypted");
    let msg_dir = dec_dir.join("message");
    fs::create_dir_all(&msg_dir).unwrap();

    // 构造模拟明文 media_0.db（含 Name2Id + VoiceInfo，使用标准 WAV 字节确保离线无依赖可测）
    let media_db = msg_dir.join("media_0.db");
    let conn = Connection::open(&media_db).unwrap();
    conn.execute_batch(
        "CREATE TABLE Name2Id(user_name TEXT PRIMARY KEY);
         CREATE TABLE VoiceInfo(chat_name_id INTEGER, create_time INTEGER, local_id INTEGER, svr_id INTEGER, voice_data BLOB, data_index TEXT DEFAULT '0');",
    )
    .unwrap();
    conn.execute(
        "INSERT INTO Name2Id(user_name) VALUES (?1), (?2)",
        params!["grp-voice-ok", "grp-voice-blocked"],
    )
    .unwrap();
    let ok_cid: i64 = conn
        .query_row("SELECT rowid FROM Name2Id WHERE user_name = 'grp-voice-ok'", [], |r| r.get(0))
        .unwrap();
    let wav = wrap_s16le_pcm_as_wav(&vec![0u8; 48000], 24000, 1);
    conn.execute(
        "INSERT INTO VoiceInfo(chat_name_id, create_time, local_id, svr_id, voice_data, data_index)
         VALUES (?1, ?2, ?3, ?4, ?5, '0')",
        params![ok_cid, 1_800_000_200i64, 701i64, 7001i64, wav],
    )
    .unwrap();
    drop(conn);

    // 准备确定性本机离线 ASR 替身命令
    let asr_script = dir.join("mock-asr.sh");
    fs::write(
        &asr_script,
        "#!/bin/sh\necho '房东通知本月十九号前完成腾房交接并退还押金'\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&asr_script, fs::Permissions::from_mode(0o755)).unwrap();
    }

    let mut store = HybridStore::open(&db_path).unwrap();
    store
        .upsert_session("grp-voice-ok", "房东沟通", false, 2, true, false)
        .unwrap();
    store
        .upsert_session("grp-voice-blocked", "未授权私聊", false, 2, true, false)
        .unwrap();
    store
        .ingest_raw_message(
            &RawChatMessage {
                message_id: "vault-grp-voice-ok-message_0.db-701".into(),
                session_id: "grp-voice-ok".into(),
                session_title: "房东沟通".into(),
                sender_id: "u-landlord".into(),
                sender_name: "房东".into(),
                timestamp: 1_800_000_200,
                msg_type: "voice".into(),
                content: "[语音，约 1.0 秒]".into(),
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
                message_id: "vault-grp-voice-blocked-message_0.db-702".into(),
                session_id: "grp-voice-blocked".into(),
                session_title: "未授权私聊".into(),
                sender_id: "u-priv".into(),
                sender_name: "私聊".into(),
                timestamp: 1_800_000_210,
                msg_type: "voice".into(),
                content: "[语音，约 1.0 秒]".into(),
                quoted_sender: None,
                quoted_preview: None,
                transcript: None,
                source_channel: "wechat_vault".into(),
            },
            None,
        )
        .unwrap();
    // 撤销第二个会话白名单，验证转写硬闸 fail-closed
    store.set_session_whitelist("grp-voice-blocked", false).unwrap();
    drop(store);

    let prev_dec = std::env::var("WESLACK_VAULT_DECRYPTED_DIR").ok();
    let prev_asr = std::env::var("WESLACK_VOICE_ASR_CMD").ok();
    std::env::set_var("WESLACK_VAULT_DECRYPTED_DIR", &dec_dir);
    std::env::set_var("WESLACK_VOICE_ASR_CMD", &asr_script);

    let blocked = dispatch_rpc(
        &db_path,
        "transcribe_voice_message",
        &json!({ "message_id": "vault-grp-voice-blocked-message_0.db-702" }),
    );
    assert_eq!(blocked["ok"], json!(false));
    assert_eq!(blocked["error"]["error_code"], json!("ERR_SESSION_NOT_WHITELISTED"));

    let ok_res = dispatch_rpc(
        &db_path,
        "transcribe_voice_message",
        &json!({ "message_id": "vault-grp-voice-ok-message_0.db-701" }),
    );
    assert_eq!(ok_res["ok"], json!(true), "transcribe failed: {}", ok_res);
    assert_eq!(ok_res["data"]["record"]["engine"], json!("custom-local-asr"));
    assert!(ok_res["data"]["message"]["display_text"]
        .as_str()
        .unwrap_or("")
        .contains("十九号前完成腾房交接"));

    // 验证转写后立刻可被本地混合检索命中
    let search_res = dispatch_rpc(
        &db_path,
        "hybrid_search",
        &json!({ "query": "腾房交接 押金", "top_k": 5 }),
    );
    assert_eq!(search_res["ok"], json!(true));
    assert_eq!(
        search_res["data"]["hits"][0]["message"]["message_id"],
        json!("vault-grp-voice-ok-message_0.db-701")
    );

    match prev_dec {
        Some(v) => std::env::set_var("WESLACK_VAULT_DECRYPTED_DIR", v),
        None => std::env::remove_var("WESLACK_VAULT_DECRYPTED_DIR"),
    }
    match prev_asr {
        Some(v) => std::env::set_var("WESLACK_VOICE_ASR_CMD", v),
        None => std::env::remove_var("WESLACK_VOICE_ASR_CMD"),
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn memory_profiles_preserve_manual_notes_and_isolate_family_inner() {
    let dir = temp_dir("memory");
    let db_path = dir.join("weslack.db");
    let mut store = HybridStore::open(&db_path).unwrap();

    store
        .upsert_session("biz-01", "优炜芯交付群", true, 5, true, false)
        .unwrap();
    store
        .upsert_session("fam-01", "相亲相爱一家人", true, 4, true, false)
        .unwrap();
    assert_eq!(
        store.get_session("fam-01").unwrap().unwrap().circle,
        CircleTier::FamilyInner
    );

    store
        .ingest_raw_message(
            &RawChatMessage {
                message_id: "m-biz-1".into(),
                session_id: "biz-01".into(),
                session_title: "优炜芯交付群".into(),
                sender_id: "u-anita".into(),
                sender_name: "Anita".into(),
                timestamp: 1_800_001_000,
                msg_type: "text".into(),
                content: "确认最新方案报价 ¥268,000，周五前发盖章合同 优炜芯合同.docx".into(),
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
                message_id: "m-fam-1".into(),
                session_id: "fam-01".into(),
                session_title: "相亲相爱一家人".into(),
                sender_id: "u-mom".into(),
                sender_name: "妈妈".into(),
                timestamp: 1_800_001_100,
                msg_type: "text".into(),
                content: "周末家庭体检和买药记得确认时间".into(),
                quoted_sender: None,
                quoted_preview: None,
                transcript: None,
                source_channel: "wechat_vault".into(),
            },
            None,
        )
        .unwrap();

    let count = synthesize_memories(&store, 1_800_001_200).unwrap();
    assert!(count >= 2);

    // 人工给 Anita 添加永久备注并置顶
    let anita = store
        .list_memory_profiles(Some(MemoryEntityKind::Person), "Anita", true, 10)
        .unwrap()
        .into_iter()
        .next()
        .expect("anita profile");
    let mut edited = anita.clone();
    edited.pinned = true;
    edited.manual_notes = "偏好简洁要点版方案，忌讳冗长技术术语".into();
    store.upsert_memory_profile(&edited, false).unwrap();

    // 再次自动合成：绝不能覆盖人工备注和置顶状态
    let _ = synthesize_memories(&store, 1_800_001_300).unwrap();
    let reloaded = store.get_memory_profile(&anita.memory_id).unwrap().unwrap();
    assert!(reloaded.pinned);
    assert_eq!(reloaded.manual_notes, "偏好简洁要点版方案，忌讳冗长技术术语");

    // 构造一条高匹配词的家人档案，验证在商业会话中绝对被硬隐私锁过滤
    store
        .upsert_memory_profile(
            &MemoryProfile {
                memory_id: "mem-family-secret".into(),
                kind: MemoryEntityKind::Person,
                title: "家人私密体检档案".into(),
                subtitle: "家人至亲".into(),
                circle: CircleTier::FamilyInner,
                summary: "优炜芯同音测试：绝不能串入商业智能体".into(),
                key_facts: vec!["家庭隐私记录".into()],
                commitments: vec![],
                preferences: vec![],
                linked_session_ids: vec!["fam-01".into()],
                linked_channel_id: None,
                workspace_path: None,
                recent_files: vec![],
                pinned: true,
                manual_notes: String::new(),
                source_count: 1,
                updated_ts: 1_800_001_400,
            },
            false,
        )
        .unwrap();

    let biz_recalled = recall_memories_for_agent(&store, "biz-01", "", "优炜芯 Anita", 8).unwrap();
    assert!(biz_recalled.iter().any(|m| m.title == "Anita"));
    assert!(
        biz_recalled.iter().all(|m| m.circle != CircleTier::FamilyInner),
        "FamilyInner memory leaked into business agent context!"
    );
    let prompt_block = format_memories_for_prompt(&biz_recalled);
    assert!(prompt_block.contains("偏好简洁要点版方案"));
    assert!(!prompt_block.contains("家庭隐私记录"));

    // 外部 MCP `get_memory_profiles` 默认硬锁禁止输出 FamilyInner
    let mcp_resp = handle_mcp_jsonrpc(
        &store,
        &json!({
            "jsonrpc": "2.0",
            "id": 77,
            "method": "tools/call",
            "params": {
                "name": "get_memory_profiles",
                "arguments": { "limit": 50 }
            }
        }),
    );
    assert_eq!(mcp_resp["result"]["isError"], json!(false));
    let mcp_text = mcp_resp["result"]["content"][0]["text"].as_str().unwrap_or("");
    assert!(mcp_text.contains("Anita"));
    assert!(!mcp_text.contains("家人私密体检档案"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn local_skills_discovery_and_two_second_handoff_extraction() {
    let _guard = ENV_LOCK.lock().unwrap();
    let dir = temp_dir("skills-handoff");
    let skills_root = dir.join("skills");
    let tax_dir = skills_root.join("opc-tax-helper");
    let contract_dir = skills_root.join("contract-review");
    fs::create_dir_all(&tax_dir).unwrap();
    fs::create_dir_all(&contract_dir).unwrap();
    fs::write(
        tax_dir.join("SKILL.md"),
        "---\nname: opc-tax-helper\ndescription: 小微企业财税月度申报核对与发票账套检查\n---\n# Body\n",
    )
    .unwrap();
    fs::write(
        contract_dir.join("SKILL.md"),
        "---\nname: contract-review\ndescription: 合同条款审阅与违约风险核查\n---\n# Body\n",
    )
    .unwrap();

    let prev_skills = std::env::var("WESLACK_SKILLS_DIRS").ok();
    let prev_no_osa = std::env::var("WESLACK_NO_OSASCRIPT").ok();
    std::env::set_var("WESLACK_SKILLS_DIRS", &skills_root);
    std::env::set_var("WESLACK_NO_OSASCRIPT", "1");

    let discovered = discover_local_skills();
    assert_eq!(discovered.len(), 2);
    let tax_matched = match_skills_for_text("帮我核对9到11月个税申报和发票", 3);
    assert!(!tax_matched.is_empty());
    assert_eq!(tax_matched[0].name, "opc-tax-helper");
    assert_eq!(tax_matched[0].category, "财税与账套");

    // 验证 2 秒回传提取与装填
    let run_dir = dir.join("run-1");
    fs::create_dir_all(&run_dir).unwrap();
    let deliverable_doc = run_dir.join("2026年税务处置清单.md");
    fs::write(&deliverable_doc, "# 清单\n- 核对零申报\n").unwrap();
    fs::write(run_dir.join("prompt.txt"), "internal").unwrap();

    let agent_out = format!(
        "已完成核查并产出文件 `{}`。\n\n【建议群回复】\n收到，我们已把 9-11 月未申报核对清单整理完毕，详见附件，确认税种后今天内补报。\nNEEDS_CONFIRMATION: 请确认后再发群并授权电子税务局提交",
        deliverable_doc.display()
    );
    let extracted = extract_deliverables(&agent_out, Some(&run_dir), None);
    assert!(extracted.suggested_reply.contains("9-11 月未申报核对清单"));
    assert!(!extracted.suggested_reply.contains("NEEDS_CONFIRMATION"));
    assert_eq!(extracted.artifact_paths.len(), 1);
    assert!(extracted.artifact_paths[0].ends_with("2026年税务处置清单.md"));
    assert!(extracted
        .confirmation_note
        .as_deref()
        .unwrap_or("")
        .contains("电子税务局"));

    let staged_reply =
        stage_agent_handoff("copy_reply", Some(&extracted.suggested_reply), None, true).unwrap();
    assert_eq!(staged_reply["mode"], json!("copy_reply"));
    let staged_file = stage_agent_handoff(
        "clipboard_file",
        None,
        Some(&extracted.artifact_paths[0]),
        false,
    )
    .unwrap();
    assert_eq!(staged_file["mode"], json!("clipboard_file"));

    match prev_skills {
        Some(v) => std::env::set_var("WESLACK_SKILLS_DIRS", v),
        None => std::env::remove_var("WESLACK_SKILLS_DIRS"),
    }
    match prev_no_osa {
        Some(v) => std::env::set_var("WESLACK_NO_OSASCRIPT", v),
        None => std::env::remove_var("WESLACK_NO_OSASCRIPT"),
    }
    let _ = fs::remove_dir_all(&dir);
}
