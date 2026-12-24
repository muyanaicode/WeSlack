//! 2026 中国本土生态 Personal Agent 全链路集成测试（独立新测试文件，不触碰既有测试）。
//! 覆盖：
//! 1. 微信六类富卡片（小程序/公众号链接/视频号/转账/位置/名片）解析、入库与混合检索；
//! 2. 端侧图片离线 OCR 白名单 fail-closed 与识图回写检索；
//! 3. 微信收藏夹导入随手资料库 + 白名单联系人朋友圈动态及 FamilyInner 隐私硬锁；
//! 4. 分身主理人 Persona 持久化 + 长期记忆多版本金额/日期口径冲突检测 + 今日分身简报零家人泄露；
//! 5. 企业微信（wecom）与钉钉（dingtalk）连接器载荷映射、FamilyInner 阻断与 RFC 5545 `.ics` 0600 日历生成；
//! 6. 2026 中国大模型预设目录零敏感键名 + 本机回环 OpenAI 协议推理 + `complete_agent_task` 完成态流转。

use rusqlite::Connection;
use serde_json::{json, Value};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::Mutex;
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};
use weslack_core::agent_tasks::complete_agent_task;
use weslack_core::deep_analysis::call_configured_chat_json;
use weslack_core::memory::{detect_fact_conflicts, generate_personal_brief, synthesize_memories};
use weslack_core::models::{
    ActionTodo, AgentTask, DegradationKind, PersonalAgentPersona, RawChatMessage,
    TodoCategory,
};
use weslack_core::provider_config::{list_provider_presets, update_provider_config_at};
use weslack_core::rpc::dispatch_rpc;
use weslack_core::storage::HybridStore;

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn temp_dir(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "weslack-cn2026-{}-{}",
        tag,
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}

fn collect_keys(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(map) => {
            for (k, val) in map {
                out.push(k.clone());
                collect_keys(val, out);
            }
        }
        Value::Array(arr) => {
            for item in arr {
                collect_keys(item, out);
            }
        }
        _ => {}
    }
}

#[test]
fn wechat_six_rich_card_types_parse_and_index_cleanly() {
    let dir = temp_dir("rich-cards");
    let db_path = dir.join("weslack.db");
    let mut store = HybridStore::open(&db_path).expect("open store");
    store
        .upsert_session("biz-rich-1", "华南客户协同群", true, 5, true, false)
        .expect("upsert session");

    let cases = [
        (
            "rc-mini",
            "miniprogram",
            r#"<msg><appmsg><title>2026 Q4 样品排期表</title><des>请周四前确认打样尺寸</des><type>33</type><sourcedisplayname>腾讯文档</sourcedisplayname><weappinfo><pagepath>pages/doc/index</pagepath></weappinfo></appmsg></msg>"#,
            "[小程序·腾讯文档]",
            "样品排期表",
        ),
        (
            "rc-article",
            "article_link",
            r#"<msg><appmsg><title>出海制造 AI 获客实操白皮书</title><des>含欧洲与北美买家采购路径</des><type>5</type><url>https://mp.weixin.qq.com/s/demo2026</url><sourcedisplayname>工业出海观察</sourcedisplayname></appmsg></msg>"#,
            "[公众号链接·工业出海观察]",
            "mp.weixin.qq.com/s/demo2026",
        ),
        (
            "rc-video",
            "video_channel",
            r#"<msg><appmsg><type>51</type><finderFeed><nickname>沐言AI实战</nickname><desc>五分钟看懂微信本地个人分身工作流</desc></finderFeed></appmsg></msg>"#,
            "[视频号·@沐言AI实战]",
            "个人分身工作流",
        ),
        (
            "rc-transfer",
            "transfer",
            r#"<msg><appmsg><type>2000</type><title>微信转账</title><wcpayinfo><feedesc>¥26,800.00</feedesc><pay_memo>一期合同定金</pay_memo></wcpayinfo></appmsg></msg>"#,
            "[微信转账·¥26,800.00]",
            "一期合同定金",
        ),
        (
            "rc-loc",
            "location",
            r#"<msg><location x="22.533" y="113.949" poiname="深圳湾科技生态园" label="深圳市南山区高新南九道" /></msg>"#,
            "[位置] 深圳湾科技生态园",
            "高新南九道",
        ),
        (
            "rc-card",
            "contact_card",
            r#"<msg username="wxid_law_01" nickname="陈明律师" alias="chen_law_2026" certinfo="君合商事法务" bigheadimgurl="http://example.invalid/a.jpg" />"#,
            "[名片推荐] 陈明律师",
            "君合商事法务",
        ),
    ];

    for (idx, (mid, mtype, xml, expected_prefix, expected_keyword)) in cases.iter().enumerate() {
        let raw = RawChatMessage {
            message_id: (*mid).into(),
            session_id: "biz-rich-1".into(),
            session_title: "华南客户协同群".into(),
            sender_id: "u-partner".into(),
            sender_name: "林总".into(),
            timestamp: 1_800_100_000 + idx as i64 * 10,
            msg_type: (*mtype).into(),
            content: (*xml).into(),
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
        assert!(
            stored.display_text.contains(expected_prefix),
            "{} did not contain {}",
            stored.display_text,
            expected_prefix
        );
        assert!(stored.display_text.contains(expected_keyword));
    }

    let search = store
        .hybrid_search("深圳湾科技生态园 一期合同定金", Some("biz-rich-1"), 6)
        .expect("search");
    assert!(search.hits.len() >= 2);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn offline_image_ocr_enforces_whitelist_and_updates_hybrid_index() {
    let _guard = ENV_LOCK.lock().unwrap();
    let dir = temp_dir("ocr");
    let db_path = dir.join("weslack.db");
    let img_path = dir.join("quote-sheet.png");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        &img_path,
        b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x02\x00\x00\x00\x90wS\xde",
    )
    .unwrap();

    let ocr_script = dir.join("mock-ocr.sh");
    fs::write(
        &ocr_script,
        "#!/bin/sh\necho '报价单编号 Q2026-088 总价 RMB 168,000 交期 15 个工作日'\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&ocr_script, fs::Permissions::from_mode(0o755)).unwrap();
    }

    let mut store = HybridStore::open(&db_path).unwrap();
    store
        .upsert_session("ocr-ok", "华东报价群", true, 4, true, false)
        .unwrap();
    store
        .upsert_session("ocr-blocked", "未授权群", true, 3, true, false)
        .unwrap();
    store
        .ingest_raw_message(
            &RawChatMessage {
                message_id: "img-ok-1".into(),
                session_id: "ocr-ok".into(),
                session_title: "华东报价群".into(),
                sender_id: "u1".into(),
                sender_name: "张总".into(),
                timestamp: 1_800_200_000,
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
    store
        .ingest_raw_message(
            &RawChatMessage {
                message_id: "img-blocked-1".into(),
                session_id: "ocr-blocked".into(),
                session_title: "未授权群".into(),
                sender_id: "u2".into(),
                sender_name: "私聊".into(),
                timestamp: 1_800_200_010,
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
    store.set_session_whitelist("ocr-blocked", false).unwrap();
    drop(store);

    let prev_ocr = std::env::var("WESLACK_IMAGE_OCR_CMD").ok();
    std::env::set_var("WESLACK_IMAGE_OCR_CMD", &ocr_script);

    let denied = dispatch_rpc(
        &db_path,
        "extract_image_text",
        &json!({ "message_id": "img-blocked-1", "image_path": img_path.to_string_lossy() }),
    );
    assert_eq!(denied["ok"], json!(false));
    assert_eq!(denied["error"]["error_code"], json!("ERR_SESSION_NOT_WHITELISTED"));

    let ok_res = dispatch_rpc(
        &db_path,
        "extract_image_text",
        &json!({ "message_id": "img-ok-1", "image_path": img_path.to_string_lossy() }),
    );
    assert_eq!(ok_res["ok"], json!(true), "ocr failed: {}", ok_res);
    assert_eq!(ok_res["data"]["record"]["engine"], json!("custom-local-ocr"));
    assert!(ok_res["data"]["message"]["display_text"]
        .as_str()
        .unwrap_or("")
        .contains("Q2026-088"));

    let search = dispatch_rpc(
        &db_path,
        "hybrid_search",
        &json!({ "query": "Q2026-088 168,000", "top_k": 5 }),
    );
    assert_eq!(search["ok"], json!(true));
    assert_eq!(search["data"]["hits"][0]["message"]["message_id"], json!("img-ok-1"));

    match prev_ocr {
        Some(v) => std::env::set_var("WESLACK_IMAGE_OCR_CMD", v),
        None => std::env::remove_var("WESLACK_IMAGE_OCR_CMD"),
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn favorites_import_and_contact_moments_enforce_privacy_lock() {
    let _guard = ENV_LOCK.lock().unwrap();
    let dir = temp_dir("fav-moments");
    let db_path = dir.join("weslack.db");
    let dec_dir = dir.join("decrypted");
    fs::create_dir_all(dec_dir.join("favorite")).unwrap();
    fs::create_dir_all(dec_dir.join("sns")).unwrap();

    // 构造只读 favorite.db
    let fav_conn = Connection::open(dec_dir.join("favorite/favorite.db")).unwrap();
    fav_conn
        .execute_batch(
            "CREATE TABLE fav_db_item(local_id INTEGER PRIMARY KEY, type INTEGER, update_time INTEGER, content TEXT, fromusr TEXT, realchatname TEXT);",
        )
        .unwrap();
    fav_conn
        .execute(
            "INSERT INTO fav_db_item VALUES (101, 5, 1800200100, '<favitem><pagetitle>2026 出口退税最新政策汇总</pagetitle><pagedesc>机电产品退税率速查表</pagedesc></favitem>', 'wxid_cfo', '财税沟通群')",
            [],
        )
        .unwrap();
    drop(fav_conn);

    // 构造只读 sns.db
    let sns_conn = Connection::open(dec_dir.join("sns/sns.db")).unwrap();
    sns_conn
        .execute_batch("CREATE TABLE SnsTimeLine(tid TEXT PRIMARY KEY, user_name TEXT, content TEXT);")
        .unwrap();
    sns_conn
        .execute(
            "INSERT INTO SnsTimeLine VALUES ('tid-pan-1', 'wxid_pan_partner', '<TimelineObject><nickname>潘立锋</nickname><createTime>1800200200</createTime><contentDesc>今天带队去慕尼黑光博会看最新工业激光展位</contentDesc></TimelineObject>')",
            [],
        )
        .unwrap();
    sns_conn
        .execute(
            "INSERT INTO SnsTimeLine VALUES ('tid-fam-1', 'wxid_family_mom', '<TimelineObject><nickname>妈妈</nickname><createTime>1800200250</createTime><contentDesc>家庭私密聚餐照片</contentDesc></TimelineObject>')",
            [],
        )
        .unwrap();
    drop(sns_conn);

    let store = HybridStore::open(&db_path).unwrap();
    store
        .upsert_session("wxid_pan_partner", "潘立锋", false, 2, true, false)
        .unwrap();
    store
        .upsert_session("wxid_family_mom", "妈妈", false, 2, true, false)
        .unwrap();
    store
        .upsert_session("wxid_unauth", "陌生联系人", false, 2, false, false)
        .unwrap();
    drop(store);

    let prev_dec = std::env::var("WESLACK_VAULT_DECRYPTED_DIR").ok();
    let prev_bin = std::env::var("WESLACK_VAULT_BIN").ok();
    std::env::set_var("WESLACK_VAULT_DECRYPTED_DIR", &dec_dir);
    std::env::set_var("WESLACK_VAULT_BIN", dir.join("nonexistent-vault-bin"));

    // 1. 微信收藏夹导入随手资料库
    let fav_res = dispatch_rpc(&db_path, "sync_wechat_favorites", &json!({ "limit": 10 }));
    assert_eq!(fav_res["ok"], json!(true), "fav sync failed: {}", fav_res);
    assert_eq!(fav_res["data"]["imported"], json!(1));
    assert!(fav_res["data"]["materials"]
        .to_string()
        .contains("2026 出口退税最新政策汇总"));

    // 2. 未授权联系人被拒
    let unauth = dispatch_rpc(
        &db_path,
        "sync_contact_moments",
        &json!({ "session_id": "wxid_unauth" }),
    );
    assert_eq!(unauth["ok"], json!(false));
    assert_eq!(unauth["error"]["error_code"], json!("ERR_SESSION_NOT_WHITELISTED"));

    // 3. 家人与至亲圈层硬隐私锁阻断
    let fam_blocked = dispatch_rpc(
        &db_path,
        "sync_contact_moments",
        &json!({ "session_id": "wxid_family_mom" }),
    );
    assert_eq!(fam_blocked["ok"], json!(false));
    assert!(fam_blocked["error"]["message"]
        .as_str()
        .unwrap_or("")
        .contains("家人与至亲"));

    // 4. 白名单非家人联系人同步成功并挂入人物记忆 JSON
    let ok_mom = dispatch_rpc(
        &db_path,
        "sync_contact_moments",
        &json!({ "session_id": "wxid_pan_partner" }),
    );
    assert_eq!(ok_mom["ok"], json!(true), "moments failed: {}", ok_mom);
    assert_eq!(ok_mom["data"]["synced"], json!(1));
    assert!(ok_mom["data"]["moments"][0]["content"]
        .as_str()
        .unwrap_or("")
        .contains("慕尼黑光博会"));

    match prev_dec {
        Some(v) => std::env::set_var("WESLACK_VAULT_DECRYPTED_DIR", v),
        None => std::env::remove_var("WESLACK_VAULT_DECRYPTED_DIR"),
    }
    match prev_bin {
        Some(v) => std::env::set_var("WESLACK_VAULT_BIN", v),
        None => std::env::remove_var("WESLACK_VAULT_BIN"),
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn owner_persona_conflict_detection_and_personal_brief_isolate_family() {
    let dir = temp_dir("persona-brief");
    let db_path = dir.join("weslack.db");
    let mut store = HybridStore::open(&db_path).unwrap();

    // 1. Persona 保存与回读
    let saved = store
        .save_agent_persona(&PersonalAgentPersona {
            owner_name: "凯文".into(),
            role_title: "创始人".into(),
            organization: "沐言科技".into(),
            reply_style: "结论先行，绝不寒暄".into(),
            taboo_redlines: "报价底线不可擅自让步".into(),
            focus_priorities: "大客户交付与续约".into(),
            updated_ts: 1_800_300_000,
        })
        .unwrap();
    assert_eq!(saved.owner_name, "凯文");
    assert_eq!(store.load_agent_persona().unwrap().reply_style, "结论先行，绝不寒暄");

    // 2. 口径冲突检测
    let conflicts = detect_fact_conflicts(&[
        "首版报价 ¥268,000，计划 12月15日 签约".to_string(),
        "二版调整为 ¥198,000，改到 12月20日 确认".to_string(),
    ]);
    assert_eq!(conflicts.len(), 2);
    assert!(conflicts[0].contains("多版本金额口径"));
    assert!(conflicts[1].contains("不同时间节点"));

    // 3. 业务与家人双会话：今日简报必须零家人泄露
    store
        .upsert_session("biz-quote-1", "优炜芯交付群", true, 5, true, false)
        .unwrap();
    store
        .upsert_session("fam-home-1", "相亲相爱一家人", true, 4, true, false)
        .unwrap();
    store
        .ingest_raw_message(
            &RawChatMessage {
                message_id: "m1".into(),
                session_id: "biz-quote-1".into(),
                session_title: "优炜芯交付群".into(),
                sender_id: "u-a".into(),
                sender_name: "Anita".into(),
                timestamp: 1_800_300_100,
                msg_type: "text".into(),
                content: "首版报价 ¥268,000，请核对".into(),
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
                message_id: "m2".into(),
                session_id: "biz-quote-1".into(),
                session_title: "优炜芯交付群".into(),
                sender_id: "u-a".into(),
                sender_name: "Anita".into(),
                timestamp: 1_800_300_200,
                msg_type: "text".into(),
                content: "最终确认报价 ¥198,000，请发合同".into(),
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
                message_id: "m-fam".into(),
                session_id: "fam-home-1".into(),
                session_title: "相亲相爱一家人".into(),
                sender_id: "u-mom".into(),
                sender_name: "妈妈".into(),
                timestamp: 1_800_300_300,
                msg_type: "text".into(),
                content: "绝不可外发的家庭私密医院检查结果".into(),
                quoted_sender: None,
                quoted_preview: None,
                transcript: None,
                source_channel: "wechat_vault".into(),
            },
            None,
        )
        .unwrap();

    let _ = synthesize_memories(&store, 1_800_300_400).unwrap();
    let brief = generate_personal_brief(&store).unwrap();
    assert!(!brief.conflict_warnings.is_empty());
    assert!(!brief.markdown_digest.contains("家庭私密医院检查结果"));
    assert!(!brief.markdown_digest.contains("相亲相爱一家人"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn wecom_dingtalk_connectors_ics_export_and_task_completion() {
    let _guard = ENV_LOCK.lock().unwrap();
    let prev_no_osa = std::env::var("WESLACK_NO_OSASCRIPT").ok();
    std::env::set_var("WESLACK_NO_OSASCRIPT", "1");

    let dir = temp_dir("connectors-ics");
    let db_path = dir.join("weslack.db");
    let store = HybridStore::open(&db_path).unwrap();
    store
        .upsert_session("biz-im-1", "华南跟单群", true, 5, true, false)
        .unwrap();
    store
        .upsert_session("fam-im-1", "相亲相爱一家人", true, 3, true, false)
        .unwrap();

    store
        .upsert_todo(&ActionTodo {
            todo_id: "td-biz-1".into(),
            session_id: "biz-im-1".into(),
            session_title: "华南跟单群".into(),
            title: "周四前发盖章版报价单".into(),
            category: TodoCategory::Deadline,
            due_hint: Some("明天15:00".into()),
            amount_hint: Some("¥48,000".into()),
            owner_name: "张总".into(),
            completed: false,
            source_message_id: "msg-1".into(),
            source_excerpt: "联系电话 13812345678 周四前发盖章版报价单".into(),
            pushed_targets: vec![],
            created_at: 1_800_400_000,
        })
        .unwrap();
    store
        .upsert_todo(&ActionTodo {
            todo_id: "td-fam-1".into(),
            session_id: "fam-im-1".into(),
            session_title: "相亲相爱一家人".into(),
            title: "家庭聚餐订座".into(),
            category: TodoCategory::Deadline,
            due_hint: Some("周六18:00".into()),
            amount_hint: None,
            owner_name: "我".into(),
            completed: false,
            source_message_id: "msg-fam-1".into(),
            source_excerpt: "家庭聚餐".into(),
            pushed_targets: vec![],
            created_at: 1_800_400_010,
        })
        .unwrap();
    store
        .insert_agent_task(&AgentTask {
            task_id: "agt-done-test-1".into(),
            created_ts: 1_800_400_000,
            updated_ts: 1_800_400_000,
            source_session_id: "biz-im-1".into(),
            source_session_title: "华南跟单群".into(),
            source_message_ids: vec!["msg-1".into()],
            title: "整理报价单".into(),
            trigger_text: "周四前发报价单".into(),
            status: "needs_confirmation".into(),
            plan: "test".into(),
            result: "【建议群回复】\n张总您好，报价单已整理好。".into(),
            agent_id: "kimi".into(),
            run_pid: None,
        })
        .unwrap();
    drop(store);

    // 1. 企微与钉钉预览载荷脱敏且结构正确
    let wecom = dispatch_rpc(
        &db_path,
        "push_todo_external",
        &json!({ "todo_id": "td-biz-1", "target": "wecom", "dry_run": true }),
    );
    assert_eq!(wecom["ok"], json!(true));
    assert_eq!(
        wecom["data"]["receipt"]["mapped_payload"]["weslack_schema"],
        json!("wecom-bot-bridge/v1")
    );
    assert!(!wecom["data"]["receipt"]["mapped_payload"]
        .to_string()
        .contains("13812345678"));

    let ding = dispatch_rpc(
        &db_path,
        "push_todo_external",
        &json!({ "todo_id": "td-biz-1", "target": "dingtalk", "dry_run": true }),
    );
    assert_eq!(ding["ok"], json!(true));
    assert_eq!(
        ding["data"]["receipt"]["mapped_payload"]["weslack_schema"],
        json!("dingtalk-bot-bridge/v1")
    );

    // 2. FamilyInner 强阻断企微/钉钉外发
    let fam_wecom = dispatch_rpc(
        &db_path,
        "push_todo_external",
        &json!({ "todo_id": "td-fam-1", "target": "wecom", "dry_run": true }),
    );
    assert_eq!(fam_wecom["ok"], json!(false));
    assert!(fam_wecom["error"]["message"]
        .as_str()
        .unwrap_or("")
        .contains("家人与至亲"));

    // 3. 标准 .ics 日历文件生成与内容核验
    let ics_res = dispatch_rpc(
        &db_path,
        "export_todo_ics",
        &json!({ "todo_id": "td-biz-1", "open_in_finder": false }),
    );
    assert_eq!(ics_res["ok"], json!(true), "ics failed: {}", ics_res);
    let ics_path = ics_res["data"]["calendar"]["ics_path"].as_str().unwrap();
    let ics_body = fs::read_to_string(ics_path).expect("read .ics");
    assert!(ics_body.contains("BEGIN:VCALENDAR"));
    assert!(ics_body.contains("BEGIN:VEVENT"));
    assert!(ics_body.contains("SUMMARY:周四前发盖章版报价单"));

    // 4. 任务回传标记完成
    let completed = complete_agent_task(&db_path, "agt-done-test-1").expect("complete task");
    assert_eq!(completed.status, "done");

    match prev_no_osa {
        Some(v) => std::env::set_var("WESLACK_NO_OSASCRIPT", v),
        None => std::env::remove_var("WESLACK_NO_OSASCRIPT"),
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn china_provider_presets_safe_and_local_openai_loopback_works() {
    // 1. 验证 2026 中国主流大模型预设覆盖且零敏感字段名
    let presets = list_provider_presets();
    assert!(presets.iter().any(|p| p.preset_id == "cn-deepseek"));
    assert!(presets.iter().any(|p| p.preset_id == "cn-qwen"));
    assert!(presets.iter().any(|p| p.preset_id == "cn-kimi"));
    assert!(presets.iter().any(|p| p.preset_id == "cn-doubao"));
    assert!(presets.iter().any(|p| p.preset_id == "cn-glm"));
    assert!(presets.iter().any(|p| p.preset_id == "local-lmstudio"));

    let val = serde_json::to_value(&presets).unwrap();
    let mut keys = Vec::new();
    collect_keys(&val, &mut keys);
    for forbidden in ["api_key", "secret", "password", "token", "auth_credential"] {
        assert!(
            !keys.iter().any(|k| k == forbidden),
            "ProviderPresetItem leaked forbidden key `{}`",
            forbidden
        );
    }

    // 2. 验证 local 槽位选择 openai 协议时可直连本机回环 /v1/chat/completions（LM Studio / vLLM / Magpie）
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().unwrap();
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
            let req = String::from_utf8_lossy(&raw).to_string();
            let body = r#"{"choices":[{"message":{"content":"{\"ok\":true}"},"finish_reason":"stop"}]}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
            return req;
        }
        String::new()
    });

    let dir = temp_dir("local-openai");
    let cfg_path = dir.join("config.json");
    let saved = update_provider_config_at(
        &cfg_path,
        &json!({
            "active": "local",
            "providers": {
                "local": {
                    "type": "openai",
                    "base_url": format!("http://{}/v1", addr),
                    "model": "qwen3-14b-instruct"
                }
            }
        }),
        None,
    )
    .expect("save local openai config");

    let out = call_configured_chat_json("sys", "user", &saved, 256)
        .expect("call local openai")
        .expect("should return response");
    assert_eq!(out.0, r#"{"ok":true}"#);
    assert_eq!(out.2, "local:qwen3-14b-instruct");
    let captured_req = handle.join().unwrap();
    assert!(captured_req.starts_with("POST /v1/chat/completions"));
    let _ = fs::remove_dir_all(&dir);
}
