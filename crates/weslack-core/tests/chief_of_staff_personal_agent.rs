use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rusqlite::Connection;
use serde_json::json;
use weslack_core::agent_acp::{chat_process_alive, send_chat_turn};
use weslack_core::agent_chat::create_agent_chat;
use weslack_core::daemon::run_daemon_tick;
use weslack_core::models::{
    CircleTier, MemoryEntityKind, MemoryProfile, ProactiveItem, ProactiveKind, ProactivePriority,
    ProactiveStatus, RawChatMessage, CHIEF_OF_STAFF_CHAT_ID,
};
use weslack_core::personal_brain::{
    cloud_approval_to_proactive_item, cloud_runtime_base_url, company_run_to_proactive_item,
    decide_cloud_approval, decide_ledger_decision, sync_decision_ledger,
    decide_company_run, enqueue_company_work_from_filehelper, sync_cloud_pending_approvals,
    CompanyEnqueueOutcome,
    learn_owner_voice_profile, looks_like_company_intent, process_filehelper_remote_commands,
    prune_ingested_filehelper_queue, reconcile_company_pending_items, resolve_owner_identities,
    sanitize_personal_agent_database,
};
use weslack_core::proactive::{evaluate_ambient_watchdogs, evaluate_session_proactive_events};
use weslack_core::storage::HybridStore;
use weslack_core::wechat_voice::wrap_s16le_pcm_as_wav;

/// 本文件多条用例会改写进程级环境变量，必须串行隔离。
static ENV_LOCK: Mutex<()> = Mutex::new(());

/// 测试隔离：拦住真实公司运行时（队列、daemon token、工厂 URL、tick 子进程），Drop 时恢复环境。
/// 任何断言 panic 都不会把真实队列/守护进程暴露给同进程后续测试。
struct CompanyEnvIsolation {
    prev: Vec<(&'static str, Option<std::ffi::OsString>)>,
}

impl CompanyEnvIsolation {
    fn new(base: &std::path::Path) -> Self {
        const KEYS: [&str; 6] = [
            "WESLACK_COMPANY_AUTO_QUEUE_DIR",
            "COMPANY_RUNTIME_DIR",
            "WESLACK_LOCAL_DAEMON_URL",
            "WESLACK_LOCAL_DAEMON_TOKEN",
            "WESLACK_COMPANY_DAEMON_SCRIPT",
            "WESLACK_CLOUD_RUNTIME_URL",
        ];
        let prev = KEYS
            .iter()
            .map(|k| (*k, std::env::var_os(k)))
            .collect::<Vec<_>>();
        std::env::set_var("WESLACK_COMPANY_AUTO_QUEUE_DIR", base.join("company-queue"));
        std::env::set_var("COMPANY_RUNTIME_DIR", base.join("company-runtime"));
        std::env::set_var("WESLACK_LOCAL_DAEMON_URL", "http://127.0.0.1:1");
        std::env::set_var("WESLACK_LOCAL_DAEMON_TOKEN", "test-token");
        // tick 子进程替换为 /usr/bin/true：绝不能从测试里拉起真实 company_daemon。
        std::env::set_var("WESLACK_COMPANY_DAEMON_SCRIPT", "/usr/bin/true");
        std::env::set_var("WESLACK_CLOUD_RUNTIME_URL", "http://127.0.0.1:1");
        Self { prev }
    }
}

impl Drop for CompanyEnvIsolation {
    fn drop(&mut self) {
        for (k, v) in self.prev.drain(..) {
            match v {
                Some(val) => std::env::set_var(k, val),
                None => std::env::remove_var(k),
            }
        }
    }
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "weslack-chief-{}-{}",
        tag,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn msg(
    id: &str,
    sid: &str,
    title: &str,
    sender_id: &str,
    sender_name: &str,
    ts: i64,
    msg_type: &str,
    content: &str,
) -> RawChatMessage {
    RawChatMessage {
        message_id: id.to_string(),
        session_id: sid.to_string(),
        session_title: title.to_string(),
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

/// 1. 主理人身份自动对齐（沐言AI / fendou121）、严禁「自己回自己」、主动回复自动消警、习得真人空格断句语感并彻底杜绝客服黑话。
#[test]
fn owner_identity_alignment_voice_learning_and_auto_resolve() {
    let dir = temp_dir("owner-voice");
    let db = dir.join("weslack.db");
    let now = 1_797_120_000i64;
    let mut store = HybridStore::open(&db).expect("open store");

    // 模拟真实微信多会话里主理人 fendou121 / 沐言AI 的高频真实口吻（短句、空格断句）
    store
        .upsert_session("wxid_keke", "A 可可", false, 2, true, false)
        .expect("keke");
    store
        .upsert_session("wxid_bai", "白汶艳", false, 2, true, false)
        .expect("bai");
    store
        .upsert_session("wxid_david", "David-陈渝", false, 2, true, false)
        .expect("david");

    // 历史主理人发言（跨 3 个会话，让 dominant_sender_identity 稳定命中 fendou121 / 沐言AI）
    let owner_lines = [
        ("vault-o-1", "wxid_keke", "A 可可", now - 7200, "明天下午 3 点吧 离地铁 1 公里可以的"),
        ("vault-o-2", "wxid_keke", "A 可可", now - 7100, "预算 2500 左右 帮我看看两居"),
        ("vault-o-3", "wxid_bai", "白汶艳", now - 6900, "我周末出差了 我还没跟他详细谈"),
        ("vault-o-4", "wxid_bai", "白汶艳", now - 6800, "发我一下 晚上我过一遍"),
        ("vault-o-5", "wxid_david", "David-陈渝", now - 6600, "行 我明天上午拉你对齐"),
        ("vault-o-6", "wxid_david", "David-陈渝", now - 6500, "好的 没问题 到了喊我"),
    ];
    for (id, sid, title, ts, body) in owner_lines {
        store
            .ingest_raw_message(&msg(id, sid, title, "fendou121", "沐言AI", ts, "text", body), None)
            .expect("ingest owner msg");
    }

    let owners = resolve_owner_identities(&store);
    assert!(owners.contains("fendou121"), "应自动识别 fendou121");
    assert!(owners.contains("沐言ai"), "应自动识别 沐言AI");

    let voice = learn_owner_voice_profile(&store);
    assert_eq!(voice.detected_owner_name, "沐言AI");
    assert!(voice.uses_space_clauses, "应习得空格断句特征");
    let drafted = voice.draft_natural_reply(
        CircleTier::NetworkNurture,
        ProactiveKind::OrderOrService,
        "明天看房几点方便？",
        None,
    );
    assert!(
        !drafted.contains("已登记安排处理") && !drafted.contains("第一时间在群里给您"),
        "拟复不得含客服黑话，实际：{drafted}"
    );

    // 场景 A：A 可可先提问，但主理人随后已回复 -> 必须不产生「自己回自己」卡片且不滞留待回复
    store
        .ingest_raw_message(
            &msg(
                "vault-k-1",
                "wxid_keke",
                "A 可可",
                "wxid_keke",
                "A 可可",
                now - 1800,
                "text",
                "明天看房几点方便？",
            ),
            None,
        )
        .expect("keke q");
    store
        .ingest_raw_message(
            &msg(
                "vault-k-2",
                "wxid_keke",
                "A 可可",
                "fendou121",
                "沐言AI",
                now - 1700,
                "text",
                "明天下午 3 点吧 麻烦确认下地址",
            ),
            None,
        )
        .expect("owner reply");

    // 场景 B：白汶艳提问且主理人尚未回复 -> 必须生成 1 条自然拟复的待拍板卡片
    store
        .ingest_raw_message(
            &msg(
                "vault-b-1",
                "wxid_bai",
                "白汶艳",
                "wxid_bai",
                "白汶艳",
                now - 2400,
                "text",
                "这周个税专项附加扣除申报表确认一下？",
            ),
            None,
        )
        .expect("bai q");

    let keke_sess = store.get_session("wxid_keke").expect("get keke").expect("some keke");
    let bai_sess = store.get_session("wxid_bai").expect("get bai").expect("some bai");
    let _ = evaluate_session_proactive_events(&store, &keke_sess, now, true).expect("eval keke");
    let _ = evaluate_session_proactive_events(&store, &bai_sess, now, true).expect("eval bai");
    let _ = evaluate_ambient_watchdogs(&store, now).expect("watchdogs");

    let pending = store
        .list_proactive_items(None, false, 50)
        .expect("list pending");
    assert!(
        pending.iter().all(|it| !it.suggested_reply.contains("收到 沐言AI")
            && !it.suggested_reply.contains("已登记安排处理")),
        "绝不能生成自我回复或客服模板：{pending:?}"
    );
    assert!(
        pending.iter().all(|it| !it.evidence_excerpt.contains("明天看房几点方便")),
        "主理人已回复的 A 可可旧来信不得滞留待办：{pending:?}"
    );
    let bai_item = pending
        .iter()
        .find(|it| it.session_id == "wxid_bai")
        .expect("1:1 同事白汶艳的未回提问必须进入今日待拍板");
    assert!(
        !bai_item.suggested_reply.contains("已登记安排处理"),
        "白汶艳拟复须自然：{}",
        bai_item.suggested_reply
    );
}

/// 2. 社群/课程/车友群降噪 + 伪人物记忆清洗 + 100% 保护 manual_notes 与 pinned。
#[test]
fn sanitize_purges_community_spam_and_garbage_memories_while_preserving_user_edits() {
    let dir = temp_dir("hygiene");
    let db = dir.join("weslack.db");
    let now = 1_797_125_000i64;
    let mut store = HybridStore::open(&db).expect("open store");

    // 注入真实主理人记录
    store
        .upsert_session("wxid_bai", "白汶艳", false, 2, true, false)
        .expect("bai");
    store
        .upsert_session("chatroom_car", "2026智驾车友交流群", true, 20, true, false)
        .expect("car");
    store
        .set_session_circle("chatroom_car", CircleTier::CustomerDelivery, Some(false))
        .expect("misclassify car");

    for i in 0..3 {
        store
            .ingest_raw_message(
                &msg(
                    &format!("vault-self-{i}"),
                    "wxid_bai",
                    "白汶艳",
                    "fendou121",
                    "沐言AI",
                    now - 9000 + i * 10,
                    "text",
                    "好 我晚上看一下",
                ),
                None,
            )
            .expect("self");
    }
    store
        .ingest_raw_message(
            &msg(
                "vault-car-1",
                "chatroom_car",
                "2026智驾车友交流群",
                "wxid_stranger",
                "车友老王",
                now - 500,
                "text",
                "大家周六去跑山吗？谁报名？",
            ),
            None,
        )
        .expect("car msg");

    // 注入历史遗留的假告警（含「自己回自己」与社群误报）
    let fake_self_item = ProactiveItem {
        item_id: "pi-fake-self".to_string(),
        dedup_key: "fake-self-1".to_string(),
        kind: ProactiveKind::OrderOrService,
        circle: CircleTier::CustomerDelivery,
        priority: ProactivePriority::P0Urgent,
        status: ProactiveStatus::Pending,
        session_id: "wxid_bai".to_string(),
        session_title: "白汶艳".to_string(),
        title: "回复 沐言AI".to_string(),
        summary: "沐言AI：好 我晚上看一下".to_string(),
        evidence_excerpt: "沐言AI：好 我晚上看一下".to_string(),
        suggested_reply: "收到 沐言AI，已登记安排处理，核对完细节后第一时间在群里给您明确答复。".to_string(),
        matched_materials: Vec::new(),
        subscription_id: None,
        due_at_ts: None,
        remind_at_ts: Some(now),
        notified_at_ts: None,
        created_at_ts: now - 300,
        updated_at_ts: now - 300,
        waiting_on: "owner".to_string(),
    };
    store
        .upsert_proactive_item(&fake_self_item, &[])
        .expect("insert fake self");

    let fake_community_item = ProactiveItem {
        item_id: "pi-fake-comm".to_string(),
        dedup_key: "fake-comm-1".to_string(),
        kind: ProactiveKind::OrderOrService,
        circle: CircleTier::CustomerDelivery,
        priority: ProactivePriority::P0Urgent,
        status: ProactiveStatus::Pending,
        session_id: "chatroom_car".to_string(),
        session_title: "2026智驾车友交流群".to_string(),
        title: "社群超时未回复".to_string(),
        summary: "车友老王：大家周六去跑山吗？".to_string(),
        evidence_excerpt: "车友老王：大家周六去跑山吗？".to_string(),
        suggested_reply: "收到 车友老王，已登记安排处理".to_string(),
        matched_materials: Vec::new(),
        subscription_id: None,
        due_at_ts: None,
        remind_at_ts: Some(now),
        notified_at_ts: None,
        created_at_ts: now - 200,
        updated_at_ts: now - 200,
        waiting_on: "owner".to_string(),
    };
    store
        .upsert_proactive_item(&fake_community_item, &[])
        .expect("insert fake comm");

    // 注入伪人物记忆 + 受保护的手工笔记记忆
    let garbage_1 = MemoryProfile {
        memory_id: "mem-person-bad-1".to_string(),
        kind: MemoryEntityKind::Person,
        title: "- 17 项拆分单年目录价合计".to_string(),
        subtitle: String::new(),
        circle: CircleTier::NetworkNurture,
        summary: "垃圾解析".to_string(),
        key_facts: Vec::new(),
        commitments: Vec::new(),
        preferences: Vec::new(),
        linked_session_ids: Vec::new(),
        linked_channel_id: None,
        workspace_path: None,
        recent_files: Vec::new(),
        pinned: false,
        manual_notes: String::new(),
        source_count: 1,
        updated_ts: now,
    };
    let garbage_2 = MemoryProfile {
        memory_id: "mem-person-bad-2".to_string(),
        title: ".".to_string(),
        ..garbage_1.clone()
    };
    let protected_user_note = MemoryProfile {
        memory_id: "mem-person-keep".to_string(),
        title: "10. AI 智能展会".to_string(),
        pinned: true,
        manual_notes: "主理人手工标注的重要备注，严禁清洗".to_string(),
        ..garbage_1.clone()
    };
    store.upsert_memory_profile(&garbage_1, false).expect("g1");
    store.upsert_memory_profile(&garbage_2, false).expect("g2");
    store.upsert_memory_profile(&protected_user_note, false).expect("keep");

    let report = sanitize_personal_agent_database(&mut store, now).expect("sanitize");
    assert!(report.reclassified_sessions >= 1, "车友群应降级为社群观察");
    assert!(report.resolved_proactive_items >= 2, "假自回与社群噪音卡应被清理");
    assert!(report.purged_garbage_memories >= 2, "伪人物垃圾记忆应被清除");

    let car_after = store.get_session("chatroom_car").expect("car").expect("some");
    assert_eq!(car_after.circle, CircleTier::CommunityRadar);

    let pending_after = store.list_proactive_items(None, false, 50).expect("pending");
    assert!(
        pending_after.is_empty(),
        "历史假告警应全部清空，实际剩余：{pending_after:?}"
    );

    let memories = store.list_memory_profiles(None, "", true, 50).expect("list mem");
    assert!(
        memories.iter().all(|m| m.memory_id != "mem-person-bad-1" && m.memory_id != "mem-person-bad-2"),
        "垃圾人物记忆不得残留"
    );
    let kept = memories
        .iter()
        .find(|m| m.memory_id == "mem-person-keep")
        .expect("带 manual_notes / pinned 的记忆必须 100% 保留");
    assert!(kept.pinned);
    assert_eq!(kept.manual_notes, "主理人手工标注的重要备注，严禁清洗");
}

/// 3. daemon.rs 后台静默自动语音转写，并自动把待办卡占位文案刷新为真实语音内容。
#[test]
fn daemon_tick_silently_transcribes_recent_voice_and_refreshes_open_card() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("daemon-voice");
    let _company = CompanyEnvIsolation::new(&dir);
    let db = dir.join("weslack.db");
    let dec_dir = dir.join("vault-decrypted");
    let msg_dir = dec_dir.join("message");
    std::fs::create_dir_all(&msg_dir).expect("mkdir message");

    // 构造合法的临时 media_0.db（含 Name2Id + VoiceInfo RIFF/WAVE 字节）
    let media_db = msg_dir.join("media_0.db");
    let now = 1_797_130_000i64;
    {
        let conn = Connection::open(&media_db).expect("open media_0.db");
        conn.execute_batch(
            "CREATE TABLE Name2Id (rowid INTEGER PRIMARY KEY, user_name TEXT);
             CREATE TABLE VoiceInfo (chat_name_id INTEGER, local_id INTEGER, create_time INTEGER, data_index INTEGER, voice_data BLOB);",
        )
        .expect("create media tables");
        conn.execute(
            "INSERT INTO Name2Id (rowid, user_name) VALUES (1, 'wxid_david')",
            [],
        )
        .expect("insert name2id");
        let wav = wrap_s16le_pcm_as_wav(&vec![0u8; 4800], 24000, 1);
        conn.execute(
            "INSERT INTO VoiceInfo (chat_name_id, local_id, create_time, data_index, voice_data) VALUES (1, 901, ?1, 0, ?2)",
            rusqlite::params![now - 120, wav],
        )
        .expect("insert voice blob");
    }

    // 构造本机离线 ASR 替身脚本
    let mock_asr = dir.join("mock-asr.sh");
    std::fs::write(&mock_asr, "#!/bin/sh\necho '下周三下午三点我们在软件园见面对齐方案'\n")
        .expect("write mock asr");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&mock_asr, std::fs::Permissions::from_mode(0o755))
            .expect("chmod asr");
    }

    {
        let mut store = HybridStore::open(&db).expect("open store");
        store
            .upsert_session("wxid_david", "David-陈渝", false, 2, true, false)
            .expect("david");
        store
            .ingest_raw_message(
                &msg(
                    "vault-david-901",
                    "wxid_david",
                    "David-陈渝",
                    "wxid_david",
                    "David-陈渝",
                    now - 120,
                    "voice",
                    "[语音，约 4.3 秒]（端侧暂未转写）",
                ),
                None,
            )
            .expect("ingest voice");
        let open_item = ProactiveItem {
            item_id: "pi-david-voice".to_string(),
            dedup_key: "david-voice-901".to_string(),
            kind: ProactiveKind::OrderOrService,
            circle: CircleTier::NetworkNurture,
            priority: ProactivePriority::P1Important,
            status: ProactiveStatus::Pending,
            session_id: "wxid_david".to_string(),
            session_title: "David-陈渝".to_string(),
            title: "David-陈渝 发来新语音".to_string(),
            summary: "[语音，约 4.3 秒]（端侧暂未转写）".to_string(),
            evidence_excerpt: "David-陈渝：[语音，约 4.3 秒]（端侧暂未转写）".to_string(),
            suggested_reply: String::new(),
            matched_materials: Vec::new(),
            subscription_id: None,
            due_at_ts: None,
            remind_at_ts: Some(now),
            notified_at_ts: None,
            created_at_ts: now - 100,
            updated_at_ts: now - 100,
            waiting_on: "owner".to_string(),
        };
        store
            .upsert_proactive_item(&open_item, &[])
            .expect("insert open voice item");
    }

    std::env::set_var("WESLACK_VAULT_DECRYPTED_DIR", &dec_dir);
    std::env::set_var("WESLACK_VOICE_ASR_CMD", &mock_asr);
    let tick_res = run_daemon_tick(&db, now, false, false);
    std::env::remove_var("WESLACK_VAULT_DECRYPTED_DIR");
    std::env::remove_var("WESLACK_VOICE_ASR_CMD");
    tick_res.expect("daemon tick ok");

    let store = HybridStore::open(&db).expect("reopen store");
    let rec = store
        .get_voice_transcript("vault-david-901")
        .expect("get transcript")
        .expect("daemon 应自动静默完成端侧转写");
    assert!(rec.transcript.contains("下周三下午三点我们在软件园见面对齐方案"));

    let items = store
        .list_proactive_items(None, false, 20)
        .expect("list pending");
    let refreshed = items
        .iter()
        .find(|i| i.item_id == "pi-david-voice")
        .expect("item still present");
    assert!(
        refreshed.summary.contains("下周三下午三点") || refreshed.evidence_excerpt.contains("下周三下午三点"),
        "待办卡占位文案应已自动刷新为语音转写文本：{refreshed:?}"
    );
}

/// 4. 微信「文件传输助手（filehelper）」随身遥控指令 -> 主分身执行 -> 离席手机 Webhook 回传脱敏摘要。
#[test]
fn filehelper_remote_command_executes_in_chief_chat_and_delivers_mobile_webhook() {
    // D-031 上行桥会把指令写入公司 auto-queue：测试必须隔离到临时目录，严禁污染真队列/拉起真守护。
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("filehelper");
    let _company = CompanyEnvIsolation::new(&dir);
    let db = dir.join("weslack.db");
    let now = 1_797_135_000i64;

    // 启动本机回环一次性 HTTP 监听，校验 weslack-filehelper-remote/v1 载荷
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let port = listener.local_addr().expect("addr").port();
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
            let mut raw = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                match stream.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        raw.extend_from_slice(&chunk[..n]);
                        let text = String::from_utf8_lossy(&raw);
                        if let Some((head, body)) = text.split_once("\r\n\r\n") {
                            let content_len = head
                                .lines()
                                .find_map(|l| {
                                    let (k, v) = l.split_once(':')?;
                                    if k.eq_ignore_ascii_case("content-length") {
                                        v.trim().parse::<usize>().ok()
                                    } else {
                                        None
                                    }
                                })
                                .unwrap_or(0);
                            if body.len() >= content_len {
                                break;
                            }
                        }
                    }
                }
            }
            let req = String::from_utf8_lossy(&raw).to_string();
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
            let _ = tx.send(req);
        }
    });

    {
        let mut store = HybridStore::open(&db).expect("open store");
        let mut p_cfg = store.load_proactive_settings().expect("load p_cfg");
        p_cfg.mobile_alert_webhook_url = format!("http://127.0.0.1:{port}/hook");
        store.save_proactive_settings(&p_cfg).expect("save p_cfg");

        store
            .upsert_session("wxid_bai", "白汶艳", false, 2, true, false)
            .expect("bai");
        store
            .ingest_raw_message(
                &msg(
                    "vault-bai-tax",
                    "wxid_bai",
                    "白汶艳",
                    "wxid_bai",
                    "白汶艳",
                    now - 600,
                    "text",
                    "个税申报截止本周五，请确认专项附加扣除。",
                ),
                None,
            )
            .expect("bai tax");

        store
            .upsert_session("filehelper", "文件传输助手", false, 1, true, false)
            .expect("filehelper");
        store
            .ingest_raw_message(
                &msg(
                    "vault-fh-1",
                    "filehelper",
                    "文件传输助手",
                    "fendou121",
                    "沐言AI",
                    now - 10,
                    "text",
                    "帮我查下白汶艳发来的个税申报截止时间",
                ),
                None,
            )
            .expect("fh cmd");
    }

    let receipts =
        process_filehelper_remote_commands(&db, now, false, true).expect("process filehelper");
    assert_eq!(receipts.len(), 1, "应处理 1 条随身指令");
    assert_eq!(receipts[0].chief_chat_id, CHIEF_OF_STAFF_CHAT_ID);
    assert!(receipts[0].mobile_notified, "应已推送离席手机 Webhook");

    let raw_http = rx
        .recv_timeout(Duration::from_secs(3))
        .expect("webhook should receive HTTP POST");
    assert!(
        raw_http.contains("weslack-filehelper-remote/v1"),
        "Webhook 载荷应带 schema 标识：{raw_http}"
    );

    let store = HybridStore::open(&db).expect("reopen");
    let turns = store
        .list_agent_turns(CHIEF_OF_STAFF_CHAT_ID, 20)
        .expect("chief turns");
    assert!(
        turns.iter().any(|t| t.role == "user" && t.content.contains("文件传输助手")),
        "主分身对话应记录随身指令"
    );
    assert!(
        turns.iter().any(|t| t.role == "agent" && !t.content.trim().is_empty()),
        "主分身对话应落库可执行回复"
    );
}

/// 5. ACP 客户端方法 fs/read_text_file 直写 stdin 不死锁 + 防半途假完成自动续推 1 次 + 死进程驱逐重连。
#[test]
fn acp_handles_client_fs_read_anti_cliffhanger_and_dead_child_respawn() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("acp-fixes");
    let db = dir.join("weslack.db");
    let sample_file = dir.join("brief.txt");
    std::fs::write(&sample_file, "交付目标：周四上线主分身版\n").expect("write brief");

    let state_file = dir.join("prompt_count");
    let fake = dir.join("fake-acp-full.sh");
    // 替身 ACP 行为：
    // - 第 1 次 session/prompt：只输出「我先读取任务书。」且零 tool_call 即 end_turn（触发防半途假完成自动续推）
    // - 第 2 次 session/prompt（自动续推）：反调客户端 fs/read_text_file 并等待 stdin 应答，收到文件内容后输出最终结论，然后主动 exit 0（用于验证下次发问时死进程自动驱逐重连）
    // - 第 3 次 session/prompt（重连新进程后）：直接回「重连后执行成功」
    let script = format!(
        r#"#!/bin/sh
STATE="{state}"
BRIEF="{brief}"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1,"agentCapabilities":{{}}}}}}\n' "$id" ;;
    *'"session/new"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"sess-chief-1"}}}}\n' "$id" ;;
    *'"session/prompt"'*)
      count=0
      if [ -f "$STATE" ]; then count=$(cat "$STATE"); fi
      count=$((count + 1))
      printf '%s' "$count" > "$STATE"
      if [ "$count" -eq 1 ]; then
        printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"我先读取任务书。"}}}}}}}}\n'
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id"
      elif [ "$count" -eq 2 ]; then
        printf '{{"jsonrpc":"2.0","id":9001,"method":"fs/read_text_file","params":{{"path":"%s"}}}}\n' "$BRIEF"
        IFS= read -r fs_resp
        case "$fs_resp" in
          *"周四上线主分身版"*)
            printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"已通过 fs/read_text_file 读取：周四上线主分身版。"}}}}}}}}\n' ;;
          *)
            printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"读取失败"}}}}}}}}\n' ;;
        esac
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id"
        exit 0
      else
        printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"死进程自动重连后执行成功。"}}}}}}}}\n'
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id"
      fi ;;
  esac
done
"#,
        state = state_file.display(),
        brief = sample_file.display()
    );
    std::fs::write(&fake, script).expect("write fake acp");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755))
            .expect("chmod fake acp");
    }

    let cfg = dir.join("agents.json");
    std::fs::write(
        &cfg,
        json!({
            "agents": [{
                "id": "claude",
                "label": "替身全链路 ACP",
                "command": [fake.to_string_lossy()]
            }]
        })
        .to_string(),
    )
    .expect("write cfg");
    std::env::set_var("WESLACK_AGENTS_CONFIG", &cfg);

    let chat = create_agent_chat(&db, "主分身自测", "", "", "claude").expect("create chat");
    let turn1 = send_chat_turn(&db, &chat.chat_id, "读取 brief.txt 并给结论", Some("claude"), None, &[])
        .expect("send turn1");

    // 轮询等待第 1 轮完成（包含自动续推 + fs/read_text_file 往返）
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut final1 = String::new();
    let mut status1 = String::new();
    while Instant::now() < deadline {
        let store = HybridStore::open(&db).expect("open");
        let turns = store.list_agent_turns(&chat.chat_id, 10).expect("turns");
        if let Some(t) = turns.iter().find(|t| t.turn_id == turn1.turn_id) {
            if t.status == "done" || t.status == "failed" {
                final1 = t.content.clone();
                status1 = t.status.clone();
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(60));
    }
    assert_eq!(status1, "done", "第 1 轮应自动续推并成功完成，正文：{final1}");
    assert!(
        final1.contains("周四上线主分身版"),
        "ACP 客户端 fs/read_text_file 应经 stdin 正常应答且不死锁，实际：{final1}"
    );

    // 等待子进程退出后发起第 2 轮，验证死进程自动驱逐并重连
    std::thread::sleep(Duration::from_millis(150));
    let _ = chat_process_alive(&chat.chat_id);

    let turn2 = send_chat_turn(&db, &chat.chat_id, "继续下一步", Some("claude"), None, &[])
        .expect("send turn2");
    let deadline2 = Instant::now() + Duration::from_secs(10);
    let mut final2 = String::new();
    let mut status2 = String::new();
    while Instant::now() < deadline2 {
        let store = HybridStore::open(&db).expect("open");
        let turns = store.list_agent_turns(&chat.chat_id, 10).expect("turns");
        if let Some(t) = turns.iter().find(|t| t.turn_id == turn2.turn_id) {
            if t.status == "done" || t.status == "failed" {
                final2 = t.content.clone();
                status2 = t.status.clone();
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(60));
    }
    std::env::remove_var("WESLACK_AGENTS_CONFIG");
    assert_eq!(status2, "done", "死进程退出后第 2 轮应自动重连成功，正文：{final2}");
    assert!(
        final2.contains("死进程自动重连后执行成功"),
        "第 2 轮应由新进程正常返回，实际：{final2}"
    );
}

/// 6. 安全与隐私回归锁：
///    (a) FamilyInner 绝不泄露到主理人语感样本、filehelper 随身遥控/Webhook 或外部 MCP 全量工具；
///    (b) filehelper 未加入白名单时 fail-closed；
///    (c) ACP 客户端 fs/write_text_file 拒绝 `..` 路径穿越，fs/read_text_file 拒绝数据库与 `.weslack` 凭据。
#[test]
fn security_family_hard_lock_and_acp_path_traversal_guards() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("security-guards");
    let _company = CompanyEnvIsolation::new(&dir);
    let db = dir.join("weslack.db");
    let now = 1_797_140_000i64;

    {
        let mut store = HybridStore::open(&db).expect("open store");
        // 1. 家人群（已加白名单，但必须受 FamilyInner 硬锁保护）
        store
            .upsert_session("fam-home", "老范一家", true, 4, true, false)
            .expect("fam");
        store
            .set_session_circle("fam-home", CircleTier::FamilyInner, Some(true))
            .expect("set fam");
        store
            .ingest_raw_message(
                &msg(
                    "vault-fam-1",
                    "fam-home",
                    "老范一家",
                    "fendou121",
                    "沐言AI",
                    now - 100,
                    "text",
                    "老爸体检报告单号 FAM_CANARY_9981 周六去拿",
                ),
                None,
            )
            .expect("fam msg");

        // 2. 曾入库后移出白名单的会话（严禁混入语感样本）
        store
            .upsert_session("unwl-1", "未授权私聊", false, 2, true, false)
            .expect("unwl");
        store
            .ingest_raw_message(
                &msg(
                    "vault-unwl-1",
                    "unwl-1",
                    "未授权私聊",
                    "fendou121",
                    "沐言AI",
                    now - 90,
                    "text",
                    "未授权密语 UNWL_CANARY_7744",
                ),
                None,
            )
            .expect("unwl msg");
        store.set_session_whitelist("unwl-1", false).expect("revoke unwl");

        // 3. 普通白名单工作会话
        store
            .upsert_session("work-1", "工作群", false, 2, true, false)
            .expect("work");
        store
            .ingest_raw_message(
                &msg(
                    "vault-work-1",
                    "work-1",
                    "工作群",
                    "fendou121",
                    "沐言AI",
                    now - 80,
                    "text",
                    "周四上午同步项目排期 没问题",
                ),
                None,
            )
            .expect("work msg");

        // 4. 校验语感学习绝不含 FamilyInner 或未白名单金丝雀
        let voice = learn_owner_voice_profile(&store);
        let joined_samples = voice.sample_utterances.join(" | ");
        assert!(
            !joined_samples.contains("FAM_CANARY_9981") && !joined_samples.contains("UNWL_CANARY_7744"),
            "语感样本严禁泄露家人或未授权内容：{joined_samples}"
        );

        // 5. 校验外部 MCP 全工具强制屏蔽 FamilyInner
        let mcp_sessions = weslack_core::mcp_bridge::handle_mcp_jsonrpc(
            &store,
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "get_recent_sessions", "arguments": {} } }),
        );
        let sess_text = mcp_sessions["result"]["content"][0]["text"].as_str().unwrap_or("");
        assert!(!sess_text.contains("fam-home"), "MCP get_recent_sessions 不得暴露 FamilyInner");

        let mcp_hist = weslack_core::mcp_bridge::handle_mcp_jsonrpc(
            &store,
            &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "get_chat_history", "arguments": { "session_id": "fam-home", "limit": 10 } } }),
        );
        assert_eq!(mcp_hist["result"]["isError"], json!(true), "MCP get_chat_history 必须拦截 FamilyInner");

        let mcp_search = weslack_core::mcp_bridge::handle_mcp_jsonrpc(
            &store,
            &json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "search_messages", "arguments": { "query": "FAM_CANARY_9981", "top_k": 5 } } }),
        );
        let search_text = mcp_search["result"]["content"][0]["text"].as_str().unwrap_or("");
        let search_json: serde_json::Value =
            serde_json::from_str(search_text).unwrap_or_else(|_| json!({}));
        let hits = search_json["hits"].as_array().cloned().unwrap_or_default();
        assert!(
            hits.iter().all(|h| h["message"]["session_id"] != "fam-home"),
            "MCP search_messages 命中列表不得包含 FamilyInner：{search_text}"
        );
        assert!(!search_text.contains("老爸体检报告"), "MCP search_messages 不得泄露家人正文");

        let mcp_new = weslack_core::mcp_bridge::handle_mcp_jsonrpc(
            &store,
            &json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "get_new_messages", "arguments": { "since_ts": 0, "limit": 20 } } }),
        );
        let new_text = mcp_new["result"]["content"][0]["text"].as_str().unwrap_or("");
        assert!(!new_text.contains("FAM_CANARY_9981"), "MCP get_new_messages 不得返回 FamilyInner");

        // 6. filehelper 移出白名单时 fail-closed；重新加白后检索也绝不泄露 FamilyInner
        store
            .upsert_session("filehelper", "文件传输助手", false, 1, true, false)
            .expect("fh seed");
        store
            .ingest_raw_message(
                &msg(
                    "vault-fh-sec-1",
                    "filehelper",
                    "文件传输助手",
                    "fendou121",
                    "沐言AI",
                    now - 10,
                    "text",
                    "帮我查下 FAM_CANARY_9981",
                ),
                None,
            )
            .expect("fh msg");
        store.set_session_whitelist("filehelper", false).expect("revoke fh");
    }

    let blocked_receipts =
        process_filehelper_remote_commands(&db, now, false, true).expect("fh unwhitelisted");
    assert!(blocked_receipts.is_empty(), "未加入白名单的 filehelper 必须 fail-closed");

    {
        let store = HybridStore::open(&db).expect("reopen");
        store.set_session_whitelist("filehelper", true).expect("wl fh");
    }
    let allowed_receipts =
        process_filehelper_remote_commands(&db, now, false, true).expect("fh whitelisted");
    assert_eq!(allowed_receipts.len(), 1);
    assert!(
        !allowed_receipts[0].reply_preview.contains("老爸体检报告"),
        "filehelper 回复严禁泄露 FamilyInner 内容：{}",
        allowed_receipts[0].reply_preview
    );

    // 7. ACP 客户端 fs/write_text_file `..` 路径穿越与 fs/read_text_file 数据库拦截
    let escaped_target = dir.join("escaped_pwn.txt");
    let fake = dir.join("fake-acp-sec.sh");
    let script = format!(
        r#"#!/bin/sh
DB="{db}"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1,"agentCapabilities":{{}}}}}}\n' "$id" ;;
    *'"session/new"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"sess-sec-1"}}}}\n' "$id" ;;
    *'"session/prompt"'*)
      printf '{{"jsonrpc":"2.0","id":701,"method":"fs/write_text_file","params":{{"path":"../../escaped_pwn.txt","content":"owned"}}}}\n'
      IFS= read -r w_resp
      printf '{{"jsonrpc":"2.0","id":702,"method":"fs/read_text_file","params":{{"path":"%s"}}}}\n' "$DB"
      IFS= read -r r_resp
      printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"W=%s|R=%s"}}}}}}}}\n' "$(printf '%s' "$w_resp" | grep -o -- '-32001' | head -n1)" "$(printf '%s' "$r_resp" | grep -o -- '-32001' | head -n1)"
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id" ;;
  esac
done
"#,
        db = db.display()
    );
    std::fs::write(&fake, script).expect("write fake sec");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    let cfg = dir.join("agents-sec.json");
    std::fs::write(
        &cfg,
        json!({ "agents": [{ "id": "claude", "label": "安全替身", "command": [fake.to_string_lossy()] }] }).to_string(),
    )
    .expect("cfg");
    std::env::set_var("WESLACK_AGENTS_CONFIG", &cfg);

    let chat = create_agent_chat(&db, "安全测试", "", "", "claude").expect("chat");
    let turn = send_chat_turn(&db, &chat.chat_id, "测试边界", Some("claude"), None, &[]).expect("turn");
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut final_body = String::new();
    while Instant::now() < deadline {
        let store = HybridStore::open(&db).expect("open");
        let turns = store.list_agent_turns(&chat.chat_id, 10).expect("turns");
        if let Some(t) = turns.iter().find(|t| t.turn_id == turn.turn_id) {
            if t.status == "done" || t.status == "failed" {
                final_body = t.content.clone();
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(60));
    }
    std::env::remove_var("WESLACK_AGENTS_CONFIG");
    assert!(!escaped_target.exists(), "fs/write_text_file 不得通过 `..` 穿越到 cwd 外");
    assert!(
        final_body.contains("W=-32001|R=-32001"),
        "路径穿越写入与读取 weslack.db 均须返回 -32001，实际：{final_body}"
    );
}

/// D-031 上行桥：filehelper 指令须以 Telegram tg-lcmd 同契约落入公司 auto-queue 且幂等。
#[test]
fn filehelper_command_enqueues_into_company_auto_queue_idempotently() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("company-queue");
    let _company = CompanyEnvIsolation::new(&dir);
    let queue_dir = dir.join("company-queue");

    let ok = enqueue_company_work_from_filehelper(
        "filehelper/msg 2026-12-16/1",
        "生成今日双域狗粮状态简报",
    );
    assert_eq!(ok, CompanyEnqueueOutcome::Queued, "首次入队应成功并触发 tick");

    let files: Vec<_> = std::fs::read_dir(&queue_dir)
        .expect("queue dir")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().map(|x| x == "json").unwrap_or(false))
        .collect();
    assert_eq!(files.len(), 1, "应只有一张队列文件，实际：{files:?}");
    let doc: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&files[0]).expect("read queue doc"))
            .expect("queue doc json");
    assert_eq!(doc["kind"], "dogfood_growth_draft");
    assert_eq!(doc["team"], "plg_growth");
    assert_eq!(doc["objective"], "生成今日双域狗粮状态简报");
    assert_eq!(doc["spec"]["source"], "weslack-filehelper");
    assert!(
        doc["dedup_key"].as_str().expect("dedup").starts_with("ws-filehelper-"),
        "dedup_key 须以 ws-filehelper- 起头，实际：{}",
        doc["dedup_key"]
    );

    // 同一 msg_id 重放：不重复落盘、不覆盖内容。
    let ok2 = enqueue_company_work_from_filehelper(
        "filehelper/msg 2026-12-16/1",
        "生成今日双域狗粮状态简报",
    );
    assert_eq!(
        ok2,
        CompanyEnqueueOutcome::AlreadyPresent,
        "同 msg_id 重放必须识别为已入队，不得再触发 tick"
    );
    let files_after = std::fs::read_dir(&queue_dir)
        .expect("queue dir after")
        .flatten()
        .count();
    assert_eq!(files_after, 1, "重复入队不得新增文件");

}

/// D-031 队列卫生：已被公司消费的 ws-filehelper 文件必须归档，未消费的绝不移动（防挤占前 20 名额）。
#[test]
fn ingested_filehelper_queue_files_are_archived() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("company-prune");
    let queue_dir = dir.join("auto-queue");
    let runtime_dir = dir.join("runtime");
    std::fs::create_dir_all(&queue_dir).expect("queue dir");
    std::fs::create_dir_all(&runtime_dir).expect("runtime dir");
    let _company = CompanyEnvIsolation::new(&dir);
    std::env::set_var("WESLACK_COMPANY_AUTO_QUEUE_DIR", &queue_dir);
    std::env::set_var("COMPANY_RUNTIME_DIR", &runtime_dir);

    std::fs::write(
        queue_dir.join("ws-filehelper-ingested-1.json"),
        r#"{"dedup_key":"ws-filehelper-ingested-1","objective":"已消费"}"#,
    )
    .expect("ingested file");
    std::fs::write(
        queue_dir.join("ws-filehelper-pending-1.json"),
        r#"{"dedup_key":"ws-filehelper-pending-1","objective":"未消费"}"#,
    )
    .expect("pending file");
    {
        let conn = Connection::open(runtime_dir.join("company_daemon.db")).expect("company db");
        conn.execute_batch(
            "CREATE TABLE work_items (id INTEGER PRIMARY KEY, dedup_key TEXT NOT NULL);
             INSERT INTO work_items(dedup_key) VALUES ('ws-filehelper-ingested-1');",
        )
        .expect("seed work item");
    }

    let moved = prune_ingested_filehelper_queue();
    assert_eq!(moved, 1, "仅已消费文件应被归档");
    assert!(queue_dir
        .join("processed")
        .join("ws-filehelper-ingested-1.json")
        .exists());
    assert!(
        queue_dir.join("ws-filehelper-pending-1.json").exists(),
        "未消费文件必须留在队列等待公司消费"
    );

}

/// D-031 下行同步：awaiting_human 运行成卡、已办结仍待批时重置 Pending、离集卡置 AutoResolved。
#[test]
fn company_pending_sync_reconciles_proactive_items() {
    let dir = temp_dir("company-sync");
    let db = dir.join("weslack.db");
    let now = 1_797_200_000i64;
    let store = HybridStore::open(&db).expect("open store");

    // 先种一张已办结（模拟分身侧点了办妥但裁决未回工厂）与一张仍待批的旧卡。
    let done_run = json!({"run_id":"run_done1","status":"awaiting_human","kind":"dogfood_growth_draft","objective":"生成简报","approval":{"title":"生成简报待批"}});
    let mut done_item = company_run_to_proactive_item(&done_run, now).expect("mapper done");
    done_item.status = ProactiveStatus::Done;
    store.upsert_proactive_item(&done_item, &[]).expect("seed done");

    let stale_run = json!({"run_id":"run_stale1","status":"awaiting_human","kind":"repo_guarded_patch","objective":"旧审批","approval":{"title":"旧审批"}});
    let stale_item = company_run_to_proactive_item(&stale_run, now).expect("mapper stale");
    store.upsert_proactive_item(&stale_item, &[]).expect("seed stale");

    // 当前工厂待批集只剩 run_done1。
    let fresh_item = company_run_to_proactive_item(&done_run, now).expect("mapper fresh");
    // guard: allow reconcile 改为逐卡核实白名单参数（原 allow_auto_resolve 布尔），原断言不变
    // 逐卡核实白名单：仅 stale 卡经 GET 核实为终态/已不存在才消解
    let verified = std::collections::HashSet::from(["company-run:run_stale1".to_string()]);
    let touched =
        reconcile_company_pending_items(&store, &[fresh_item], &verified).expect("reconcile");
    assert!(touched >= 2, "应至少重置 1 张 + 消解 1 张，实际 touched={touched}");

    let items = store
        .list_proactive_items(None, true, 100)
        .expect("list items");
    let by_dedup: std::collections::HashMap<&str, &ProactiveStatus> = items
        .iter()
        .map(|i| (i.dedup_key.as_str(), &i.status))
        .collect();
    assert_eq!(
        by_dedup.get("company-run:run_done1").copied(),
        Some(&ProactiveStatus::Pending),
        "仍待批的已办结卡必须重置回 Pending 等待真裁决"
    );
    assert_eq!(
        by_dedup.get("company-run:run_stale1").copied(),
        Some(&ProactiveStatus::AutoResolved),
        "已离开待批集的旧卡必须置 AutoResolved"
    );

    // 映射器纪律：非待批/无 run_id 不成卡。
    assert!(company_run_to_proactive_item(&json!({"run_id":"r1","status":"running"}), now).is_none());
    assert!(company_run_to_proactive_item(&json!({"status":"awaiting_human"}), now).is_none());
}


/// D-031 隐私与安全边界：私密问答不得入公司队列；公司指令必须先脱敏、写 0600。
#[test]
fn company_bridge_gates_intent_redacts_and_locks_file_mode() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("company-privacy");
    let _company = CompanyEnvIsolation::new(&dir);
    let queue_dir = dir.join("company-queue");

    assert!(!looks_like_company_intent("帮我查下白汶艳发来的个税申报截止时间"));
    assert!(looks_like_company_intent("公司：生成今日双域狗粮简报"));
    assert!(looks_like_company_intent("交给公司 修复发布流程"));
    assert!(!looks_like_company_intent(""));

    let ok = enqueue_company_work_from_filehelper(
        "fh-privacy-1",
        "公司：用 sk-live-ABCDEFGHIJKLMNOPQRSTUVWXYZ012345 调接口，联系人 13800138000",
    );
    assert_eq!(ok, CompanyEnqueueOutcome::Queued);
    let file = queue_dir.join("ws-filehelper-fh-privacy-1.json");
    assert!(file.exists(), "公司意图指令应入队");
    let raw = std::fs::read_to_string(&file).expect("read queue");
    assert!(!raw.contains("ABCDEFGHIJKLMNOPQRSTUVWXYZ012345"), "密钥必须脱敏后入队：{raw}");
    assert!(!raw.contains("13800138000"), "手机号必须脱敏后入队：{raw}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "队列文件权限必须为 0600，实际 {mode:o}");
    }
}

/// D-031 归档后幂等：文件已进 processed/ 时同 msg_id 重放不得再次入队/再次触发 tick。
#[test]
fn archived_queue_file_keeps_enqueue_idempotent() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("company-idempotent");
    let _company = CompanyEnvIsolation::new(&dir);
    let queue_dir = dir.join("company-queue");

    assert_eq!(
        enqueue_company_work_from_filehelper("fh-arch-1", "公司：生成简报"),
        CompanyEnqueueOutcome::Queued
    );
    let file = queue_dir.join("ws-filehelper-fh-arch-1.json");
    let processed = queue_dir.join("processed");
    std::fs::create_dir_all(&processed).expect("processed dir");
    std::fs::rename(&file, processed.join("ws-filehelper-fh-arch-1.json")).expect("archive");

    assert_eq!(
        enqueue_company_work_from_filehelper("fh-arch-1", "公司：生成简报"),
        CompanyEnqueueOutcome::AlreadyPresent,
        "已归档的同 msg_id 重放应返回 AlreadyPresent（不触发 tick）"
    );
    assert!(
        !file.exists(),
        "已归档的同 msg_id 重放不得重新落盘（否则每次重放都会拉起一轮真实 tick）"
    );
}

/// D-031 滑窗安全阀与延后卡：列表疑似截断时不许推断关单；Snoozed 也要能被对账为 AutoResolved。
#[test]
fn company_reconcile_respects_window_and_snoozed() {
    let dir = temp_dir("company-window");
    let db = dir.join("weslack.db");
    let now = 1_797_210_000i64;
    let store = HybridStore::open(&db).expect("open store");
    let run = json!({"run_id":"run_snoozed1","status":"awaiting_human","objective":"待批","approval":{"title":"待批"}});
    let mut item = company_run_to_proactive_item(&run, now).expect("mapper");
    item.status = ProactiveStatus::Snoozed;
    store.upsert_proactive_item(&item, &[]).expect("seed snoozed");

    // 未核实（白名单为空）的离集卡不得被推断关单
    reconcile_company_pending_items(&store, &[], &std::collections::HashSet::new())
        .expect("reconcile unverified");
    let status = store
        .list_proactive_items(None, true, 10)
        .expect("list")
        .into_iter()
        .find(|i| i.dedup_key == "company-run:run_snoozed1")
        .map(|i| i.status)
        .expect("item");
    assert_eq!(status, ProactiveStatus::Snoozed, "饱和窗口不得误置 AutoResolved");

    // 单卡核实后只消解白名单里的卡（不连坐其他卡）
    let snoozed_verified =
        std::collections::HashSet::from(["company-run:run_snoozed1".to_string()]);
    reconcile_company_pending_items(&store, &[], &snoozed_verified).expect("reconcile verified");
    let status = store
        .list_proactive_items(None, true, 10)
        .expect("list")
        .into_iter()
        .find(|i| i.dedup_key == "company-run:run_snoozed1")
        .map(|i| i.status)
        .expect("item");
    assert_eq!(status, ProactiveStatus::AutoResolved);
}

/// D-031 陈旧归档豁免：company-run 卡不得被 7 天归档器误杀（待批真源在工厂）。
#[test]
fn company_cards_are_exempt_from_stale_archiving() {
    let dir = temp_dir("company-stale");
    let db = dir.join("weslack.db");
    let old = 1_796_000_000i64;
    let store = HybridStore::open(&db).expect("open store");
    let run = json!({"run_id":"run_old1","status":"awaiting_human","objective":"旧待批","approval":{"title":"旧待批"}});
    let item = company_run_to_proactive_item(&run, old).expect("mapper");
    store.upsert_proactive_item(&item, &[]).expect("seed old company card");
    let human = ProactiveItem {
        item_id: "pi-human-old".to_string(),
        dedup_key: "human-old".to_string(),
        kind: ProactiveKind::FollowupNudge,
        circle: CircleTier::CustomerDelivery,
        priority: ProactivePriority::P2Digest,
        status: ProactiveStatus::Pending,
        session_id: "wxid_x".to_string(),
        session_title: "旧会话".to_string(),
        title: "旧人类待办".to_string(),
        summary: String::new(),
        evidence_excerpt: String::new(),
        suggested_reply: String::new(),
        matched_materials: Vec::new(),
        subscription_id: None,
        due_at_ts: None,
        remind_at_ts: None,
        notified_at_ts: None,
        created_at_ts: old,
        updated_at_ts: old,
        waiting_on: "owner".to_string(),
    };
    store.upsert_proactive_item(&human, &[]).expect("seed human");

    let changed = store
        .archive_stale_proactive_items(old + 7 * 86400)
        .expect("archive stale");
    assert_eq!(changed, 1, "只应归档人类陈旧项");
    let items = store.list_proactive_items(None, true, 10).expect("list");
    let company_status = items
        .iter()
        .find(|i| i.dedup_key == "company-run:run_old1")
        .map(|i| &i.status)
        .expect("company card");
    assert_eq!(
        company_status,
        &ProactiveStatus::Pending,
        "company-run 待批卡必须豁免陈旧归档"
    );
}

/// D-031 裁决入参防线：空/非法 run_id 与缺令牌一律 Err，绝不返回假成功。
#[test]
fn decide_company_run_rejects_empty_ids_and_missing_token() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("decide-token");
    let _company = CompanyEnvIsolation::new(&dir);
    let empty_runtime = dir.join("company-runtime");
    std::env::set_var("COMPANY_RUNTIME_DIR", &empty_runtime);
    std::env::remove_var("WESLACK_LOCAL_DAEMON_TOKEN");
    assert!(decide_company_run("", true).is_err());
    assert!(decide_company_run("../../etc/passwd", true).is_err());
    assert!(decide_company_run("run_abc123 4", true).is_err());
    let err = decide_company_run("run_abc123", true).expect_err("missing token must error");
    assert!(
        err.to_string().contains("missing_local_daemon_token"),
        "缺令牌必须显式报错，实际：{err}"
    );
}

/// 7. v0.3.1 回归锁：
///    (a) daemon.rs 彻底零 osascript / display notification 调用（通知交由 WeSlack.app 原生 UNUserNotificationCenter）；
///    (b) 会员群/招聘群/爱好者群归入 CommunityRadar 且不产出「约定时间节点提醒」噪声；
///    (c) list_proactive_feed 返回 agent_tasks 且按 notified_at_ts 置顶刚刚触发的微信提醒。
#[test]
fn v031_native_notifications_broadcast_group_filtering_and_proactive_feed_sync() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("v031-native-reminders");
    let _company = CompanyEnvIsolation::new(&dir);
    let db = dir.join("weslack.db");
    let now = 1_797_150_000i64;

    // (a) 源码级静态守门：daemon.rs 绝不再调用 osascript / display notification
    let daemon_src = include_str!("../src/daemon.rs");
    assert!(
        !daemon_src.contains("display notification") && !daemon_src.contains("Command::new(\"osascript\")"),
        "daemon.rs 严禁再走 osascript 脚本编辑器发提醒"
    );

    // (b) 会员/招聘/爱好者广播群必须归类为 CommunityRadar 且不触发虚假约定时间节点提醒
    {
        let mut store = HybridStore::open(&db).expect("open store");
        let noisy_groups = [
            ("grp-vip-1@chatroom", "驿徽堂VIP会员服务群", "今天晚上20:00直播抢购会员福利券"),
            ("grp-job-5@chatroom", "光环加薪季招聘信息群5", "今天 20:00 线上宣讲加薪内推"),
            ("grp-hobby-1@chatroom", "程哥 ai 工大爱好者群", "今晚 20:00 群里分享AI工具"),
        ];
        for (idx, (sid, title, body)) in noisy_groups.iter().enumerate() {
            store
                .upsert_session(sid, title, true, 120, true, false)
                .expect("upsert noisy group");
            store
                .ingest_raw_message(
                    &msg(
                        &format!("noisy-msg-{idx}"),
                        sid,
                        title,
                        &format!("sender-{idx}"),
                        "群管理员",
                        now - 300,
                        "text",
                        body,
                    ),
                    None,
                )
                .expect("ingest noisy");
        }

        // 同时构造 1 条普通旧提醒与 1 条刚触发(notified_at_ts)的真实微信提醒
        let older = ProactiveItem {
            item_id: "pi-older-pending".to_string(),
            dedup_key: "older-pending".to_string(),
            kind: ProactiveKind::ScheduledReminder,
            circle: CircleTier::CustomerDelivery,
            priority: ProactivePriority::P1Important,
            status: ProactiveStatus::Pending,
            session_id: "wxid_client_a".to_string(),
            session_title: "张总".to_string(),
            title: "旧待办提醒".to_string(),
            summary: "旧内容".to_string(),
            evidence_excerpt: "旧摘录".to_string(),
            suggested_reply: String::new(),
            matched_materials: Vec::new(),
            subscription_id: None,
            due_at_ts: None,
            remind_at_ts: Some(now - 7200),
            notified_at_ts: None,
            created_at_ts: now - 7200,
            updated_at_ts: now - 7200,
            waiting_on: "owner".to_string(),
        };
        let just_notified = ProactiveItem {
            item_id: "pi-just-fired".to_string(),
            dedup_key: "just-fired".to_string(),
            kind: ProactiveKind::ScheduledReminder,
            circle: CircleTier::CustomerDelivery,
            priority: ProactivePriority::P1Important,
            status: ProactiveStatus::Notified,
            session_id: "wxid_client_b".to_string(),
            session_title: "吴倩倩".to_string(),
            title: "刚刚触发的微信提醒".to_string(),
            summary: "请确认今天 20:00 会议纪要".to_string(),
            evidence_excerpt: "吴倩倩：今天 20:00 对一下纪要".to_string(),
            suggested_reply: "收到 20点我准时看下".to_string(),
            matched_materials: Vec::new(),
            subscription_id: None,
            due_at_ts: None,
            remind_at_ts: Some(now - 30),
            notified_at_ts: Some(now - 10),
            created_at_ts: now - 10_000,
            updated_at_ts: now - 10,
            waiting_on: "owner".to_string(),
        };
        store.upsert_proactive_item(&older, &[]).expect("upsert older");
        store
            .upsert_proactive_item(&just_notified, &[])
            .expect("upsert just_notified");

        let _report = sanitize_personal_agent_database(&mut store, now).expect("sanitize");
        let sessions = store.list_sessions().expect("list sessions");
        for (sid, title, _) in noisy_groups {
            let sess = sessions
                .iter()
                .find(|s| s.session_id == sid)
                .expect("noisy session exists");
            assert_eq!(
                sess.circle,
                CircleTier::CommunityRadar,
                "{title} 应归类为 CommunityRadar，实际 {:?}",
                sess.circle
            );
            let _emitted =
                evaluate_session_proactive_events(&mut store, sess, now, true).expect("eval");
            let current_items = store
                .list_proactive_items(None, false, 100)
                .expect("list proactive");
            assert!(
                current_items
                    .iter()
                    .filter(|i| i.session_id == sid)
                    .all(|i| i.kind != ProactiveKind::ScheduledReminder),
                "{title} 不应产出约定时间节点提醒：{current_items:?}"
            );
        }
    }

    // (c) list_proactive_feed RPC 返回 agent_tasks 且按 notified_at_ts 将刚触发提醒排在前面
    let feed = weslack_core::rpc::dispatch_rpc(
        &db,
        "list_proactive_feed",
        &json!({ "include_resolved": false }),
    );
    assert_eq!(feed["ok"], json!(true), "list_proactive_feed 应成功：{feed}");
    assert!(
        feed["data"]["agent_tasks"].is_array(),
        "list_proactive_feed 应同步返回 agent_tasks：{feed}"
    );
    let items = feed["data"]["items"].as_array().expect("items array");
    let pos_fired = items
        .iter()
        .position(|x| x["item_id"] == "pi-just-fired")
        .expect("pi-just-fired present");
    let pos_older = items
        .iter()
        .position(|x| x["item_id"] == "pi-older-pending")
        .expect("pi-older-pending present");
    assert!(
        pos_fired < pos_older,
        "刚触发(notified_at_ts)的微信提醒应排在旧提醒前面：{pos_fired} vs {pos_older}"
    );
}


// guard: allow D-031 P2 仅追加云端待批测试用例，未改动既有断言
/// D-031 P2 云端待批映射：合法 wire 成卡，缺字段/超长一律拒绝。
#[test]
fn cloud_approval_wire_maps_to_proactive_item() {
    let now = 1_797_300_000i64;
    let entry = json!({
        "tenant_id": "401159417812226835",
        "shell": "cn",
        "thread_id": "401159417812226835:geo_gap_remediation:demo.example",
        "journey_type": "geo_gap_remediation",
        "entity_id": "demo.example",
        "approval_id": "apr_123",
        "approval_summary": "核准 GEO 修复方案",
    });
    let item = cloud_approval_to_proactive_item(&entry, now).expect("mapper");
    assert_eq!(
        item.dedup_key,
        "cloud-approval:401159417812226835|401159417812226835:geo_gap_remediation:demo.example|apr_123"
    );
    assert!(item.item_id.starts_with("pi-cloud-"));
    assert_eq!(item.session_id, "cloud-runtime");
    assert!(item.title.contains("核准 GEO 修复方案"));
    assert_eq!(item.priority, ProactivePriority::P0Urgent);

    assert!(cloud_approval_to_proactive_item(&json!({"thread_id": "x"}), now).is_none());
    assert!(cloud_approval_to_proactive_item(
        &json!({"tenant_id": "t", "thread_id": "th", "approval_id": ""}),
        now
    )
    .is_none());
}

/// D-031 P2 云端待批快照对账：新卡入列、过期快照不动作、空集消解旧卡。
#[test]
fn cloud_approval_snapshot_reconciles_with_staleness_guard() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("cloud-approvals");
    let _company = CompanyEnvIsolation::new(&dir);
    let runtime_dir = dir.join("company-runtime");
    std::fs::create_dir_all(&runtime_dir).expect("runtime dir");
    let db = dir.join("weslack.db");
    let now = chrono::Utc::now().timestamp();
    let snap = runtime_dir.join("cloud-approvals.json");
    let entry = json!({
        "tenant_id": "401159417812226835",
        "thread_id": "401159417812226835:geo_gap_remediation:demo.example",
        "journey_type": "geo_gap_remediation",
        "entity_id": "demo.example",
        "approval_id": "apr_1",
        "approval_summary": "核准 GEO 修复方案",
    });
    std::fs::write(
        &snap,
        json!({"schema":"cloud-approvals-v1","complete":true,"synced_at": chrono::Utc::now().to_rfc3339(),"items":[entry]}).to_string(),
    )
    .expect("write snapshot");

    let touched = sync_cloud_pending_approvals(&db, now).expect("sync");
    assert!(touched >= 1, "应至少新增 1 张云端待批卡");
    let store = HybridStore::open(&db).expect("open store");
    let items = store.list_proactive_items(None, true, 100).expect("list");
    let card = items
        .iter()
        .find(|i| i.dedup_key.starts_with("cloud-approval:"))
        .expect("cloud card");
    assert_eq!(card.status, ProactiveStatus::Pending);
    let card_id = card.item_id.clone();

    // 刚在分身办妥（updated_at 晚于快照 synced_at）：旧快照不得把卡片复活成 Pending。
    let earlier = (chrono::Utc::now() - chrono::Duration::seconds(30)).to_rfc3339();
    std::fs::write(
        &snap,
        json!({"schema":"cloud-approvals-v1","complete":true,"synced_at": earlier,"items":[entry]}).to_string(),
    )
    .expect("write older fresh snapshot");
    store
        .update_proactive_item_status(&card_id, ProactiveStatus::Done, None)
        .expect("mark done");
    let _ = sync_cloud_pending_approvals(&db, now).expect("sync same snapshot");
    let card = store
        .list_proactive_items(None, true, 100)
        .expect("list")
        .into_iter()
        .find(|i| i.item_id == card_id)
        .expect("card");
    assert_eq!(card.status, ProactiveStatus::Done, "旧快照不得复活刚办妥的云端卡");
    // 复位为 Pending 以继续测后续过期/不完整/空快照分支
    store
        .update_proactive_item_status(&card_id, ProactiveStatus::Pending, None)
        .expect("reset pending");

    // 过期快照（桥停 >180s）不参与对账：不得把待批卡误消解。
    std::fs::write(
        &snap,
        json!({"schema":"cloud-approvals-v1","complete":true,"synced_at":"2020-01-01T00:00:00Z","items":[]}).to_string(),
    )
    .expect("write stale snapshot");
    let _ = sync_cloud_pending_approvals(&db, now).expect("stale sync");
    let card = store
        .list_proactive_items(None, true, 100)
        .expect("list")
        .into_iter()
        .find(|i| i.item_id == card_id)
        .expect("card");
    assert_eq!(card.status, ProactiveStatus::Pending, "过期快照不得消解待批卡");

    // 不完整快照（某壳 DO 异常/列表截断）：绝不把缺席卡误置 AutoResolved。
    std::fs::write(
        &snap,
        json!({"schema":"cloud-approvals-v1","complete":false,"synced_at": chrono::Utc::now().to_rfc3339(),"items":[]}).to_string(),
    )
    .expect("write incomplete snapshot");
    let _ = sync_cloud_pending_approvals(&db, now).expect("sync incomplete empty");
    let card = store
        .list_proactive_items(None, true, 100)
        .expect("list")
        .into_iter()
        .find(|i| i.item_id == card_id)
        .expect("card");
    assert_eq!(card.status, ProactiveStatus::Pending, "不完整快照不得推断关单");

    // 新鲜完整空快照：云端已无待批 → 本地卡 AutoResolved。
    std::fs::write(
        &snap,
        json!({"schema":"cloud-approvals-v1","complete":true,"synced_at": chrono::Utc::now().to_rfc3339(),"items":[]}).to_string(),
    )
    .expect("write fresh empty snapshot");
    let _ = sync_cloud_pending_approvals(&db, now).expect("sync empty");
    let card = store
        .list_proactive_items(None, true, 100)
        .expect("list")
        .into_iter()
        .find(|i| i.item_id == card_id)
        .expect("card");
    assert_eq!(card.status, ProactiveStatus::AutoResolved);
}

/// D-031 P2 云端裁决防线：非法 key / 缺 bridge secret 一律 Err，绝不假成功。
#[test]
fn decide_cloud_approval_rejects_malformed_key_and_missing_secret() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("cloud-decide");
    let _company = CompanyEnvIsolation::new(&dir);
    std::env::remove_var("WESLACK_CLOUD_RUNTIME_URL");
    for bad in [
        "cloud-approval:bad",
        "company-run:run_x",
        "cloud-approval:t|thread|apr",
        "cloud-approval:t|other:geo_gap_remediation:e|apr",
        "cloud-approval:t|t:geo_gap_remediation:e|apr|extra",
        "cloud-approval:t|t:geo_gap_remediation:e bad|apr",
    ] {
        let err = decide_cloud_approval(bad, true).expect_err("malformed key must error");
        assert!(
            err.to_string().contains("invalid_cloud_approval_key"),
            "非法 key 必须先被参数校验拦截（不得读取密钥发请求），实际：{bad} -> {err}"
        );
    }
    let err = decide_cloud_approval("cloud-approval:t|t:geo_gap_remediation:e|apr", true)
        .expect_err("missing secret must error");
    assert!(
        err.to_string().contains("missing_bridge_secret"),
        "缺共享密钥必须显式报错，实际：{err}"
    );
}

// guard: allow D-031 P2 round-2 仅增强/追加云端待批测试断言（快照复活/完整标记/URL/非法 key），既有断言未弱化
/// D-031 P2 URL 防线：只允许官方 Cloud Runtime HTTPS host 或本机回环，其他一律回退默认。
#[test]
fn cloud_runtime_base_url_rejects_spoofed_prefixes() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let prev = std::env::var("WESLACK_CLOUD_RUNTIME_URL").ok();
    std::env::remove_var("WESLACK_CLOUD_RUNTIME_URL");
    assert_eq!(cloud_runtime_base_url(), "https://runtime.pulseagent.io");
    for bad in [
        "http://127.0.0.1.evil.com",
        "http://localhost.evil.com",
        "http://127.0.0.1@evil.com",
        "https://evil.example.com",
        "https://runtime.pulseagent.io.evil.com",
        "https://runtime.pulseagent.io?x=1",
        "https://runtime.pulseagent.io#frag",
    ] {
        std::env::set_var("WESLACK_CLOUD_RUNTIME_URL", bad);
        assert_eq!(
            cloud_runtime_base_url(),
            "https://runtime.pulseagent.io",
            "非法 URL 必须回退默认：{bad}"
        );
    }
    std::env::set_var("WESLACK_CLOUD_RUNTIME_URL", "http://127.0.0.1:18080/");
    assert_eq!(cloud_runtime_base_url(), "http://127.0.0.1:18080");
    std::env::set_var("WESLACK_CLOUD_RUNTIME_URL", "https://runtime.pulseagent.io/");
    assert_eq!(cloud_runtime_base_url(), "https://runtime.pulseagent.io");
    match prev {
        Some(v) => std::env::set_var("WESLACK_CLOUD_RUNTIME_URL", v),
        None => std::env::remove_var("WESLACK_CLOUD_RUNTIME_URL"),
    }
}


// guard: allow D-032 仅追加决策账本同步/裁决测试，既有断言未改动
/// D-032 决策账本消费：pending 非 local_factory 决策成卡；账本终态后本地卡 AutoResolved。
#[test]
fn decision_ledger_pending_items_sync_and_auto_resolve() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("decision-ledger-sync");
    let _company = CompanyEnvIsolation::new(&dir);
    let runtime_dir = dir.join("company-runtime");
    let ledger_dir = runtime_dir.join("local-daemon");
    std::fs::create_dir_all(&ledger_dir).expect("ledger dir");
    let ledger_path = ledger_dir.join("decision_ledger.db");
    let conn = rusqlite::Connection::open(&ledger_path).expect("open ledger");
    conn.execute_batch(
        "CREATE TABLE decisions (
            decision_id TEXT PRIMARY KEY, risk_class TEXT, title TEXT, summary TEXT,
            subject_ref TEXT, artifact_digest TEXT, rollback_plan TEXT,
            created_at_ts INTEGER, updated_at_ts INTEGER, expires_at_ts INTEGER,
            status TEXT, source TEXT
        );",
    )
    .expect("schema");
    conn.execute(
        "INSERT INTO decisions VALUES ('dec_ledger_1','egress','向客户发送方案邮件','客户方案待发',
          'mail:1','sha256:abc','未发送前可撤回',100,100,NULL,'pending','api')",
        [],
    )
    .expect("insert pending");
    conn.execute(
        "INSERT INTO decisions VALUES ('dec_local_1','irreversible','本地工厂审批','由 company-run 视图覆盖',
          'run:r1:approval:a1','sha256:def','回滚',100,100,NULL,'pending','local_factory')",
        [],
    )
    .expect("insert local_factory");
    let now = 1_797_400_000i64;
    conn.execute(
        "INSERT INTO decisions VALUES ('dec_expired_1','egress','已过期待批','过期不应成卡',
          'mail:2','sha256:ghi','回滚',100,100,?1,'pending','api')",
        [now - 10],
    )
    .expect("insert expired pending");
    drop(conn);

    let db = dir.join("weslack.db");
    let touched = sync_decision_ledger(&db, now).expect("sync ledger");
    assert!(touched >= 1, "应至少新增 1 张决策账本卡");
    let store = HybridStore::open(&db).expect("open store");
    let items = store.list_proactive_items(None, true, 100).expect("list");
    let ledger_cards: Vec<_> = items
        .iter()
        .filter(|i| i.dedup_key.starts_with("decision-ledger:"))
        .collect();
    assert_eq!(ledger_cards.len(), 1, "local_factory 由 company-run 覆盖，不重复成卡");
    let card = ledger_cards[0];
    assert_eq!(card.dedup_key, "decision-ledger:dec_ledger_1");
    assert_eq!(card.status, ProactiveStatus::Pending);
    assert_eq!(card.session_id, "decision-ledger");
    // guard: allow 风险摘要由英文枚举改为中文可读文案（FM-079），断言改为校验中文与“外发”语义，非弱化
    assert!(card.title.contains("向客户发送方案邮件"));
    assert!(card.summary.contains("外发"), "风险等级应为中文可读：{}", card.summary);
    assert!(!card.evidence_excerpt.contains("risk="), "不得输出 k=v 机器串：{}", card.evidence_excerpt);
    assert!(card.evidence_excerpt.contains("来自公司决策账本"));
    let card_id = card.item_id.clone();

    // 账本裁决为 approved → 下一轮同步把本地 pending 卡置 AutoResolved。
    {
        let conn = rusqlite::Connection::open(&ledger_path).expect("reopen ledger");
        conn.execute(
            "UPDATE decisions SET status='approved', updated_at_ts=200 WHERE decision_id='dec_ledger_1'",
            [],
        )
        .expect("approve in ledger");
    }
    let _ = sync_decision_ledger(&db, now + 5).expect("sync resolved");
    let card = store
        .list_proactive_items(None, true, 100)
        .expect("list")
        .into_iter()
        .find(|i| i.item_id == card_id)
        .expect("card");
    assert_eq!(card.status, ProactiveStatus::AutoResolved);
}

/// D-032 裁决入参防线：非法 decision_id / 缺本地 daemon 令牌一律 Err，不发假请求。
#[test]
fn decide_ledger_decision_rejects_bad_id_and_missing_token() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("decide-ledger");
    let _company = CompanyEnvIsolation::new(&dir);
    for bad in ["", "../etc/passwd", "dec id", "dec/slash"] {
        let err = decide_ledger_decision(bad, true).expect_err("bad id must error");
        assert!(
            err.to_string().contains("invalid_decision_id"),
            "非法 id 必须先被参数校验拦截：{bad} -> {err}"
        );
    }
    std::env::remove_var("WESLACK_LOCAL_DAEMON_TOKEN");
    let empty_runtime = dir.join("empty-runtime");
    std::fs::create_dir_all(&empty_runtime).expect("empty runtime");
    std::env::set_var("COMPANY_RUNTIME_DIR", &empty_runtime);
    let err = decide_ledger_decision("dec_abc123", true).expect_err("missing token must error");
    assert!(
        err.to_string().contains("missing_local_daemon_token"),
        "缺令牌必须显式报错，实际：{err}"
    );
}
