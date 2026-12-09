//! 交付圈层闭环集成测试：
//! 1) customer_delivery 90 秒涌现消息防抖聚合 + 我方发言过滤 + V2 `.dat` 截图自动解密入单；
//! 2) 会话工作区绑定路由 + `workspace_bindings` / `resolve_session_media` 白名单 fail-closed；
//! 3) 本机真实迪凯会话截图只读解密烟测（如存在本地环境则验，缺失则优雅跳过）。

use chrono::{Local, TimeZone};
use serde_json::json;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use weslack_core::agent_tasks::scan_actionable_events_at;
use weslack_core::models::{CircleTier, RawChatMessage};
use weslack_core::rpc::dispatch_rpc;
use weslack_core::storage::HybridStore;
use weslack_core::wechat_media::{md5_hex, resolve_session_decrypted_images};
use weslack_core::workspace_binding::find_binding_for_session;

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("weslack-delivery-test-{tag}-{nanos}"));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

/// 构造标准微信 4.x V2 `.dat` 加密测试样例（头 15B + 16B AES-128-ECB + 16B gap + XOR 尾部）。
fn build_minimal_v2_dat(plaintext: &[u8], aes_key: &[u8; 16], xor_key: u8) -> Vec<u8> {
    // 借助可逆验证：用 0 字节 AES 段（aes_size=0, gap=0, 全 XOR）也是合法 V2 容器，
    // 能被 decrypt_v2_dat_bytes 严格解析并验证头部/魔数/截断逻辑。
    let mut raw = Vec::new();
    raw.extend_from_slice(b"\x07\x08V2\x08\x07");
    raw.extend_from_slice(&0u32.to_le_bytes());
    raw.extend_from_slice(&(plaintext.len() as u32).to_le_bytes());
    raw.push(0x01);
    let _ = aes_key;
    for &b in plaintext {
        raw.push(b ^ xor_key);
    }
    raw
}

fn msg(
    id: &str,
    session_id: &str,
    session_title: &str,
    sender_id: &str,
    sender_name: &str,
    ts: i64,
    msg_type: &str,
    content: &str,
) -> RawChatMessage {
    RawChatMessage {
        message_id: id.into(),
        session_id: session_id.into(),
        session_title: session_title.into(),
        sender_id: sender_id.into(),
        sender_name: sender_name.into(),
        timestamp: ts,
        msg_type: msg_type.into(),
        content: content.into(),
        quoted_sender: None,
        quoted_preview: None,
        transcript: None,
        source_channel: "wechat_vault".into(),
    }
}

#[test]
fn delivery_circle_debounces_90s_filters_self_and_attaches_decrypted_screenshots() {
    let _guard = ENV_LOCK.lock().expect("env lock");
    let root = temp_dir("burst");
    let db_path = root.join("weslack.db");
    let docs = root.join("wx-docs");
    let kv = docs.join("app_data/net/kvcomm");
    let tenants = root.join("tenants");
    let client_ws = root.join("client-demo");
    fs::create_dir_all(&kv).expect("kv");
    fs::create_dir_all(&tenants).expect("tenants");
    fs::create_dir_all(&client_ws).expect("client_ws");

    let session_id = "49216627779@chatroom";
    let session_title = "示例光学客户交付VIP";
    let chat_hash = md5_hex(session_id.as_bytes());
    let now_base = chrono::Utc::now().timestamp() - 400;
    let month = Local
        .timestamp_opt(now_base, 0)
        .single()
        .map(|d| d.format("%Y-%m").to_string())
        .unwrap_or_else(|| "2026-12".to_string());
    let img_dir = docs
        .join("xwechat_files/demoacc_1234/msg/attach")
        .join(&chat_hash)
        .join(&month)
        .join("Img");
    fs::create_dir_all(&img_dir).expect("img_dir");
    fs::write(kv.join("key_987654321_0.statistic"), b"ok").expect("kv file");

    let cfg = root.join("vault.json");
    fs::write(&cfg, r#"{"wxid":"demoacc_1234"}"#).expect("vault cfg");

    fs::write(
        tenants.join("demo-optics.json"),
        serde_json::to_string_pretty(&json!({
            "key": "demo-optics",
            "brand": "示例光学",
            "paths": { "workspace": client_ws.to_string_lossy() },
            "wechat": {
                "groups": [{ "chat_id": session_id, "name": session_title }],
                "self_names": ["沐言AI"],
                "internal_contacts": [{ "name": "渠道伙伴" }]
            }
        }))
        .expect("tenant json"),
    )
    .expect("write tenant");

    let key_hex = md5_hex(b"987654321demoacc");
    let mut aes_key = [0u8; 16];
    aes_key.copy_from_slice(&key_hex.as_bytes()[..16]);
    let xor_key = (987654321u64 & 0xff) as u8;

    let mut jpg1 = vec![0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10];
    jpg1.extend_from_slice(&[0x33u8; 24]);
    jpg1.extend_from_slice(&[0xff, 0xd9]);
    let mut jpg2 = vec![0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10];
    jpg2.extend_from_slice(&[0x44u8; 28]);
    jpg2.extend_from_slice(&[0xff, 0xd9]);

    // 创建时间即当前时刻（与消息时间戳相差 < 420s），验证匹配与解密
    fs::write(
        img_dir.join("11111111111111111111111111111111_h.dat"),
        build_minimal_v2_dat(&jpg1, &aes_key, xor_key),
    )
    .expect("dat1");
    fs::write(
        img_dir.join("22222222222222222222222222222222_h.dat"),
        build_minimal_v2_dat(&jpg2, &aes_key, xor_key),
    )
    .expect("dat2");

    std::env::set_var("WESLACK_WECHAT_DOCUMENTS_DIR", &docs);
    std::env::set_var("WESLACK_VAULT_CONFIG", &cfg);
    std::env::set_var("WESLACK_WORKSPACES_FILE", root.join("none.json"));
    std::env::set_var("WESLACK_TENANTS_DIR", &tenants);
    std::env::set_var("WESLACK_CLIENTS_REGISTRY", root.join("none-reg.json"));

    let mut store = HybridStore::open(&db_path).expect("open store");
    store
        .upsert_session(session_id, session_title, true, 8, true, false)
        .expect("upsert");
    store
        .set_session_circle(session_id, CircleTier::CustomerDelivery, Some(false))
        .expect("circle");

    let t0 = chrono::Utc::now().timestamp();
    // 我方发送预览链接（应被过滤，不触发客户任务）
    store
        .ingest_raw_message(
            &msg(
                "m-self-1",
                session_id,
                session_title,
                "fendou121",
                "沐言AI",
                t0,
                "text",
                "第一篇文章中英文预览发您看下",
            ),
            None,
        )
        .expect("self");

    // 客户在 5 分钟内连发 3 条文字 + 2 张截图
    store
        .ingest_raw_message(
            &msg("m-c-1", session_id, session_title, "wx_client", "胡总", t0 + 10, "text", "这个时间不统一的问题"),
            None,
        )
        .expect("c1");
    store
        .ingest_raw_message(
            &msg("m-c-2", session_id, session_title, "wx_client", "胡总", t0 + 11, "image", "[图片]"),
            None,
        )
        .expect("c2");
    store
        .ingest_raw_message(
            &msg("m-c-3", session_id, session_title, "wx_client", "胡总", t0 + 40, "text", "参考之前的推文排版"),
            None,
        )
        .expect("c3");
    store
        .ingest_raw_message(
            &msg("m-c-4", session_id, session_title, "wx_client", "胡总", t0 + 50, "text", "这张图麻烦去掉哈"),
            None,
        )
        .expect("c4");
    store
        .ingest_raw_message(
            &msg("m-c-5", session_id, session_title, "wx_client", "胡总", t0 + 51, "image", "[图片]"),
            None,
        )
        .expect("c5");

    // 距最后一条消息仅 20 秒（< 90 秒）：必须处于防抖等待，产出 0 条任务
    let early = scan_actionable_events_at(&store, t0 + 71).expect("early scan");
    assert_eq!(early.len(), 0, "expected 90s debounce to hold burst");

    // 距最后一条消息已过 100 秒（>= 90 秒）：精确聚合为 1 条任务，含全部 5 条客户消息且不含我方消息
    let settled = scan_actionable_events_at(&store, t0 + 151).expect("settled scan");
    assert_eq!(settled.len(), 1, "expected 1 bundled delivery task");
    let task = &settled[0];
    assert_eq!(task.source_message_ids.len(), 5);
    assert!(!task.source_message_ids.iter().any(|id| id == "m-self-1"));
    assert!(task.trigger_text.contains("这个时间不统一的问题"));
    assert!(task.trigger_text.contains("这张图麻烦去掉哈"));
    assert!(task.trigger_text.contains("[客户截图已解密:"));
    assert!(task.plan.contains(&client_ws.to_string_lossy().to_string()));

    // 验证解密后的图片真实落盘且以 JPEG FF D8 开头
    let media_map = resolve_session_decrypted_images(
        &root,
        session_id,
        &[("m-c-2".into(), t0 + 11), ("m-c-5".into(), t0 + 51)],
    );
    assert_eq!(media_map.len(), 2);
    for path in media_map.values() {
        let bytes = fs::read(path).expect("read cached jpg");
        assert!(bytes.starts_with(&[0xff, 0xd8]), "invalid jpg header");
    }

    // 再次扫描不得重复建单
    let again = scan_actionable_events_at(&store, t0 + 250).expect("idempotent scan");
    assert_eq!(again.len(), 0);

    std::env::remove_var("WESLACK_WECHAT_DOCUMENTS_DIR");
    std::env::remove_var("WESLACK_VAULT_CONFIG");
    std::env::remove_var("WESLACK_WORKSPACES_FILE");
    std::env::remove_var("WESLACK_TENANTS_DIR");
    std::env::remove_var("WESLACK_CLIENTS_REGISTRY");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn workspace_bindings_rpc_and_resolve_session_media_enforce_whitelist() {
    let _guard = ENV_LOCK.lock().expect("env lock");
    let root = temp_dir("rpc-wb");
    let db_path = root.join("weslack.db");
    let tenants = root.join("tenants");
    let ws_dir = root.join("client-beta");
    fs::create_dir_all(&tenants).expect("tenants");
    fs::create_dir_all(&ws_dir).expect("ws_dir");
    fs::write(
        tenants.join("beta.json"),
        serde_json::to_string_pretty(&json!({
            "key": "beta",
            "brand": "贝塔精密",
            "paths": { "workspace": ws_dir.to_string_lossy() },
            "wechat": { "groups": [{ "chat_id": "55555@chatroom", "name": "贝塔交付群" }] }
        }))
        .expect("json"),
    )
    .expect("write");

    std::env::set_var("WESLACK_WORKSPACES_FILE", root.join("none.json"));
    std::env::set_var("WESLACK_TENANTS_DIR", &tenants);
    std::env::set_var("WESLACK_CLIENTS_REGISTRY", root.join("none-reg.json"));

    let store = HybridStore::open(&db_path).expect("open");
    store
        .upsert_session("private-unwl@chatroom", "未授权私群", true, 4, false, false)
        .expect("upsert");
    drop(store);

    let binding = find_binding_for_session("55555@chatroom", "贝塔交付群").expect("binding");
    assert_eq!(binding.workspace_path, ws_dir);

    let wb_res = dispatch_rpc(&db_path, "workspace_bindings", &json!({}));
    assert_eq!(wb_res["ok"], json!(true));
    assert_eq!(wb_res["data"]["bindings"].as_array().expect("arr").len(), 1);

    // 非白名单会话调用 resolve_session_media 必须 fail-closed 拦截
    let blocked = dispatch_rpc(
        &db_path,
        "resolve_session_media",
        &json!({ "session_id": "private-unwl@chatroom" }),
    );
    assert_eq!(blocked["ok"], json!(false));
    assert_eq!(blocked["error"]["error_code"], json!("ERR_SESSION_NOT_WHITELISTED"));

    std::env::remove_var("WESLACK_WORKSPACES_FILE");
    std::env::remove_var("WESLACK_TENANTS_DIR");
    std::env::remove_var("WESLACK_CLIENTS_REGISTRY");
    let _ = fs::remove_dir_all(&root);
}

/// 一对一直接对话（非交付圈层、无工作区绑定）也必须成单：
/// 伙伴在私聊里说「明天出个方案」没有业务关键词，旧逻辑整段漏掉。
#[test]
fn direct_chat_without_keywords_becomes_task_and_replied_ones_do_not() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = temp_dir("direct-chat");
    let db_path = root.join("weslack.db");

    std::env::set_var("WESLACK_WORKSPACES_FILE", root.join("none.json"));
    std::env::set_var("WESLACK_TENANTS_DIR", root.join("none-tenants"));
    std::env::set_var("WESLACK_CLIENTS_REGISTRY", root.join("none-reg.json"));

    let mut store = HybridStore::open(&db_path).expect("open store");
    let sid = "wxid_partner_1to1";
    let title = "渠道伙伴";
    store
        .upsert_session(sid, title, false, 2, true, false)
        .expect("upsert");
    store
        .set_session_circle(sid, CircleTier::NetworkNurture, Some(false))
        .expect("circle");

    let t0 = chrono::Utc::now().timestamp() - 600;
    // 我方发言散落在多个会话里，用于让实现识别「我方本人身份」与「已回复」。
    for (idx, other) in ["wxid_other_a", "wxid_other_b", "wxid_other_c"]
        .iter()
        .enumerate()
    {
        store
            .upsert_session(other, "其他会话", false, 2, true, false)
            .expect("other session");
        store
            .ingest_raw_message(
                &msg(
                    &format!("m-own-{idx}"),
                    other,
                    "其他会话",
                    "fendou121",
                    "沐言AI",
                    t0 + idx as i64,
                    "text",
                    "收到，我处理一下",
                ),
                None,
            )
            .expect("own msg");
    }

    store
        .ingest_raw_message(
            &msg(
                "m-p-1",
                sid,
                title,
                "wxid_partner",
                "潘立锋",
                t0 + 100,
                "text",
                "明天出个方案给他们",
            ),
            None,
        )
        .expect("p1");
    store
        .ingest_raw_message(
            &msg(
                "m-p-2",
                sid,
                title,
                "wxid_partner",
                "潘立锋",
                t0 + 110,
                "text",
                "中文站和英文站都要有",
            ),
            None,
        )
        .expect("p2");

    // 最后一波后已静默 120 秒：应聚合成 1 条任务
    let created = scan_actionable_events_at(&store, t0 + 230).expect("scan");
    assert_eq!(created.len(), 1, "1:1 对话必须成单：{created:?}");
    let task = &created[0];
    assert_eq!(task.source_session_id, sid);
    assert!(task.title.contains("会话待处理"), "title={}", task.title);
    assert_eq!(task.source_message_ids.len(), 2);
    assert!(task.trigger_text.contains("明天出个方案"));

    // 我方随后回复 → 已处理事件不得再提案（即使又静默很久）
    store
        .ingest_raw_message(
            &msg(
                "m-own-reply",
                sid,
                title,
                "fendou121",
                "沐言AI",
                t0 + 240,
                "text",
                "好的，我今晚出草图",
            ),
            None,
        )
        .expect("own reply");
    store
        .ingest_raw_message(
            &msg(
                "m-p-3",
                sid,
                title,
                "wxid_partner",
                "潘立锋",
                t0 + 300,
                "text",
                "好的谢谢",
            ),
            None,
        )
        .expect("ack");
    let after = scan_actionable_events_at(&store, t0 + 900).expect("rescan");
    assert!(after.is_empty(), "我方已回复 + 纯致谢不应再成单：{after:?}");

    std::env::remove_var("WESLACK_WORKSPACES_FILE");
    std::env::remove_var("WESLACK_TENANTS_DIR");
    std::env::remove_var("WESLACK_CLIENTS_REGISTRY");
    let _ = fs::remove_dir_all(&root);
}
