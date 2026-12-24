//! D-043 性能预算回归门禁：在 5,000 消息 / 200 会话 / 200 频道 / 200 记忆合成库上验证
//! 核心热路径 p95 延迟预算、缓存列一致性与删库重建安全。

use rusqlite::params;
use serde_json::json;
use std::path::Path;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use weslack_core::ops_engine::compute_unified_counters;
use weslack_core::rpc::dispatch_rpc;
use weslack_core::storage::{compute_local_embedding, segment_for_fts, HybridStore};

struct TempDbGuard {
    dir: std::path::PathBuf,
    db_path: std::path::PathBuf,
}

impl TempDbGuard {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "weslack-perf100x-{tag}-{}-{nanos}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let db_path = dir.join("weslack.db");
        Self { dir, db_path }
    }
}

impl Drop for TempDbGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn encode_f32_le(vec: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(vec.len() * 4);
    for v in vec {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn p95_ms(mut samples: Vec<f64>) -> f64 {
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let idx = ((samples.len() as f64) * 0.95).ceil() as usize;
    samples[idx.saturating_sub(1).min(samples.len() - 1)]
}

fn measure_p95_ms<F: FnMut()>(warmup: usize, iters: usize, mut f: F) -> f64 {
    for _ in 0..warmup {
        f();
    }
    let mut samples = Vec::with_capacity(iters);
    for _ in 0..iters {
        let t0 = Instant::now();
        f();
        samples.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    p95_ms(samples)
}

fn seed_synthetic_corpus(db_path: &Path) {
    let store = HybridStore::open(db_path).expect("open synthetic db");
    let dim = store.locked_embedding_dim().expect("embedding dim");
    let now_ts = chrono::Utc::now().timestamp();
    let sample_emb = encode_f32_le(&compute_local_embedding("常规项目进度同步与排产确认", dim));
    let needle_text = "李陆洋确认宁波港不锈钢铰链含税报价单周三截关交付";
    let needle_seg = segment_for_fts(&format!("客户交付群-0 李陆洋 {needle_text}"));
    let needle_emb = encode_f32_le(&compute_local_embedding(needle_text, dim));
    let blocked_text = "机密测试关键词绝不能被检索出来李陆洋报价";
    let blocked_seg = segment_for_fts(&format!("黑名单会话 李陆洋 {blocked_text}"));
    let blocked_emb = encode_f32_le(&compute_local_embedding(blocked_text, dim));

    // Reuse a dedicated Connection transaction for fast fixture loading (triggers maintain message_count).
    let conn = store.raw_conn();
    conn.execute_batch("BEGIN IMMEDIATE;").expect("begin tx");

    for i in 0..200 {
        let sid = format!("sess-{i:03}");
        let title = format!("客户交付群-{i}");
        conn.execute(
            "INSERT INTO sessions(session_id, title, is_group, participant_count, whitelisted, blacklisted, last_message_preview, last_active_ts, circle)
             VALUES (?1, ?2, 1, 12, 1, 0, '进度同步中', ?3, 'customer_delivery')",
            params![sid, title, now_ts - (i as i64) * 60],
        )
        .expect("insert session");

        let cid = format!("ch-synth-{i:03}");
        conn.execute(
            "INSERT INTO virtual_channels(channel_id, slug, display_name, kind, circle, primary_domain, summary_snapshot, pinned, archived, unread_span_count, last_active_ts, created_at, updated_at)
             VALUES (?1, ?2, ?3, 'customer_deal', 'customer_delivery', ?4, '客户跟进频道摘要', 0, 0, 0, ?5, ?5, ?5)",
            params![cid, format!("synth-{i:03}"), format!("客户频道-{i}"), format!("client{i}.example.com"), now_ts - (i as i64) * 120],
        )
        .expect("insert channel");

        conn.execute(
            "INSERT INTO memory_profiles(memory_id, kind, title, subtitle, circle, summary, key_facts_json, commitments_json, preferences_json, linked_session_ids_json, pinned, manual_notes, source_count, updated_ts)
             VALUES (?1, ?2, ?3, '客户交付联系人', 'customer_delivery', '近期确认报价与排期', '[\"报价确认 ¥25,000\"]', '[]', '[]', ?4, ?5, '', 5, ?6)",
            params![
                format!("mem-synth-{i:03}"),
                if i % 2 == 0 { "person" } else { "matter" },
                format!("联系人-{i}"),
                format!("[\"{sid}\"]"),
                if i < 5 { 1 } else { 0 },
                now_ts - (i as i64) * 90
            ],
        )
        .expect("insert memory");

        let status = match i % 3 {
            0 => "pending",
            1 => "notified",
            _ => "snoozed",
        };
        let prio = if i % 10 == 0 { "p0_urgent" } else { "p1_important" };
        conn.execute(
            "INSERT INTO proactive_items(item_id, dedup_key, kind, circle, priority, status, session_id, session_title, title, summary, evidence_excerpt, suggested_reply, matched_asset_ids_json, created_at_ts, updated_at_ts, waiting_on)
             VALUES (?1, ?2, 'order_or_service', 'customer_delivery', ?3, ?4, ?5, ?6, ?7, '待确认交付节点', '证据摘要', '好的 马上处理', '[]', ?8, ?8, 'owner')",
            params![
                format!("pi-synth-{i:03}"),
                format!("dedup-synth-{i:03}"),
                prio,
                status,
                sid,
                title,
                format!("跟进事项-{i}"),
                now_ts - (i as i64) * 60
            ],
        )
        .expect("insert proactive");

        conn.execute(
            "INSERT INTO agent_tasks(task_id, created_ts, updated_ts, source_session_id, source_session_title, source_message_ids_json, title, trigger_text, status, plan, result, agent_id)
             VALUES (?1, ?2, ?2, ?3, ?4, '[]', ?5, '需要核对报价', ?6, '', '', 'claude')",
            params![
                format!("task-synth-{i:03}"),
                now_ts - (i as i64) * 60,
                sid,
                title,
                format!("分身任务-{i}"),
                if i % 4 == 0 { "needs_confirmation" } else { "proposed" }
            ],
        )
        .expect("insert agent task");
    }

    // Add 1 blacklisted session to assert whitelist isolation in hybrid_search.
    conn.execute(
        "INSERT INTO sessions(session_id, title, is_group, participant_count, whitelisted, blacklisted, last_message_preview, last_active_ts, circle)
         VALUES ('sess-blocked', '黑名单会话', 1, 5, 0, 1, 'blocked', ?1, 'community_radar')",
        params![now_ts],
    )
    .expect("insert blocked session");

    let common_seg = segment_for_fts("客户交付群 业务员 常规项目进度同步与排产确认");
    for idx in 0..5000usize {
        let sess_idx = idx % 200;
        let sid = format!("sess-{sess_idx:03}");
        let stitle = format!("客户交付群-{sess_idx}");
        let msg_id = format!("msg-{idx:05}");
        let ts = now_ts - ((5000 - idx) as i64) * 10;
        let (text, seg, emb) = if idx == 2500 {
            (needle_text.to_string(), needle_seg.clone(), &needle_emb)
        } else {
            (
                format!("第 {idx} 批常规项目进度同步与排产确认"),
                common_seg.clone(),
                &sample_emb,
            )
        };
        conn.execute(
            "INSERT INTO messages(message_id, session_id, session_title, sender_id, sender_name, timestamp, msg_type, display_text, segmented_terms, degradation, source_channel, embedding_blob)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'text', ?7, ?8, 'none', 'bench', ?9)",
            params![
                msg_id,
                sid,
                stitle,
                format!("u-{}", idx % 20),
                format!("业务员{}", idx % 20),
                ts,
                text,
                seg,
                emb
            ],
        )
        .expect("insert message");
        let rowid = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO messages_fts(rowid, segmented_terms, display_text, sender_name, session_title)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![rowid, seg, text, format!("业务员{}", idx % 20), stitle],
        )
        .expect("insert fts");

        // Link 1 span per channel (2 messages each) for select/list channel coverage.
        if idx < 400 && idx % 2 == 0 {
            let ch_idx = idx / 2;
            let span_id = format!("sp-synth-{ch_idx:03}");
            let cid = format!("ch-synth-{ch_idx:03}");
            let m2 = format!("msg-{:05}", idx + 1);
            conn.execute(
                "INSERT INTO message_spans(span_id, channel_id, session_id, session_title, visibility_lane, start_ts, end_ts, message_ids_json, message_count, topic_headline, extracted_domains_json, extracted_people_json, extracted_files_json, has_call_boundary, confidence, bind_reason, candidate_channels_json, manually_locked, updated_at)
                 VALUES (?1, ?2, ?3, ?4, 'customer_facing', ?5, ?6, ?7, 2, '报价沟通', '[]', '[]', '[]', 0, 0.9, 'domain', '[]', 0, ?6)",
                params![
                    span_id,
                    cid,
                    format!("sess-{ch_idx:03}"),
                    format!("客户交付群-{ch_idx}"),
                    ts,
                    ts + 10,
                    format!("[\"{msg_id}\",\"{m2}\"]")
                ],
            )
            .expect("insert span");
            for mid in [&msg_id, &m2] {
                conn.execute(
                    "INSERT INTO span_messages(message_id, span_id, channel_id, session_id, timestamp)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![mid, span_id, cid, format!("sess-{ch_idx:03}"), ts],
                )
                .expect("insert span_message");
            }
        }
    }

    // Blocked message (must never surface in hybrid_search).
    conn.execute(
        "INSERT INTO messages(message_id, session_id, session_title, sender_id, sender_name, timestamp, msg_type, display_text, segmented_terms, degradation, source_channel, embedding_blob)
         VALUES ('msg-blocked-1', 'sess-blocked', '黑名单会话', 'u-blk', '黑名单', ?1, 'text', ?2, ?3, 'none', 'bench', ?4)",
        params![now_ts, blocked_text, blocked_seg, blocked_emb],
    )
    .expect("insert blocked msg");
    let blk_rowid = conn.last_insert_rowid();
    conn.execute(
        "INSERT INTO messages_fts(rowid, segmented_terms, display_text, sender_name, session_title)
         VALUES (?1, ?2, ?3, '黑名单', '黑名单会话')",
        params![blk_rowid, blocked_seg, blocked_text],
    )
    .expect("insert blocked fts");

    conn.execute_batch("COMMIT;").expect("commit tx");
    // Avoid auto-hygiene modifying synthetic DB during bootstrap.
    store
        .engine_set("pa_hygiene_v2_done", "1")
        .expect("set hygiene flag");
    drop(store);
}

#[test]
fn perf_100x_budgets_and_cache_correctness() {
    let guard = TempDbGuard::new("budget");
    seed_synthetic_corpus(&guard.db_path);

    let store = HybridStore::open_pooled(&guard.db_path).expect("open pooled");

    // 1. Verify cached sessions.message_count matches actual SQL COUNT(*).
    let actual_wl: usize = store
        .raw_conn()
        .query_row(
            "SELECT COUNT(*) FROM messages m INNER JOIN sessions s ON s.session_id = m.session_id WHERE s.whitelisted = 1 AND s.blacklisted = 0",
            [],
            |r| r.get::<_, i64>(0),
        )
        .expect("count wl") as usize;
    assert_eq!(actual_wl, 5000);
    assert_eq!(store.total_whitelisted_messages().expect("cached total"), 5000);

    // 2. Verify hybrid_search accuracy and whitelist isolation.
    let hit = store
        .hybrid_search("李陆洋宁波港不锈钢铰链报价单", None, 10)
        .expect("hybrid_search");
    assert_eq!(
        hit.hits.first().map(|h| h.message.message_id.as_str()),
        Some("msg-02500"),
        "expected exact needle msg-02500 at rank 1"
    );
    assert!(
        hit.hits.iter().all(|h| h.message.session_id != "sess-blocked"),
        "blacklisted session leaked into hybrid_search"
    );
    drop(store);

    // 3. Measure p95 latency budgets over hot runs.
    let bootstrap_p95 = measure_p95_ms(2, 12, || {
        let out = dispatch_rpc(&guard.db_path, "bootstrap", &json!({ "auto_seed": false }));
        assert_eq!(out["ok"], json!(true));
    });

    let list_sessions_p95 = measure_p95_ms(2, 20, || {
        let s = HybridStore::open_pooled(&guard.db_path).expect("pooled");
        let rows = s.list_sessions().expect("list_sessions");
        assert_eq!(rows.len(), 201);
    });

    let list_channels_p95 = measure_p95_ms(2, 20, || {
        let out = dispatch_rpc(&guard.db_path, "list_channels", &json!({}));
        assert_eq!(out["ok"], json!(true));
        assert!(out["data"]["channels"].as_array().unwrap().len() >= 200);
    });

    let hybrid_search_p95 = measure_p95_ms(2, 20, || {
        let out = dispatch_rpc(
            &guard.db_path,
            "hybrid_search",
            &json!({ "query": "李陆洋报价交付", "top_k": 10 }),
        );
        assert_eq!(out["ok"], json!(true));
    });

    let unified_counters_p95 = measure_p95_ms(2, 20, || {
        let s = HybridStore::open_pooled(&guard.db_path).expect("pooled");
        let c = compute_unified_counters(s.raw_conn(), chrono::Utc::now().timestamp(), true)
            .expect("unified_counters");
        assert_eq!(c.proactive_actionable, 200);
    });

    let proactive_feed_p95 = measure_p95_ms(2, 20, || {
        let out = dispatch_rpc(
            &guard.db_path,
            "list_proactive_feed",
            &json!({ "limit": 60 }),
        );
        assert_eq!(out["ok"], json!(true));
    });

    eprintln!(
        "[perf_100x_budget] p95 ms => bootstrap={bootstrap_p95:.2} list_sessions={list_sessions_p95:.2} list_channels={list_channels_p95:.2} hybrid_search={hybrid_search_p95:.2} unified_counters={unified_counters_p95:.2} list_proactive_feed={proactive_feed_p95:.2}"
    );

    assert!(
        bootstrap_p95 < 80.0,
        "bootstrap p95 {bootstrap_p95:.2}ms exceeded 80ms budget"
    );
    assert!(
        list_sessions_p95 < 5.0,
        "list_sessions p95 {list_sessions_p95:.2}ms exceeded 5ms budget"
    );
    assert!(
        list_channels_p95 < 10.0,
        "list_channels p95 {list_channels_p95:.2}ms exceeded 10ms budget"
    );
    assert!(
        hybrid_search_p95 < 15.0,
        "hybrid_search p95 {hybrid_search_p95:.2}ms exceeded 15ms budget"
    );
    assert!(
        unified_counters_p95 < 5.0,
        "unified_counters p95 {unified_counters_p95:.2}ms exceeded 5ms budget"
    );
    assert!(
        proactive_feed_p95 < 5.0,
        "list_proactive_feed p95 {proactive_feed_p95:.2}ms exceeded 5ms budget"
    );

    // 4. Verify DELETE trigger decrements sessions.message_count & invalidates vector cache.
    {
        let s = HybridStore::open_pooled(&guard.db_path).expect("pooled");
        s.raw_conn()
            .execute("DELETE FROM messages WHERE message_id = 'msg-02500'", [])
            .expect("delete needle");
        assert_eq!(s.total_whitelisted_messages().expect("after delete"), 4999);
        let after = s
            .hybrid_search("李陆洋宁波港不锈钢铰链报价单", None, 5)
            .expect("search after delete");
        assert!(
            after.hits.iter().all(|h| h.message.message_id != "msg-02500"),
            "deleted message lingered in cached vector matrix"
        );
    }

    // 5. Verify deleting & recreating DB at the EXACT same path re-initializes schema cleanly.
    let recreate_guard = TempDbGuard::new("recreate");
    {
        let s1 = HybridStore::open_pooled(&recreate_guard.db_path).expect("open 1");
        s1.upsert_session("s1", "First", false, 2, true, false)
            .expect("seed s1");
    }
    let _ = std::fs::remove_file(&recreate_guard.db_path);
    let _ = std::fs::remove_file(recreate_guard.db_path.with_extension("db-wal"));
    let _ = std::fs::remove_file(recreate_guard.db_path.with_extension("db-shm"));
    {
        let s2 = HybridStore::open_pooled(&recreate_guard.db_path).expect("reopen fresh");
        let rows = s2.list_sessions().expect("list fresh");
        assert!(rows.is_empty(), "stale pooled conn reused after file delete");
    }
}
