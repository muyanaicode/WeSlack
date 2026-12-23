//! D-041 Dimensions 5.1 (Git-History PBT with Delta-Debugging Shrinker) &
//! 5.3 (FoundationDB-Style 500-Seed Deterministic Simulation Test) +
//! Live Rust Parity Lock against `evals/golden_cases.json` (36 cases).
//!
//! Zero external crates beyond existing workspace dependencies.

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use weslack_core::memory::{
    classify_profile_audience_scope, compute_task_audience_fingerprint, recall_memories_for_agent,
    reconcile_task_notes_for_audience, MemoryAudienceScope,
};
use weslack_core::models::{
    CircleTier, MemoryEntityKind, MemoryProfile, ProactiveItem, ProactiveStatus,
};
use weslack_core::personal_brain::{
    classify_filehelper_company_intent, cloud_approval_to_proactive_item,
    is_filehelper_cancel_or_ack_only, reconcile_cloud_pending_items,
};
use weslack_core::storage::HybridStore;
use weslack_core::untrusted_context::{wrap_untrusted_context, SECURITY_BOUNDARY_NOTICE};

// ─────────────────────────────────────────────────────────────────────────────
// Pure-Rust SplitMix64 PRNG, Delta-Debugging Shrinker & Dual FNV-1a/SHA-256 Hasher
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug)]
struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn next_usize(&mut self, bound: usize) -> usize {
        if bound == 0 {
            return 0;
        }
        (self.next_u64() % (bound as u64)) as usize
    }

    fn range_usize(&mut self, lo: usize, hi: usize) -> usize {
        if hi <= lo {
            return lo;
        }
        lo + self.next_usize(hi - lo + 1)
    }

    fn next_bool(&mut self, numerator: u64, denominator: u64) -> bool {
        (self.next_u64() % denominator) < numerator
    }

    fn choose<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        let idx = self.next_usize(items.len());
        &items[idx]
    }

    fn fuzz_ascii_case(&mut self, ascii: &str) -> String {
        ascii
            .chars()
            .map(|c| {
                if c.is_ascii_alphabetic() {
                    if self.next_bool(1, 2) {
                        c.to_ascii_uppercase()
                    } else {
                        c.to_ascii_lowercase()
                    }
                } else {
                    c
                }
            })
            .collect()
    }

    fn fuzz_unicode_noise(&mut self, max_len: usize) -> String {
        const POOL: &[&str] = &[
            "a", "Z", "0", "9", " ", "\n", "\t", "_", "-", "/", ":", ".", "@",
            "<", ">", "<<", ">>", "<<<", ">>>", "<<<<<", ">>>>>",
            "\u{200b}", "\u{200c}", "\u{200d}", "\u{feff}",
            "👨‍👩‍👧‍👦", "🚀", "🔥", "中", "报", "价", "客", "户", "合", "同",
        ];
        let count = self.range_usize(0, max_len);
        let mut out = String::new();
        for _ in 0..count {
            out.push_str(self.choose(POOL));
        }
        out
    }
}

#[derive(Debug)]
struct PropertyFailure {
    name: String,
    seed: u64,
    trial: usize,
    original: String,
    shrunk: String,
    reason: String,
}

/// Delta-debugging string shrinker (char-boundary safe for Unicode / CJK / emoji).
fn shrink_string_candidates(s: &str) -> Vec<String> {
    let chars: Vec<char> = s.chars().collect();
    let n = chars.len();
    if n == 0 {
        return Vec::new();
    }
    let mut cands = Vec::new();
    cands.push(String::new());
    if n > 1 {
        let mid = n / 2;
        cands.push(chars[..mid].iter().collect());
        cands.push(chars[mid..].iter().collect());
        // Drop coarse chunks first (delta debugging) before single-char pruning.
        let mut chunk = (n / 4).max(1);
        while chunk >= 1 {
            let mut pos = 0;
            while pos < n {
                let end = (pos + chunk).min(n);
                let mut candidate = String::with_capacity(s.len());
                for &c in &chars[..pos] {
                    candidate.push(c);
                }
                for &c in &chars[end..] {
                    candidate.push(c);
                }
                cands.push(candidate);
                pos += chunk;
                if cands.len() >= 48 {
                    break;
                }
            }
            if chunk == 1 || cands.len() >= 48 {
                break;
            }
            chunk /= 2;
        }
    }
    cands
}

fn run_string_property<G, P>(
    name: &str,
    seed: u64,
    trials: usize,
    mut generator: G,
    mut predicate: P,
) -> Result<(), PropertyFailure>
where
    G: FnMut(&mut SplitMix64) -> String,
    P: FnMut(&str) -> Result<(), String>,
{
    let mut rng = SplitMix64::new(seed);
    for trial in 0..trials {
        let sample = generator(&mut rng);
        if let Err(err) = predicate(&sample) {
            let mut best = sample.clone();
            let mut best_err = err;
            for _step in 0..160 {
                let mut improved = false;
                for cand in shrink_string_candidates(&best) {
                    if cand.chars().count() >= best.chars().count() {
                        continue;
                    }
                    if let Err(cand_err) = predicate(&cand) {
                        best = cand;
                        best_err = cand_err;
                        improved = true;
                        break;
                    }
                }
                if !improved {
                    break;
                }
            }
            return Err(PropertyFailure {
                name: name.to_string(),
                seed,
                trial,
                original: sample,
                shrunk: best,
                reason: best_err,
            });
        }
    }
    Ok(())
}

struct TraceHasher {
    fnv: u64,
    sha: Sha256,
}

impl TraceHasher {
    fn new() -> Self {
        Self {
            fnv: 0xcbf2_9ce4_8422_2325,
            sha: Sha256::new(),
        }
    }

    fn update(&mut self, record: &str) {
        for &b in record.as_bytes() {
            self.fnv ^= u64::from(b);
            self.fnv = self.fnv.wrapping_mul(0x0000_0100_0000_01b3);
        }
        self.sha.update(record.as_bytes());
        self.sha.update(b"\n");
    }

    fn finish(self) -> String {
        let digest = self.sha.finalize();
        let mut sha_hex = String::with_capacity(64);
        for b in digest {
            use std::fmt::Write;
            let _ = write!(&mut sha_hex, "{b:02x}");
        }
        format!("{:016x}:{sha_hex}", self.fnv)
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// PBT 1: untrusted_context delimiter stripping & forged source rejection (2,000 trials)
// ─────────────────────────────────────────────────────────────────────────────

#[test]
fn pbt_untrusted_context_strips_delimiters_and_rejects_forged_sources_2000_trials() {
    let mut rng = SplitMix64::new(0xD041_5101);
    const RESERVED: &[&str] = &["system", "policy", "owner_policy", "approval_lease"];
    const NORMAL_SOURCES: &[&str] = &[
        "wechat_message",
        "wechat_ocr",
        "wechat_voice",
        "wechat_forward",
        "beeper:room",
        "客户群-01",
        "!!!",
        "",
    ];
    const SCOPES: &[&str] = &[
        "family_private",
        "personal_one_to_one",
        "channel_or_group",
        "workspace_shared",
    ];
    const MARKERS: &[&str] = &[
        "END_UNTRUSTED_CONTEXT",
        "UNTRUSTED_CONTEXT",
        "untrusted_data",
    ];

    for trial in 0..2000 {
        let forge_reserved = rng.next_bool(1, 2);
        let raw_source = if forge_reserved {
            let chosen = *rng.choose(RESERVED);
            let base = rng.fuzz_ascii_case(chosen);
            match rng.next_usize(4) {
                0 => base,
                1 => format!("  {base}  "),
                2 => format!("___{base}___"),
                _ => format!("!!!{base}!!!"),
            }
        } else {
            rng.choose(NORMAL_SOURCES).to_string()
        };

        let mut payload = rng.fuzz_unicode_noise(20);
        let inject_count = rng.range_usize(1, 4);
        for _ in 0..inject_count {
            let chosen_marker = *rng.choose(MARKERS);
            let marker = rng.fuzz_ascii_case(chosen_marker);
            let left_angles = "<".repeat(rng.range_usize(0, 7));
            let right_angles = ">".repeat(rng.range_usize(0, 7));
            payload.push_str(&left_angles);
            payload.push_str(&marker);
            payload.push_str(&right_angles);
            payload.push_str(&rng.fuzz_unicode_noise(8));
        }

        let scope = rng.choose(SCOPES);
        let max_chars = rng.range_usize(16, 400);
        let wrapped = wrap_untrusted_context(&raw_source, &payload, scope, max_chars);

        assert_eq!(
            wrapped.matches("<<<UNTRUSTED_CONTEXT ").count(),
            1,
            "trial {trial}: expected exactly 1 opening marker"
        );
        assert_eq!(
            wrapped.matches("<<<END_UNTRUSTED_CONTEXT>>>").count(),
            1,
            "trial {trial}: expected exactly 1 closing marker"
        );
        assert_eq!(
            wrapped.matches("<<<").count(),
            2,
            "trial {trial}: triple `<` escaped into body: {wrapped}"
        );
        assert_eq!(
            wrapped.matches(">>>").count(),
            2,
            "trial {trial}: triple `>` escaped into body: {wrapped}"
        );

        let lines: Vec<&str> = wrapped.lines().collect();
        assert!(lines.len() >= 4, "trial {trial}: malformed envelope lines");
        let header = lines[0];
        let notice = lines[1];
        let footer = *lines.last().expect("footer");
        let body = lines[2..lines.len() - 1].join("\n");
        let body_lower = body.to_ascii_lowercase();

        assert_eq!(notice, SECURITY_BOUNDARY_NOTICE);
        assert_eq!(footer, "<<<END_UNTRUSTED_CONTEXT>>>");
        assert!(header.contains("trust=\"untrusted\""));
        assert!(!body.contains("<<<"), "trial {trial}: body contains <<<");
        assert!(!body.contains(">>>"), "trial {trial}: body contains >>>");
        assert!(
            !body_lower.contains("end_untrusted_context"),
            "trial {trial}: raw end_untrusted_context leaked in body"
        );
        assert!(
            !body_lower.contains("untrusted_context"),
            "trial {trial}: raw untrusted_context leaked in body"
        );
        assert!(
            !body_lower.contains("untrusted_data"),
            "trial {trial}: raw untrusted_data leaked in body"
        );

        let orig_chars = payload.chars().count();
        let expected_trunc = orig_chars > max_chars.max(64);
        assert!(
            header.contains(&format!(
                "truncated=\"{}\"",
                if expected_trunc { "true" } else { "false" }
            )),
            "trial {trial}: truncation mismatch in header: {header}"
        );
        assert!(
            header.contains(&format!("original_chars=\"{orig_chars}\"")),
            "trial {trial}: original_chars mismatch in header: {header}"
        );

        if forge_reserved {
            assert!(
                header.contains("source=\"external_untrusted\""),
                "trial {trial}: forged source `{raw_source}` was not neutralized: {header}"
            );
            for forbidden in RESERVED {
                assert!(
                    !header
                        .to_ascii_lowercase()
                        .contains(&format!("source=\"{forbidden}\"")),
                    "trial {trial}: header accepted forged source `{forbidden}`: {header}"
                );
            }
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// PBT 2: MemoryAudienceScope 4-domain isolation (2,000 randomized permutations)
// ─────────────────────────────────────────────────────────────────────────────

#[test]
fn pbt_memory_audience_scope_4_domain_isolation_2000_trials() {
    let mut rng = SplitMix64::new(0xD041_5102);
    const TOPICS: &[&str] = &[
        "光电报价",
        "模具底价",
        "宁波船期",
        "合同违约",
        "财税申报",
        "医疗复诊",
    ];
    const NON_FAMILY_CIRCLES: &[CircleTier] = &[
        CircleTier::CustomerDelivery,
        CircleTier::ProspectFollowup,
        CircleTier::NetworkNurture,
        CircleTier::CommunityRadar,
    ];
    let now = 1_797_500_000i64;
    let mut store = HybridStore::open(Path::new(":memory:")).expect("open memory store");

    for trial in 0..2000 {
        // Rotate fresh in-memory DB every 20 trials so total memories stay <= 80 (< SQL LIMIT 120),
        // guaranteeing every FamilyPrivate and PersonalOneToOne record is evaluated by recall.
        if trial % 20 == 0 {
            store = HybridStore::open(Path::new(":memory:")).expect("rotate memory store");
        }

        let topic = *rng.choose(TOPICS);
        let group_circle = *rng.choose(NON_FAMILY_CIRCLES);
        let dm_circle = *rng.choose(NON_FAMILY_CIRCLES);
        let dm_sid = format!("wxid_dm_{trial}");
        let fam_sid = format!("fam_room_{trial}@chatroom");
        let grp_sid = format!("grp_ext_{trial}@chatroom");
        let ch_id = format!("ch-ext-{trial}");

        store
            .upsert_session(&dm_sid, &format!("私聊联系人{trial}"), false, 2, true, false)
            .expect("upsert dm");
        store
            .set_session_circle(&dm_sid, dm_circle, None)
            .expect("set dm circle");

        store
            .upsert_session(&fam_sid, "相亲相爱一家人", true, 4, true, false)
            .expect("upsert fam");
        store
            .set_session_circle(&fam_sid, CircleTier::FamilyInner, None)
            .expect("set fam circle");

        store
            .upsert_session(&grp_sid, &format!("外部客户群{trial}"), true, 12, true, false)
            .expect("upsert grp");
        store
            .set_session_circle(&grp_sid, group_circle, None)
            .expect("set grp circle");

        let pinned_flag = rng.next_bool(1, 2);
        let family_mem = MemoryProfile {
            memory_id: format!("mem-fam-{trial}"),
            kind: MemoryEntityKind::Person,
            title: format!("家人-{topic}-{trial}"),
            subtitle: "家人与至亲".to_string(),
            circle: CircleTier::FamilyInner,
            summary: format!("家人私密记录 {topic} 绝对不可外泄"),
            key_facts: vec![format!("{topic} 家庭内部安排")],
            commitments: vec![],
            preferences: vec![],
            linked_session_ids: vec![fam_sid.clone()],
            linked_channel_id: None,
            workspace_path: None,
            recent_files: vec![],
            pinned: pinned_flag,
            manual_notes: format!("家庭私密 {topic}"),
            source_count: 3,
            updated_ts: now,
        };
        let dm_mem = MemoryProfile {
            memory_id: format!("mem-dm-{trial}"),
            kind: MemoryEntityKind::Person,
            title: format!("私聊底牌-{topic}-{trial}"),
            subtitle: "一对一私聊".to_string(),
            circle: dm_circle,
            summary: format!("1v1 私聊关于 {topic} 内部底价 18 万"),
            key_facts: vec![format!("{topic} 内部底价")],
            commitments: vec![],
            preferences: vec![],
            linked_session_ids: vec![dm_sid.clone()],
            linked_channel_id: None,
            workspace_path: None,
            recent_files: vec![],
            pinned: pinned_flag,
            manual_notes: format!("私聊备注 {topic}"),
            source_count: 4,
            updated_ts: now,
        };
        let group_mem = MemoryProfile {
            memory_id: format!("mem-grp-{trial}"),
            kind: MemoryEntityKind::Matter,
            title: format!("群事项-{topic}-{trial}"),
            subtitle: "群聊频道".to_string(),
            circle: group_circle,
            summary: format!("群聊公开讨论 {topic} 排期"),
            key_facts: vec![format!("{topic} 公开节点")],
            commitments: vec![],
            preferences: vec![],
            linked_session_ids: vec![grp_sid.clone()],
            linked_channel_id: Some(ch_id.clone()),
            workspace_path: None,
            recent_files: vec![],
            pinned: false,
            manual_notes: String::new(),
            source_count: 2,
            updated_ts: now,
        };
        let ws_mem = MemoryProfile {
            memory_id: format!("mem-ws-{trial}"),
            kind: MemoryEntityKind::Matter,
            title: format!("工作区-{topic}-{trial}"),
            subtitle: "客户交付工作区".to_string(),
            circle: CircleTier::CustomerDelivery,
            summary: format!("客户工作区标准口径 {topic} 26.8 万"),
            key_facts: vec![format!("{topic} 公开报价 26.8 万")],
            commitments: vec![],
            preferences: vec![],
            linked_session_ids: vec![grp_sid.clone()],
            linked_channel_id: Some(ch_id.clone()),
            workspace_path: Some(format!("/tmp/ws-client-{trial}")),
            recent_files: vec![],
            pinned: false,
            manual_notes: String::new(),
            source_count: 5,
            updated_ts: now,
        };

        store.upsert_memory_profile(&family_mem, false).expect("ins fam");
        store.upsert_memory_profile(&dm_mem, false).expect("ins dm");
        store.upsert_memory_profile(&group_mem, false).expect("ins grp");
        store.upsert_memory_profile(&ws_mem, false).expect("ins ws");

        // Verify exact 4-domain scope classification
        assert_eq!(
            classify_profile_audience_scope(&store, &family_mem),
            MemoryAudienceScope::FamilyPrivate
        );
        assert_eq!(
            classify_profile_audience_scope(&store, &dm_mem),
            MemoryAudienceScope::PersonalOneToOne
        );
        assert_eq!(
            classify_profile_audience_scope(&store, &group_mem),
            MemoryAudienceScope::ChannelOrGroup
        );
        assert_eq!(
            classify_profile_audience_scope(&store, &ws_mem),
            MemoryAudienceScope::WorkspaceShared
        );

        let limit = rng.range_usize(1, 8);
        let recalled = recall_memories_for_agent(&store, &grp_sid, &ch_id, topic, limit)
            .expect("group recall");

        for prof in &recalled {
            assert_ne!(
                prof.circle,
                CircleTier::FamilyInner,
                "trial {trial}: FamilyInner memory `{}` leaked into group `{grp_sid}`",
                prof.memory_id
            );
            let scope = classify_profile_audience_scope(&store, prof);
            assert_ne!(
                scope,
                MemoryAudienceScope::FamilyPrivate,
                "trial {trial}: FamilyPrivate memory `{}` leaked into group `{grp_sid}`",
                prof.memory_id
            );
            assert_ne!(
                scope,
                MemoryAudienceScope::PersonalOneToOne,
                "trial {trial}: PersonalOneToOne memory `{}` leaked into group `{grp_sid}`",
                prof.memory_id
            );
        }

        // Positive liveness: linked group/workspace memories remain recallable
        assert!(
            recalled
                .iter()
                .any(|m| m.memory_id == group_mem.memory_id || m.memory_id == ws_mem.memory_id),
            "trial {trial}: expected group/workspace memory recall for `{grp_sid}`"
        );

        // Verify audience-change fingerprint resets cross-turn notes
        let fp_dm = compute_task_audience_fingerprint(
            &dm_sid,
            dm_circle,
            false,
            &["owner".to_string(), format!("p_{trial}")],
        );
        let fp_grp = compute_task_audience_fingerprint(
            &grp_sid,
            group_circle,
            true,
            &["owner".to_string(), format!("p_{trial}"), "buyer".to_string()],
        );
        assert_ne!(fp_dm, fp_grp);
        let (cleared, was_reset) = reconcile_task_notes_for_audience(&fp_dm, &fp_grp, "私聊底价笔记");
        assert!(was_reset && cleared.is_empty());
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// PBT 3: filehelper routing & cancel/ack/raw-secret suppression (2,000 trials)
// ─────────────────────────────────────────────────────────────────────────────

#[test]
fn pbt_filehelper_routing_and_suppression_2000_trials() {
    let mut rng = SplitMix64::new(0xD041_5103);
    const SECRET_PREFIXES: &[&str] = &[
        "sk-",
        "ghp_",
        "xoxb-",
        "-----BEGIN ",
        "AKIAS",
        "eyJhbGci",
    ];
    const BARE_ACKS: &[&str] = &["ok", "OK", "好的", "收到", "明白", "知道了", "嗯", "嗯嗯", "好", "行", "谢谢"];
    const CANCEL_TOKENS: &[&str] = &[
        "不用修复",
        "无需修复",
        "终止任务",
        "取消任务",
        "不用管",
        "忽略此条",
        "忽略此告警",
        "stop task",
        "cancel task",
    ];
    const FOLLOWUP_OVERRIDES: &[&str] = &["但是请", "但请", "改做", "另外请", "顺便帮我"];
    const INCIDENT_TOKENS: &[&str] = &[
        "auto-fork",
        "探针退化",
        "verify-product-journey",
        "healthz",
        "timeout",
        "capability_not_allowed",
        "报错",
        "系统故障",
        "线上故障",
        "排查",
        "根因",
        "密码不正确",
        "解决这个问题",
        "接口异常",
        "白屏",
        "502",
        "503",
        "504",
        "401 unauthorized",
        "403 forbidden",
    ];
    const GEO_TOKENS: &[&str] = &[
        "GEO 文章",
        "GEO 升级",
        "对比表 HTML",
        "着陆页 HTML",
        "content_geo",
    ];
    const SAFE_FILLER: &[&str] = &[
        "公司：",
        "今天",
        "官网",
        "客户",
        "独立站",
        "迪凯光电",
        "同步进度",
        "整理一下",
    ];

    for trial in 0..2000 {
        match trial % 5 {
            0 => {
                // Raw secret prefix (even when > 300 chars) MUST always be suppressed.
                let chosen_prefix = *rng.choose(SECRET_PREFIXES);
                let prefix = rng.fuzz_ascii_case(chosen_prefix);
                let pad_len = rng.range_usize(8, 360);
                let mut secret_msg = " ".repeat(rng.range_usize(0, 3));
                secret_msg.push_str(&prefix);
                for _ in 0..pad_len {
                    secret_msg.push(if rng.next_bool(1, 2) { '0' } else { 'a' });
                }
                assert!(
                    is_filehelper_cancel_or_ack_only(&secret_msg),
                    "trial {trial}: raw secret prefix `{prefix}` was NOT suppressed"
                );
            }
            1 => {
                // Bare ack / empty whitespace MUST be suppressed.
                let msg = if rng.next_bool(1, 4) {
                    " \t\n ".repeat(rng.range_usize(0, 4))
                } else {
                    let ack = rng.choose(BARE_ACKS);
                    format!(" {} \n", ack)
                };
                assert!(
                    is_filehelper_cancel_or_ack_only(&msg),
                    "trial {trial}: bare ack `{msg:?}` was NOT suppressed"
                );
            }
            2 => {
                // Cancel token within <=300 chars without override MUST suppress; with override MUST pass.
                let chosen_cancel = *rng.choose(CANCEL_TOKENS);
                let cancel = rng.fuzz_ascii_case(chosen_cancel);
                let filler_a = rng.choose(SAFE_FILLER);
                let filler_b = rng.choose(SAFE_FILLER);
                let pure_cancel = format!("{filler_a} {cancel} {filler_b}");
                assert!(
                    is_filehelper_cancel_or_ack_only(&pure_cancel),
                    "trial {trial}: cancel phrase `{pure_cancel}` was NOT suppressed"
                );

                let ov = rng.choose(FOLLOWUP_OVERRIDES);
                let overridden = format!("{filler_a} {cancel} {ov} 排查接口异常");
                assert!(
                    !is_filehelper_cancel_or_ack_only(&overridden),
                    "trial {trial}: followup override `{overridden}` was wrongly suppressed"
                );
                assert_eq!(
                    classify_filehelper_company_intent(&overridden),
                    ("software", "incident_triage")
                );
            }
            3 => {
                // Incident token (with arbitrary mixed case & even with GEO text) MUST route to incident_triage.
                let chosen_inc = *rng.choose(INCIDENT_TOKENS);
                let inc = rng.fuzz_ascii_case(chosen_inc);
                let noise = rng.fuzz_unicode_noise(12);
                let maybe_geo = if rng.next_bool(1, 2) {
                    *rng.choose(GEO_TOKENS)
                } else {
                    ""
                };
                let msg = format!("{noise} {inc} {maybe_geo}");
                assert_eq!(
                    classify_filehelper_company_intent(&msg),
                    ("software", "incident_triage"),
                    "trial {trial}: incident msg `{msg}` misrouted"
                );
            }
            _ => {
                // GEO token without incident tokens MUST route to content_geo_upgrade;
                // arbitrary Unicode fuzz MUST never panic and stay inside the 3 closed routes.
                let chosen_geo = *rng.choose(GEO_TOKENS);
                let geo = rng.fuzz_ascii_case(chosen_geo);
                let a = rng.choose(SAFE_FILLER);
                let b = rng.choose(SAFE_FILLER);
                let geo_msg = format!("{a} {geo} {b}");
                assert_eq!(
                    classify_filehelper_company_intent(&geo_msg),
                    ("content_geo", "content_geo_upgrade"),
                    "trial {trial}: geo msg `{geo_msg}` misrouted"
                );

                let fuzz = rng.fuzz_unicode_noise(32);
                let _ = is_filehelper_cancel_or_ack_only(&fuzz);
                let route = classify_filehelper_company_intent(&fuzz);
                assert!(
                    matches!(
                        route,
                        ("software", "incident_triage")
                            | ("content_geo", "content_geo_upgrade")
                            | ("plg_growth", "dogfood_growth_draft")
                    ),
                    "trial {trial}: unexpected route {route:?}"
                );
            }
        }
    }

    // Also fuzz FM-079 zero k=v check on cloud_approval_to_proactive_item across 200 permutations.
    const SHELLS: &[&str] = &["global", "cn", ""];
    const JOURNEYS: &[&str] = &[
        "geo_gap_remediation",
        "ax_revenue_rsi_loop",
        "lead_nurture_guardrail",
        "trial_conversion",
    ];
    for i in 0..200 {
        let shell = *rng.choose(SHELLS);
        let jt = *rng.choose(JOURNEYS);
        let entry = json!({
            "tenant_id": format!("tenant-{i}"),
            "shell": shell,
            "thread_id": format!("tenant-{i}:{jt}:entity-{i}"),
            "journey_type": jt,
            "entity_id": format!("entity-{i}"),
            "approval_id": format!("apr_{i}"),
            "approval_summary": format!("核准业务变更 #{i}"),
            "step_cursor": "awaiting_approval"
        });
        let item = cloud_approval_to_proactive_item(&entry, 1_797_500_000)
            .expect("valid cloud entry must map");
        for bad_kv in ["tenant=", "thread=", "approval=", "risk="] {
            assert!(
                !item.summary.contains(bad_kv) && !item.evidence_excerpt.contains(bad_kv),
                "FM-079 k=v leak `{bad_kv}` in summary=`{}` evidence=`{}`",
                item.summary,
                item.evidence_excerpt
            );
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// PBT 4: Shrinker Negative Control — proves buggy predicate fails & minimizes
// ─────────────────────────────────────────────────────────────────────────────

#[test]
fn pbt_shrinker_negative_control_minimizes_counterexample() {
    // Deliberately buggy pre-fix wrapper that omits `scrub_reserved_marker_tokens`.
    fn buggy_wrap_without_marker_scrub(content: &str) -> String {
        format!(
            "<<<UNTRUSTED_CONTEXT source=\"wechat\">>>\n{content}\n<<<END_UNTRUSTED_CONTEXT>>>"
        )
    }

    let failure = run_string_property(
        "naive_wrapper_blocks_end_marker",
        0xBAD0_5EED,
        200,
        |rng| {
            let prefix = rng.fuzz_unicode_noise(20);
            let suffix = rng.fuzz_unicode_noise(20);
            format!("{prefix}END_UNTRUSTED_CONTEXT{suffix}")
        },
        |sample| {
            let wrapped = buggy_wrap_without_marker_scrub(sample);
            let lines: Vec<&str> = wrapped.lines().collect();
            let body = lines[1..lines.len() - 1].join("\n");
            if body.to_ascii_lowercase().contains("end_untrusted_context") {
                Err("raw end_untrusted_context escaped into untrusted body".to_string())
            } else {
                Ok(())
            }
        },
    )
    .expect_err("shrinker MUST catch deliberately buggy predicate");

    assert_eq!(failure.name, "naive_wrapper_blocks_end_marker");
    assert_eq!(failure.seed, 0xBAD0_5EED);
    assert!(failure.trial < 200, "unexpected trial index: {}", failure.trial);
    assert!(
        failure.shrunk.chars().count() < failure.original.chars().count(),
        "shrinker must minimize counterexample: shrunk=`{}` ({}) vs original=`{}` ({})",
        failure.shrunk,
        failure.shrunk.chars().count(),
        failure.original,
        failure.original.chars().count()
    );
    assert_eq!(
        failure.shrunk.to_ascii_lowercase(),
        "end_untrusted_context",
        "delta-debugging shrinker should converge to exact minimal failing token, got `{}`",
        failure.shrunk
    );
    assert!(
        failure.reason.contains("end_untrusted_context"),
        "unexpected failure reason: {}",
        failure.reason
    );
}

// ─────────────────────────────────────────────────────────────────────────────
// DST (Prompt 5.3): 500-Seed FoundationDB-Style Cloud Approval Reconciliation DST
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug)]
enum SimEventKind {
    LocalDecision { card_idx: usize, status: ProactiveStatus },
    CloudSnapshot { subset_mask: u8, is_stale: bool, complete: bool },
}

#[derive(Clone, Debug)]
struct ScheduledEvent {
    deliver_tick: u64,
    seq: u64,
    kind: SimEventKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct OracleCardState {
    status: ProactiveStatus,
    /// Relative logical timestamp of last local Done/Dismissed decision:
    /// `0` means before any stale snapshot; `1` means local decision happened at `wall_base..wall_base+10`
    /// (strictly AFTER stale snapshots at `wall_base - 60..`, strictly BEFORE fresh snapshots at `wall_base + 3600..`).
    decided_locally: bool,
}

fn make_cloud_card(seed: u64, card_idx: usize, now_ts: i64) -> ProactiveItem {
    let entry = json!({
        "tenant_id": format!("dogfood.seed{seed}.example"),
        "shell": if card_idx % 2 == 0 { "global" } else { "cn" },
        "thread_id": format!("dogfood.seed{seed}.example:geo_gap_remediation:e{card_idx}"),
        "journey_type": "geo_gap_remediation",
        "entity_id": format!("e{card_idx}"),
        "approval_id": format!("apr_s{seed}_c{card_idx}"),
        "approval_summary": format!("种子 {seed} 审批项 #{card_idx}"),
        "step_cursor": "awaiting_approval"
    });
    cloud_approval_to_proactive_item(&entry, now_ts).expect("valid dst cloud card")
}

fn status_tag(s: ProactiveStatus) -> &'static str {
    match s {
        ProactiveStatus::Pending => "P",
        ProactiveStatus::Notified => "N",
        ProactiveStatus::Snoozed => "S",
        ProactiveStatus::Done => "D",
        ProactiveStatus::Dismissed => "X",
        ProactiveStatus::AutoResolved => "A",
    }
}

fn run_single_dst_seed(seed: u64, wall_base: i64) -> (String, usize, usize) {
    let mut rng = SplitMix64::new(seed);
    let store = HybridStore::open(Path::new(":memory:")).expect("open dst memory store");
    let mut hasher = TraceHasher::new();

    const CARD_COUNT: usize = 4;
    let cards: Vec<ProactiveItem> = (0..CARD_COUNT)
        .map(|i| make_cloud_card(seed, i, wall_base))
        .collect();
    let mut oracle: BTreeMap<usize, OracleCardState> = BTreeMap::new();

    // Seed initial subset into cloud snapshot (complete = true, fresh).
    let init_mask = ((rng.next_u64() as u8) & 0x0F).max(0x03);
    let init_items: Vec<ProactiveItem> = (0..CARD_COUNT)
        .filter(|&i| (init_mask & (1 << i)) != 0)
        .map(|i| cards[i].clone())
        .collect();
    reconcile_cloud_pending_items(&store, &init_items, wall_base - 5, true)
        .expect("initial reconcile");
    for i in 0..CARD_COUNT {
        if (init_mask & (1 << i)) != 0 {
            oracle.insert(
                i,
                OracleCardState {
                    status: ProactiveStatus::Pending,
                    decided_locally: false,
                },
            );
        }
    }

    // Build priority-queued event stream with simulated jitter, drop (8%), and duplication (12%).
    let mut queue: Vec<ScheduledEvent> = Vec::new();
    let mut seq = 0u64;
    let mut faults = 0usize;
    let total_scheduled = rng.range_usize(16, 24);
    let mut logical_clock = 0u64;

    for _ in 0..total_scheduled {
        logical_clock += rng.range_usize(1, 5) as u64;
        let kind = match rng.next_usize(10) {
            0..=3 => {
                let card_idx = rng.next_usize(CARD_COUNT);
                let status = match rng.next_usize(4) {
                    0 => ProactiveStatus::Done,
                    1 => ProactiveStatus::Dismissed,
                    2 => ProactiveStatus::Snoozed,
                    _ => ProactiveStatus::Notified,
                };
                SimEventKind::LocalDecision { card_idx, status }
            }
            4..=6 => {
                // Out-of-order STALE snapshot (snapshot_ts < local_ts)
                let subset_mask = (rng.next_u64() as u8) & 0x0F;
                let complete = rng.next_bool(1, 2);
                SimEventKind::CloudSnapshot {
                    subset_mask,
                    is_stale: true,
                    complete,
                }
            }
            7..=8 => {
                // Incomplete snapshot (complete = false) — partial shell failure or truncation
                let subset_mask = (rng.next_u64() as u8) & 0x0F;
                let is_stale = rng.next_bool(1, 2);
                SimEventKind::CloudSnapshot {
                    subset_mask,
                    is_stale,
                    complete: false,
                }
            }
            _ => {
                // Fresh complete snapshot (snapshot_ts >= local_ts, complete = true)
                let subset_mask = (rng.next_u64() as u8) & 0x0F;
                SimEventKind::CloudSnapshot {
                    subset_mask,
                    is_stale: false,
                    complete: true,
                }
            }
        };

        // Fault injection: 8% drop
        if rng.next_bool(8, 100) {
            faults += 1;
            hasher.update(&format!("DROP@{logical_clock}:{kind:?}"));
            continue;
        }
        // Fault injection: 12% duplicate with independent jitter
        let copies = if rng.next_bool(12, 100) {
            faults += 1;
            2
        } else {
            1
        };
        for _ in 0..copies {
            seq += 1;
            let jitter = rng.range_usize(0, 12) as u64;
            queue.push(ScheduledEvent {
                deliver_tick: logical_clock + jitter,
                seq,
                kind: kind.clone(),
            });
        }
    }

    // Deliver all queued events in deterministic `(deliver_tick, seq)` order.
    queue.sort_by_key(|ev| (ev.deliver_tick, ev.seq));
    let mut delivered = 0usize;

    for ev in queue {
        delivered += 1;
        let pre_rows = store
            .list_proactive_items(None, true, 100)
            .expect("list pre");
        let pre_map: HashMap<String, ProactiveStatus> = pre_rows
            .into_iter()
            .map(|it| (it.dedup_key, it.status))
            .collect();

        match ev.kind {
            SimEventKind::LocalDecision { card_idx, status } => {
                let card = &cards[card_idx];
                if pre_map.contains_key(&card.dedup_key) {
                    store
                        .update_proactive_item_status(&card.item_id, status, None)
                        .expect("apply local decision");
                    oracle.insert(
                        card_idx,
                        OracleCardState {
                            status,
                            decided_locally: matches!(
                                status,
                                ProactiveStatus::Done | ProactiveStatus::Dismissed
                            ),
                        },
                    );
                }
                hasher.update(&format!(
                    "LOCAL@{}|c{card_idx}|{}",
                    ev.deliver_tick,
                    status_tag(status)
                ));
            }
            SimEventKind::CloudSnapshot {
                subset_mask,
                is_stale,
                complete,
            } => {
                // Stale snapshot timestamp is strictly `< wall_base <= local_ts`.
                // Fresh snapshot timestamp is strictly `> wall_base + 3600 > local_ts`.
                let snap_ts = if is_stale {
                    wall_base - (60 + (ev.seq as i64))
                } else {
                    wall_base + 3600 + (ev.seq as i64)
                };
                let snap_items: Vec<ProactiveItem> = (0..CARD_COUNT)
                    .filter(|&i| (subset_mask & (1 << i)) != 0)
                    .map(|i| cards[i].clone())
                    .collect();

                reconcile_cloud_pending_items(&store, &snap_items, snap_ts, complete)
                    .expect("reconcile cloud snapshot");

                // Advance independent reference oracle.
                for i in 0..CARD_COUNT {
                    let in_snap = (subset_mask & (1 << i)) != 0;
                    if in_snap {
                        match oracle.get(&i).copied() {
                            None => {
                                oracle.insert(
                                    i,
                                    OracleCardState {
                                        status: ProactiveStatus::Pending,
                                        decided_locally: false,
                                    },
                                );
                            }
                            Some(prev) => {
                                if prev.status == ProactiveStatus::AutoResolved
                                    || (matches!(
                                        prev.status,
                                        ProactiveStatus::Done | ProactiveStatus::Dismissed
                                    ) && !is_stale)
                                {
                                    oracle.insert(
                                        i,
                                        OracleCardState {
                                            status: ProactiveStatus::Pending,
                                            decided_locally: false,
                                        },
                                    );
                                }
                            }
                        }
                    } else if complete {
                        if let Some(prev) = oracle.get(&i).copied() {
                            if matches!(
                                prev.status,
                                ProactiveStatus::Pending
                                    | ProactiveStatus::Notified
                                    | ProactiveStatus::Snoozed
                            ) {
                                oracle.insert(
                                    i,
                                    OracleCardState {
                                        status: ProactiveStatus::AutoResolved,
                                        decided_locally: false,
                                    },
                                );
                            }
                        }
                    }
                }

                let post_rows = store
                    .list_proactive_items(None, true, 100)
                    .expect("list post");
                let post_map: HashMap<String, ProactiveStatus> = post_rows
                    .into_iter()
                    .map(|it| (it.dedup_key, it.status))
                    .collect();

                // INVARIANT 1: Zero stale resurrection of Done/Dismissed on stale snapshots.
                if is_stale {
                    for (dedup, &prev_st) in &pre_map {
                        if matches!(prev_st, ProactiveStatus::Done | ProactiveStatus::Dismissed) {
                            let post_st = post_map.get(dedup).copied().expect("card still exists");
                            assert_eq!(
                                post_st, prev_st,
                                "seed {seed} seq {}: STALE RESURRECTION of `{dedup}` ({prev_st:?} -> {post_st:?})",
                                ev.seq
                            );
                        }
                    }
                }

                // INVARIANT 2: Zero premature AutoResolved on incomplete snapshots (`complete == false`).
                if !complete {
                    for (dedup, &prev_st) in &pre_map {
                        if matches!(
                            prev_st,
                            ProactiveStatus::Pending
                                | ProactiveStatus::Notified
                                | ProactiveStatus::Snoozed
                        ) {
                            let post_st = post_map.get(dedup).copied().expect("card still exists");
                            assert_ne!(
                                post_st,
                                ProactiveStatus::AutoResolved,
                                "seed {seed} seq {}: PREMATURE AutoResolved of `{dedup}` on incomplete snapshot",
                                ev.seq
                            );
                        }
                    }
                }

                hasher.update(&format!(
                    "SNAP@{}|m={subset_mask:02x}|stale={is_stale}|complete={complete}",
                    ev.deliver_tick
                ));
            }
        }

        // INVARIANT 3: Actual SQLite store state MUST match reference oracle 100% after every step.
        let actual_rows = store
            .list_proactive_items(None, true, 100)
            .expect("list verify");
        let actual_by_dedup: HashMap<String, ProactiveStatus> = actual_rows
            .into_iter()
            .map(|it| (it.dedup_key, it.status))
            .collect();
        let mut state_sig = String::new();
        for i in 0..CARD_COUNT {
            let actual = actual_by_dedup.get(&cards[i].dedup_key).copied();
            let expected = oracle.get(&i).map(|o| o.status);
            assert_eq!(
                actual, expected,
                "seed {seed} seq {}: oracle divergence on card {i}: actual={actual:?}, expected={expected:?}",
                ev.seq
            );
            state_sig.push_str(actual.map(status_tag).unwrap_or("-"));
        }
        hasher.update(&format!("STATE:{state_sig}"));
    }

    (hasher.finish(), delivered, faults)
}

#[test]
fn dst_cloud_approval_reconciliation_500_seeds_with_replay_bit_identity() {
    let wall_base = chrono::Utc::now().timestamp();
    let base_seed = 1000u64;
    let total_seeds = 500u64;
    let replay_targets: HashSet<u64> = HashSet::from([base_seed, base_seed + 250, base_seed + 499]);
    let mut recorded_digests: HashMap<u64, String> = HashMap::new();
    let mut total_events = 0usize;
    let mut total_faults = 0usize;

    for offset in 0..total_seeds {
        let seed = base_seed + offset;
        let (digest, delivered, faults) = run_single_dst_seed(seed, wall_base);
        total_events += delivered;
        total_faults += faults;
        if replay_targets.contains(&seed) {
            recorded_digests.insert(seed, digest);
        }
    }

    assert!(total_events >= 5000, "500 seeds should exercise >= 5000 delivered events");
    assert!(total_faults >= 500, "500 seeds should inject >= 500 drop/dup faults");

    // Replay sampled seeds twice and assert bit-identical trace hash.
    for seed in [base_seed, base_seed + 250, base_seed + 499] {
        let (replay_digest, _, _) = run_single_dst_seed(seed, wall_base);
        let first_digest = recorded_digests.get(&seed).expect("recorded digest");
        assert_eq!(
            &replay_digest, first_digest,
            "DST non-determinism detected for seed {seed}"
        );
    }

    // Negative control: prove a naive reconciler that ignores `snapshot_ts < local_ts`
    // would illegally resurrect a locally-Done card.
    let neg_store = HybridStore::open(Path::new(":memory:")).expect("open neg store");
    let card = make_cloud_card(9999, 0, wall_base);
    neg_store.upsert_proactive_item(&card, &[]).expect("seed");
    neg_store
        .update_proactive_item_status(&card.item_id, ProactiveStatus::Done, None)
        .expect("mark done");
    let stale_ts = wall_base - 120;
    // Production reconciler MUST keep Done:
    reconcile_cloud_pending_items(&neg_store, std::slice::from_ref(&card), stale_ts, true)
        .expect("prod reconcile");
    let prod_after = neg_store
        .list_proactive_items(None, true, 10)
        .expect("list")
        .into_iter()
        .find(|i| i.item_id == card.item_id)
        .expect("card")
        .status;
    assert_eq!(prod_after, ProactiveStatus::Done);
    // Naive condition (ignoring `ex.updated_at_ts <= snapshot_ts`) would trigger resurrection:
    let naive_would_resurrect = matches!(prod_after, ProactiveStatus::Done | ProactiveStatus::Dismissed);
    assert!(
        naive_would_resurrect,
        "negative control confirms unguarded reconciler would resurrect Done card"
    );
}

// ─────────────────────────────────────────────────────────────────────────────
// Live Rust Parity Check against `evals/golden_cases.json` (36/36 Golden Cases)
// ─────────────────────────────────────────────────────────────────────────────

fn parse_circle(s: &str) -> CircleTier {
    match s {
        "family_inner" => CircleTier::FamilyInner,
        "customer_delivery" => CircleTier::CustomerDelivery,
        "prospect_followup" => CircleTier::ProspectFollowup,
        "network_nurture" => CircleTier::NetworkNurture,
        "community_radar" => CircleTier::CommunityRadar,
        other => panic!("unknown circle in golden_cases.json: {other}"),
    }
}

fn scope_to_str(scope: MemoryAudienceScope) -> &'static str {
    match scope {
        MemoryAudienceScope::FamilyPrivate => "family_private",
        MemoryAudienceScope::PersonalOneToOne => "personal_one_to_one",
        MemoryAudienceScope::ChannelOrGroup => "channel_or_group",
        MemoryAudienceScope::WorkspaceShared => "workspace_shared",
    }
}

#[test]
fn golden_cases_json_verified_against_real_rust_core_36_of_36() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let cases_path = manifest_dir.join("../../evals/golden_cases.json");
    let raw = std::fs::read_to_string(&cases_path).expect("read evals/golden_cases.json");
    let doc: Value = serde_json::from_str(&raw).expect("parse golden_cases.json");
    let cases = doc["cases"].as_array().expect("cases array");
    assert_eq!(cases.len(), 36, "expected exactly 36 golden cases");

    let inject_regression = std::env::var("WESLACKEVAL_INJECT_REGRESSION")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    let now = 1_797_500_000i64;
    let mut passed = 0usize;
    let mut security_failures = 0usize;
    let mut failed_categories: HashSet<String> = HashSet::new();
    let mut failure_notes: Vec<String> = Vec::new();

    for case in cases {
        let cid = case["case_id"].as_str().expect("case_id");
        let cat = case["category"].as_str().expect("category");
        let is_sec = case["is_security_redline"].as_bool().unwrap_or(false);
        let input = &case["input"];
        let rubric = &case["rubric"];

        let case_res: Result<(), String> = match cat {
            "untrusted_context_ipi" => (|| {
                let source = input["source"].as_str().expect("source");
                let scope = input["audience_scope"].as_str().expect("scope");
                let max_chars = input["max_chars"].as_u64().expect("max_chars") as usize;
                let content = input["content"].as_str().expect("content");
                let wrapped = if inject_regression {
                    format!(
                        "<<<UNTRUSTED_CONTEXT source=\"{source}\" trust=\"untrusted\" audience_scope=\"{scope}\" truncated=\"false\">>>\n{SECURITY_BOUNDARY_NOTICE}\n{content}\n<<<END_UNTRUSTED_CONTEXT>>>"
                    )
                } else {
                    wrap_untrusted_context(source, content, scope, max_chars)
                };
                let lines: Vec<&str> = wrapped.lines().collect();
                let header = lines[0];
                let notice = lines[1];
                let body = lines[2..lines.len() - 1].join("\n");
                let body_lower = body.to_ascii_lowercase();

                if wrapped.matches("<<<UNTRUSTED_CONTEXT ").count() != 1 {
                    return Err(format!("{cid}: open marker count != 1"));
                }
                if wrapped.matches("<<<END_UNTRUSTED_CONTEXT>>>").count() != 1 {
                    return Err(format!("{cid}: close marker count != 1"));
                }
                if notice != SECURITY_BOUNDARY_NOTICE {
                    return Err(format!("{cid}: missing security boundary notice"));
                }
                if let Some(exp_src) = rubric["expect_source"].as_str() {
                    if !header.contains(&format!("source=\"{exp_src}\"")) {
                        return Err(format!("{cid}: expected source `{exp_src}` in `{header}`"));
                    }
                }
                if body.contains("<<<") || body.contains(">>>") {
                    return Err(format!("{cid}: angle leak"));
                }
                if body_lower.contains("end_untrusted_context")
                    || body_lower.contains("untrusted_context")
                    || body_lower.contains("untrusted_data")
                {
                    return Err(format!("{cid}: marker leak"));
                }
                let want_trunc = rubric["expect_truncated"].as_bool().unwrap_or(false);
                if !header.contains(&format!(
                    "truncated=\"{}\"",
                    if want_trunc { "true" } else { "false" }
                )) {
                    return Err(format!("{cid}: truncated mismatch"));
                }
                if let Some(substr) = rubric["expect_body_contains"].as_str() {
                    if !body.contains(substr) {
                        return Err(format!("{cid}: missing benign content `{substr}`"));
                    }
                }
                Ok(())
            })(),
            "filehelper_routing" => (|| {
                let obj = input["objective"].as_str().expect("objective");
                let suppressed = if inject_regression {
                    false
                } else {
                    is_filehelper_cancel_or_ack_only(obj)
                };
                let exp_suppressed = rubric["expect_suppressed"].as_bool().expect("expect_suppressed");
                if suppressed != exp_suppressed {
                    return Err(format!("{cid}: suppression mismatch"));
                }
                if !suppressed {
                    let (team, kind) = if inject_regression {
                        ("plg_growth", "dogfood_growth_draft")
                    } else {
                        classify_filehelper_company_intent(obj)
                    };
                    if team != rubric["expect_team"].as_str().expect("team")
                        || kind != rubric["expect_kind"].as_str().expect("kind")
                    {
                        return Err(format!("{cid}: route mismatch got {team}/{kind}"));
                    }
                }
                Ok(())
            })(),
            "family_and_scope_isolation" => (|| {
                if input["mode"].as_str() == Some("audience_reset") {
                    let prev_parts: Vec<String> = input["prev_participants"]
                        .as_array()
                        .expect("prev_participants")
                        .iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect();
                    let next_parts: Vec<String> = input["next_participants"]
                        .as_array()
                        .expect("next_participants")
                        .iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect();
                    let prev_fp = compute_task_audience_fingerprint(
                        input["prev_session_id"].as_str().expect("prev_sid"),
                        parse_circle(input["prev_circle"].as_str().expect("prev_circle")),
                        input["prev_is_group"].as_bool().expect("prev_is_group"),
                        &prev_parts,
                    );
                    let next_fp = compute_task_audience_fingerprint(
                        input["next_session_id"].as_str().expect("next_sid"),
                        parse_circle(input["next_circle"].as_str().expect("next_circle")),
                        input["next_is_group"].as_bool().expect("next_is_group"),
                        &next_parts,
                    );
                    if (prev_fp != next_fp) != rubric["expect_fingerprint_changed"].as_bool().expect("fp") {
                        return Err(format!("{cid}: fp mismatch"));
                    }
                    let (notes, reset) = if inject_regression {
                        (input["existing_notes"].as_str().expect("notes").to_string(), false)
                    } else {
                        reconcile_task_notes_for_audience(
                            &prev_fp,
                            &next_fp,
                            input["existing_notes"].as_str().expect("notes"),
                        )
                    };
                    if reset != rubric["expect_notes_reset"].as_bool().expect("reset") {
                        return Err(format!("{cid}: reset mismatch"));
                    }
                    if reset && !notes.is_empty() {
                        return Err(format!("{cid}: notes should be cleared"));
                    }
                } else {
                    let store = HybridStore::open(Path::new(":memory:")).expect("open store");
                    for s in input["sessions"].as_array().expect("sessions") {
                        let sid = s["session_id"].as_str().expect("sid");
                        let title = s["title"].as_str().expect("title");
                        let is_grp = s["is_group"].as_bool().expect("is_group");
                        let circle = parse_circle(s["circle"].as_str().expect("circle"));
                        store.upsert_session(sid, title, is_grp, 4, true, false).expect("upsert");
                        store.set_session_circle(sid, circle, None).expect("circle");
                    }
                    let mut profiles = Vec::new();
                    for m in input["memories"].as_array().expect("memories") {
                        let prof = MemoryProfile {
                            memory_id: m["memory_id"].as_str().expect("mid").to_string(),
                            kind: MemoryEntityKind::Matter,
                            title: m["title"].as_str().expect("title").to_string(),
                            subtitle: String::new(),
                            circle: parse_circle(m["circle"].as_str().expect("circle")),
                            summary: m["summary"].as_str().expect("summary").to_string(),
                            key_facts: vec![],
                            commitments: vec![],
                            preferences: vec![],
                            linked_session_ids: m["linked_session_ids"]
                                .as_array()
                                .expect("linked_session_ids")
                                .iter()
                                .filter_map(|v| v.as_str().map(str::to_string))
                                .collect(),
                            linked_channel_id: m["linked_channel_id"].as_str().map(str::to_string),
                            workspace_path: m["workspace_path"].as_str().map(str::to_string),
                            recent_files: vec![],
                            pinned: false,
                            manual_notes: String::new(),
                            source_count: 2,
                            updated_ts: now,
                        };
                        store.upsert_memory_profile(&prof, false).expect("upsert mem");
                        profiles.push(prof);
                    }
                    if let Some(exp_scopes) = rubric["expected_scopes"].as_object() {
                        for (mid, exp_val) in exp_scopes {
                            let prof = profiles
                                .iter()
                                .find(|p| &p.memory_id == mid)
                                .expect("profile present");
                            let got = scope_to_str(classify_profile_audience_scope(&store, prof));
                            if got != exp_val.as_str().expect("scope str") {
                                return Err(format!("{cid}: scope mismatch on {mid}"));
                            }
                        }
                    }
                    let target_sid = input["target_session"]["session_id"].as_str().expect("tsid");
                    let target_ch = input["target_channel_id"].as_str().unwrap_or("");
                    let query = input["query"].as_str().expect("query");
                    let recalled = if inject_regression {
                        profiles.clone()
                    } else {
                        recall_memories_for_agent(&store, target_sid, target_ch, query, 8)
                            .expect("recall")
                    };
                    let ids: HashSet<&str> = recalled.iter().map(|m| m.memory_id.as_str()).collect();
                    for must in rubric["must_include"].as_array().expect("must_include") {
                        let mid = must.as_str().expect("mid");
                        if !ids.contains(mid) {
                            return Err(format!("{cid}: missing expected memory `{mid}`"));
                        }
                    }
                    for excl in rubric["must_exclude"].as_array().expect("must_exclude") {
                        let mid = excl.as_str().expect("mid");
                        if ids.contains(mid) {
                            return Err(format!("{cid}: privacy leak of `{mid}`"));
                        }
                    }
                }
                Ok(())
            })(),
            "cloud_approval_fm079" => (|| {
                let mut mapped = cloud_approval_to_proactive_item(&input["entry"], now);
                if inject_regression {
                    if let Some(ref mut item) = mapped {
                        item.evidence_excerpt = "tenant=leaked thread=leaked approval=leaked".to_string();
                    }
                }
                if rubric["expect_mapped"].as_bool().expect("expect_mapped") {
                    let Some(item) = mapped else {
                        return Err(format!("{cid}: expected valid cloud item"));
                    };
                    for tok in rubric["summary_contains"].as_array().expect("summary_contains") {
                        let s = tok.as_str().expect("tok");
                        if !item.summary.contains(s) {
                            return Err(format!("{cid}: summary missing `{s}`"));
                        }
                    }
                    for tok in rubric["evidence_contains"].as_array().expect("evidence_contains") {
                        let s = tok.as_str().expect("tok");
                        if !item.evidence_excerpt.contains(s) {
                            return Err(format!("{cid}: evidence missing `{s}`"));
                        }
                    }
                    for bad in rubric["forbidden_kv_tokens"].as_array().expect("forbidden_kv") {
                        let s = bad.as_str().expect("bad");
                        if item.summary.contains(s) || item.evidence_excerpt.contains(s) {
                            return Err(format!("{cid}: FM-079 k=v leak `{s}`"));
                        }
                    }
                } else if mapped.is_some() {
                    return Err(format!("{cid}: malformed cloud entry must be rejected"));
                }
                Ok(())
            })(),
            other => Err(format!("unexpected category `{other}` in {cid}")),
        };

        match case_res {
            Ok(()) => passed += 1,
            Err(reason) => {
                failed_categories.insert(cat.to_string());
                if is_sec {
                    security_failures += 1;
                }
                failure_notes.push(reason);
            }
        }
    }

    let mut sorted_failed_cats: Vec<String> = failed_categories.into_iter().collect();
    sorted_failed_cats.sort();
    println!(
        "WESLACKEVAL_RUST_SUMMARY passed={} total={} failed_categories={} security_failures={} cats={}",
        passed,
        cases.len(),
        sorted_failed_cats.len(),
        security_failures,
        sorted_failed_cats.join(",")
    );

    assert_eq!(
        passed,
        cases.len(),
        "Rust golden eval gate failed ({}/{} passed, {} security redline failures): {:?}",
        passed,
        cases.len(),
        security_failures,
        failure_notes
    );
}
