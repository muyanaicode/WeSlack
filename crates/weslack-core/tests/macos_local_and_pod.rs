//! E2E integration tests for macOS non-cloud local agent reasoning, Apple Metal llama-server runtime,
//! and ESP32-S3 Hardware Pod + WeChat Window-Title Vision OCR anti-misfire interlock.

use serde_json::json;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use weslack_core::cognitive::analyze_session_messages;
use weslack_core::deep_analysis::analyze_pasted_text;
use weslack_core::demo_seed::seed_demo_workspace;
use weslack_core::hardware_pod::{
    hardware_pod_status, normalize_title_for_interlock, rehearse_or_dispatch_pod,
    titles_match_interlock,
};
use weslack_core::local_runtime::{control_local_llama_server, probe_local_inference_runtime};
use weslack_core::models::{AppSettings, CircleTier, ProviderProtocol, ProviderSlotId};
use weslack_core::provider_config::{
    list_provider_presets, load_provider_config, to_public_settings, update_provider_config_at,
};
use weslack_core::storage::HybridStore;

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "weslack-local-pod-{}-{}",
        tag,
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
fn local_agent_direct_reasoning_redacts_pii_and_powers_deep_analysis_and_clustering() {
    let _guard = ENV_LOCK.lock().expect("env lock");
    let dir = temp_dir("local-agent");
    let cfg_path = dir.join("config.json");
    let prompt_log = dir.join("captured-prompt.txt");
    let mock_claude = dir.join("mock-claude.sh");

    fs::write(
        &mock_claude,
        format!(
            r#"#!/bin/sh
printf '%s' "$2" > "{log}"
case "$2" in
  *clusters*)
    printf '{{"clusters":[{{"topic_title":"报价与交期核定","conclusion":"客户确认按26.8万执行","participants":["王总","我"],"pending_decisions":["周五前发正式合同"],"message_ids":["m-1"]}}]}}\n'
    ;;
  *)
    printf '{{"kind":"chat","summary":"本机智能体直推已完成台账提炼","key_points":["锁定26.8万报价"],"people":[{{"name":"老陈","role":"采购"}}],"problems":[],"decisions":[{{"decision":"不降价","reason":"守住毛利"}}],"facts":["26.8万元"],"takeaways":[],"risks":[],"todos":[{{"task":"发正式合同","who":"我","due":"周五"}}],"drafts":[{{"tone":"专业","text":"好的，按26.8万安排合同。"}}],"tags":["报价","合同"]}}\n'
    ;;
esac
"#,
            log = prompt_log.display()
        ),
    )
    .expect("write mock claude");
    fs::set_permissions(&mock_claude, fs::Permissions::from_mode(0o755)).expect("chmod");

    std::env::set_var("WESLACK_CONFIG", &cfg_path);
    std::env::set_var("WESLACK_AGENT_CLAUDE_BIN", &mock_claude);

    let presets = list_provider_presets();
    assert!(
        presets
            .iter()
            .any(|p| p.preset_id == "local-agent-auto" && p.provider_type == ProviderProtocol::LocalAgent),
        "must ship local-agent-auto preset"
    );

    let updated = update_provider_config_at(
        &cfg_path,
        &json!({
            "active": "local",
            "providers": {
                "local": {
                    "type": "local_agent",
                    "base_url": "",
                    "model": "claude"
                }
            }
        }),
        None,
    )
    .expect("save local_agent provider");
    assert_eq!(updated.active, ProviderSlotId::Local);
    assert_eq!(updated.providers.local.provider_type, ProviderProtocol::LocalAgent);
    let pub_settings = to_public_settings(&updated);
    assert_eq!(pub_settings.destination_host.as_deref(), Some("local-agent:claude"));

    // 1. Deep paste analysis via local_agent with mandatory PII redaction
    let settings = AppSettings::default();
    let draft = analyze_pasted_text(
        "老陈报价沟通 13812345678",
        "老陈：联系电话 13812345678，按 26.8 万定版，密钥 sk-secret99887766554433 勿外传。",
        &settings,
    )
    .expect("deep analysis via local_agent");
    assert_eq!(draft.engine_source, "local_agent:claude");
    assert!(draft.summary.contains("本机智能体直推"));
    let seen_prompt = fs::read_to_string(&prompt_log).expect("read captured prompt");
    assert!(
        !seen_prompt.contains("13812345678"),
        "phone number must be redacted before entering local CLI agent"
    );
    assert!(
        !seen_prompt.contains("sk-secret99887766554433"),
        "secret token must be redacted before entering local CLI agent"
    );

    // 2. Cognitive session clustering via local_agent
    let db_path = dir.join("weslack.db");
    let mut store = HybridStore::open(&db_path).expect("open store");
    seed_demo_workspace(&mut store).expect("seed demo");
    let sessions = store.list_sessions().expect("sessions");
    let target = sessions
        .iter()
        .find(|s| s.whitelisted && !s.blacklisted)
        .expect("whitelisted session");
    let msgs = store.get_session_messages(&target.session_id, 20).expect("msgs");
    let cog = analyze_session_messages(&target.session_id, &msgs, &settings)
        .expect("cognitive via local_agent");
    assert!(cog.fallback_notice.is_none());
    assert_eq!(cog.clusters.len(), 1);
    assert_eq!(cog.clusters[0].topic_title, "报价与交期核定");

    std::env::remove_var("WESLACK_CONFIG");
    std::env::remove_var("WESLACK_AGENT_CLAUDE_BIN");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn local_llama_server_runtime_probe_and_managed_lifecycle_work() {
    let _guard = ENV_LOCK.lock().expect("env lock");
    let dir = temp_dir("llama-rt");
    let models_dir = dir.join("models");
    fs::create_dir_all(&models_dir).expect("models dir");
    let fake_gguf = models_dir.join("qwen2.5-7b-q4_k_m.gguf");
    fs::write(&fake_gguf, vec![0u8; 4096]).expect("write fake gguf");

    let fake_llama = dir.join("mock-llama-server.sh");
    fs::write(&fake_llama, "#!/bin/sh\nsleep 30\n").expect("write mock llama");
    fs::set_permissions(&fake_llama, fs::Permissions::from_mode(0o755)).expect("chmod");
    let state_path = dir.join("llama-state.json");

    std::env::set_var("WESLACK_LLAMA_SERVER_BIN", &fake_llama);
    std::env::set_var("WESLACK_MODELS_DIR", &models_dir);
    std::env::set_var("WESLACK_LLAMA_STATE_PATH", &state_path);

    let cfg = load_provider_config(None);
    let probed = probe_local_inference_runtime(&cfg);
    assert_eq!(probed["llama_server_installed"], json!(true));
    assert_eq!(probed["gguf_models"].as_array().map(|a| a.len()), Some(1));

    let started = control_local_llama_server("start", None, 18088, &cfg).expect("start mock llama");
    assert_eq!(started["ok"], json!(true));
    assert_eq!(started["runtime"]["managed_running"], json!(true));

    let stopped = control_local_llama_server("stop", None, 18088, &cfg).expect("stop mock llama");
    assert_eq!(stopped["ok"], json!(true));
    assert_eq!(stopped["runtime"]["managed_running"], json!(false));

    std::env::remove_var("WESLACK_LLAMA_SERVER_BIN");
    std::env::remove_var("WESLACK_MODELS_DIR");
    std::env::remove_var("WESLACK_LLAMA_STATE_PATH");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn hardware_pod_enforces_family_lock_whitelist_and_visual_title_interlock() {
    let _guard = ENV_LOCK.lock().expect("env lock");
    let dir = temp_dir("hw-pod");
    let db_path = dir.join("weslack.db");
    let secret_path = dir.join("pod.key");
    let serial_mock = dir.join("esp32-serial.jsonl");

    let mut store = HybridStore::open(&db_path).expect("open store");
    seed_demo_workspace(&mut store).expect("seed demo");
    let sessions = store.list_sessions().expect("sessions");
    let work_session = sessions
        .iter()
        .find(|s| s.whitelisted && !s.blacklisted && s.circle != CircleTier::FamilyInner)
        .expect("work session")
        .clone();
    let family_session = match sessions.iter().find(|s| s.circle == CircleTier::FamilyInner) {
        Some(f) => f.clone(),
        None => {
            let other = sessions
                .iter()
                .find(|s| s.session_id != work_session.session_id)
                .expect("second demo session")
                .clone();
            store
                .set_session_circle(&other.session_id, CircleTier::FamilyInner, Some(true))
                .expect("mark family_inner");
            other
        }
    };

    // Ensure family session is whitelisted to prove FamilyInner physical lock still blocks even if whitelisted
    store
        .set_session_whitelist(&family_session.session_id, true)
        .expect("whitelist family");

    std::env::set_var("WESLACK_NO_OSASCRIPT", "1");
    std::env::set_var("WESLACK_POD_SECRET_PATH", &secret_path);
    std::env::set_var("WESLACK_POD_SERIAL_MOCK", &serial_mock);

    // 1. Title normalization handles group member counts
    assert_eq!(
        normalize_title_for_interlock("华东具身智能研发总监寻访群 (14)"),
        "华东具身智能研发总监寻访群"
    );
    assert!(titles_match_interlock(
        &work_session.title,
        &format!("{} (18)", work_session.title)
    ));

    // 2. FamilyInner session is strictly rejected
    let fam_err = rehearse_or_dispatch_pod(
        &db_path,
        &store,
        &family_session.session_id,
        Some("晚上回家吃饭"),
        None,
        false,
        false,
        true,
    );
    assert!(fam_err.is_err(), "FamilyInner must never be allowed on hardware pod");

    // 3. Mismatched window title blocks USB serial write completely
    std::env::set_var("WESLACK_MOCK_WECHAT_WINDOW_TITLE", "完全不相关的其他客户群 (8)");
    let mismatch = rehearse_or_dispatch_pod(
        &db_path,
        &store,
        &work_session.session_id,
        Some("按确认报价安排"),
        None,
        true,
        false,
        true,
    )
    .expect("rehearse mismatch returns audited blocked receipt");
    assert!(!mismatch.interlock.passed);
    assert!(!mismatch.usb_dispatched);
    assert!(!serial_mock.exists(), "mismatched title must NEVER write USB serial frame");

    // 4. Matching window title passes interlock, signs HMAC-SHA256, and writes weslack-hid/v1 frame
    std::env::set_var(
        "WESLACK_MOCK_WECHAT_WINDOW_TITLE",
        format!("{} (14)", work_session.title),
    );
    let matched = rehearse_or_dispatch_pod(
        &db_path,
        &store,
        &work_session.session_id,
        Some("您好，报价单已按最新口径确认，稍后发出。"),
        None,
        true,
        false,
        true,
    )
    .expect("matched dispatch");
    assert!(matched.interlock.passed);
    assert!(matched.usb_dispatched);
    assert_eq!(matched.protocol, "weslack-hid/v1");
    assert_eq!(matched.hmac_sha256.len(), 64);
    assert!(matched.reading_delay_ms >= 1500);
    let serial_content = fs::read_to_string(&serial_mock).expect("serial frame written");
    assert!(serial_content.contains("\"protocol\":\"weslack-hid/v1\""));
    assert!(serial_content.contains("\"interlock_passed\":true"));

    let status = hardware_pod_status(&db_path);
    assert_eq!(status["mode"], json!("usb_ready"));
    assert_eq!(status["hourly_used"], json!(1));
    assert!(status["recent_receipts"].as_array().map(|a| a.len()).unwrap_or(0) >= 2);

    std::env::remove_var("WESLACK_MOCK_WECHAT_WINDOW_TITLE");
    std::env::remove_var("WESLACK_POD_SERIAL_MOCK");
    std::env::remove_var("WESLACK_POD_SECRET_PATH");
    std::env::remove_var("WESLACK_NO_OSASCRIPT");
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(target_os = "macos")]
#[test]
fn macos_real_apple_vision_ocr_interlock_reads_rendered_chinese_header_png() {
    let _guard = ENV_LOCK.lock().expect("env lock");
    let home = std::env::var("HOME").unwrap_or_default();
    let ocr_bin = PathBuf::from(&home).join(".weslack/bin/weslack-ocr-macos");
    if !ocr_bin.is_file() {
        return;
    }

    let dir = temp_dir("vision-interlock");
    let png_path = dir.join("wechat-header.png");
    let swift_script = dir.join("render-header.swift");
    fs::write(
        &swift_script,
        r#"import AppKit
let args = CommandLine.arguments
let outPath = args[1]
let text = args[2] as NSString
let size = NSSize(width: 720, height: 96)
let img = NSImage(size: size)
img.lockFocus()
NSColor.white.setFill()
NSRect(origin: .zero, size: size).fill()
let attrs: [NSAttributedString.Key: Any] = [
    .font: NSFont.systemFont(ofSize: 34, weight: .semibold),
    .foregroundColor: NSColor.black
]
text.draw(at: NSPoint(x: 24, y: 26), withAttributes: attrs)
img.unlockFocus()
if let tiff = img.tiffRepresentation,
   let rep = NSBitmapImageRep(data: tiff),
   let png = rep.representation(using: .png, properties: [:]) {
    try png.write(to: URL(fileURLWithPath: outPath))
}
"#,
    )
    .expect("write swift renderer");

    let render_ok = std::process::Command::new("/usr/bin/swift")
        .arg(&swift_script)
        .arg(&png_path)
        .arg("华东具身智能研发总监寻访群 (12)")
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !render_ok || !png_path.is_file() {
        let _ = fs::remove_dir_all(&dir);
        return;
    }

    std::env::set_var("WESLACK_MOCK_WECHAT_HEADER_IMAGE", &png_path);
    let report = weslack_core::hardware_pod::verify_wechat_window_interlock("华东具身智能研发总监寻访群");
    std::env::remove_var("WESLACK_MOCK_WECHAT_HEADER_IMAGE");

    assert!(
        report.passed,
        "Apple Vision OCR should read rendered Chinese header PNG and pass interlock (observed: {:?}, reason: {})",
        report.observed_title,
        report.reason
    );
    assert_eq!(report.ocr_engine, "macos-vision-ocr");
    let _ = fs::remove_dir_all(&dir);
}
