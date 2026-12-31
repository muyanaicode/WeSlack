//! Wave 2 · P1-1 验收集成测试：
//! 1. 三目录物理只读 / 独立导出写拦截（含 `..` 与软链逃逸 fail-closed）；
//! 2. OpenAI `/v1/responses` 解析器与空响应兜底、纯文本模型视觉灰置；
//! 3. `daily_token_limit` 79% / 80% / 100% 精确边界与 Tier 1/0 硬熔断降级；
//! 4. `window_tracker` 跟随节流与 `<= 4px` 坐标误差/防抖计算；
//! 5. 常驻快捷三键、清空对话与预置 Excel/PI 技能闭环。

use rusqlite::Connection;
use serde_json::json;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use weslack_core::agent_acp::validate_workspace_write_path;
use weslack_core::ai_metering::{
    check_cloud_budget_gate, get_daily_token_status, init_metering_schema, record_ai_usage,
    set_daily_token_limit, AiUsageInput,
};
use weslack_core::deep_analysis::parse_openai_responses_value;
use weslack_core::living_brain::{ensure_living_brain_bootstrapped, resolve_skills_dir};
use weslack_core::local_runtime::{call_tiered_json, TieredPrivacyScope};
use weslack_core::models::{ApiProtocolMode, ProviderProtocol, ProviderSlotId, RawChatMessage, Rect};
use weslack_core::provider_config::{
    is_text_only_model_hint, to_public_settings, update_provider_config_at, StoredProviderConfig,
    StoredProviderSlot, StoredProviderSlots,
};
use weslack_core::rpc::dispatch_rpc;
use weslack_core::skills_registry::match_skills_for_text_with_extra;
use weslack_core::storage::HybridStore;
use weslack_core::window_tracker::{
    compute_sidecar_snap, should_apply_snap_update, snap_rect_delta_px, SNAP_DELTA_THRESHOLD_PX,
    SNAP_FOLLOW_THROTTLE_MS,
};

struct TempDirGuard {
    dir: PathBuf,
}

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "weslack-p1-1-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self { dir }
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn p1_1_three_dir_write_guard_blocks_readonly_traversal_and_symlinks_fail_closed() {
    let tmp = TempDirGuard::new("write-guard");
    let catalog_dir = tmp.dir.join("01-product-catalog");
    let template_dir = tmp.dir.join("02-pi-templates");
    let export_dir = tmp.dir.join("03-exports");
    let outside_dir = tmp.dir.join("04-unrelated");
    std::fs::create_dir_all(&catalog_dir).unwrap();
    std::fs::create_dir_all(&template_dir).unwrap();
    std::fs::create_dir_all(&export_dir).unwrap();
    std::fs::create_dir_all(&outside_dir).unwrap();

    let readonly_dirs = vec![catalog_dir.clone(), template_dir.clone()];

    // 1. 直接写产品资料/价格表目录 -> 100% 拒绝
    let err_cat = validate_workspace_write_path(
        &catalog_dir.join("price-2026.xlsx"),
        &readonly_dirs,
        &export_dir,
    )
    .expect_err("must block write to product_catalog_dir");
    assert!(err_cat.contains("只读"), "expected clear Chinese hint, got: {err_cat}");

    // 2. 直接写 PI/报价单模板目录（含尚未创建的子目录）-> 100% 拒绝
    let err_tpl = validate_workspace_write_path(
        &template_dir.join("nested/PI-template.xlsx"),
        &readonly_dirs,
        &export_dir,
    )
    .expect_err("must block write to quote_template_dir");
    assert!(err_tpl.contains("只读"), "expected clear Chinese hint, got: {err_tpl}");

    // 3. 通过 `..` 从导出目录穿越到只读目录 -> 100% 拒绝
    let traversal = export_dir.join("../01-product-catalog/overwrite.csv");
    assert!(
        validate_workspace_write_path(&traversal, &readonly_dirs, &export_dir).is_err(),
        "must block .. traversal into readonly dir"
    );

    // 4. 通过 `..` 穿越到导出目录之外 -> 100% 拒绝
    let outside_traversal = export_dir.join("../04-unrelated/leak.xlsx");
    assert!(
        validate_workspace_write_path(&outside_traversal, &readonly_dirs, &export_dir).is_err(),
        "must block writes outside export_output_dir"
    );

    // 5. 软链逃逸测试（Unix）：在 export_dir 内建指向只读目录和只读新文件的软链 -> 100% 拒绝
    #[cfg(unix)]
    {
        let symlink_dir = export_dir.join("sneaky-link-dir");
        std::os::unix::fs::symlink(&catalog_dir, &symlink_dir).unwrap();
        let via_symlink_dir = symlink_dir.join("sub/hijack.xlsx");
        let err_sym = validate_workspace_write_path(&via_symlink_dir, &readonly_dirs, &export_dir)
            .expect_err("must block symlink directory escape into readonly dir");
        assert!(err_sym.contains("只读"), "expected readonly error, got: {err_sym}");

        // 悬空符号链接指向模板目录里尚不存在的文件 -> 必须 100% 拒绝
        let dangling_link = export_dir.join("dangling-pi.xlsx");
        std::os::unix::fs::symlink(template_dir.join("new-template.xlsx"), &dangling_link).unwrap();
        assert!(
            validate_workspace_write_path(&dangling_link, &readonly_dirs, &export_dir).is_err(),
            "must block dangling symlink pointing into quote_template_dir"
        );
    }

    // 6. 写入 export_output_dir 内（含尚未创建的子目录）-> 放行并返回规范路径
    let ok_path = validate_workspace_write_path(
        &export_dir.join("2026-12/PI-Acme-001.xlsx"),
        &readonly_dirs,
        &export_dir,
    )
    .expect("must allow write inside export_output_dir");
    let canon_export = std::fs::canonicalize(&export_dir).unwrap();
    assert!(ok_path.starts_with(&canon_export));
    assert!(ok_path.ends_with("2026-12/PI-Acme-001.xlsx"));
}

#[test]
fn p1_1_responses_api_parser_handles_real_payloads_and_empty_fallback() {
    // 1. 真实 Responses JSON（嵌套 output[].content[].text + usage 细节）
    let real_payload = json!({
        "id": "resp_01abc",
        "object": "response",
        "status": "completed",
        "output": [
            {
                "id": "rs_1",
                "type": "reasoning",
                "summary": []
            },
            {
                "id": "msg_1",
                "type": "message",
                "role": "assistant",
                "content": [
                    {
                        "type": "output_text",
                        "text": "{\"reply\":\"已核对报价，下午发您确认\"}"
                    }
                ]
            }
        ],
        "usage": {
            "input_tokens": 1280,
            "output_tokens": 145,
            "input_tokens_details": { "cached_tokens": 640 },
            "output_tokens_details": { "reasoning_tokens": 40 }
        }
    });
    let (content, truncated, usage) = parse_openai_responses_value(&real_payload);
    assert_eq!(content, "{\"reply\":\"已核对报价，下午发您确认\"}");
    assert!(!truncated);
    assert_eq!(usage.input_tokens, 1280);
    assert_eq!(usage.output_tokens, 145);
    assert_eq!(usage.cache_read_tokens, 640);
    assert_eq!(usage.reasoning_tokens, 40);

    // 2. 顶层 output_text + incomplete 截断标记
    let incomplete_payload = json!({
        "status": "incomplete",
        "incomplete_details": { "reason": "max_output_tokens" },
        "output_text": "{\"summary\":\"partial\"}",
        "usage": { "input_tokens": 500, "output_tokens": 300 }
    });
    let (inc_text, inc_trunc, inc_usage) = parse_openai_responses_value(&incomplete_payload);
    assert_eq!(inc_text, "{\"summary\":\"partial\"}");
    assert!(inc_trunc);
    assert_eq!(inc_usage.input_tokens, 500);
    assert_eq!(inc_usage.output_tokens, 300);

    // 3. 空响应兜底（不崩溃，返回空字符串供上层触发降级或提示）
    for empty_val in [json!({}), json!({"output": []}), json!({"output": [{"type": "message", "content": []}]})] {
        let (empty_text, empty_trunc, empty_usage) = parse_openai_responses_value(&empty_val);
        assert!(empty_text.is_empty());
        assert!(!empty_trunc);
        assert_eq!(empty_usage.input_tokens, 0);
        assert_eq!(empty_usage.output_tokens, 0);
    }

    // 4. 配置持久化 api_protocol + 纯文本模型自动关闭 vision_enabled
    let tmp = TempDirGuard::new("provider-proto");
    let cfg_path = tmp.dir.join("config.json");
    let saved = update_provider_config_at(
        &cfg_path,
        &json!({
            "active": "byok",
            "providers": {
                "byok": {
                    "type": "openai",
                    "base_url": "https://api.deepseek.com/v1",
                    "model": "deepseek-chat",
                    "api_protocol": "responses",
                    "vision_enabled": true
                }
            }
        }),
        None,
    )
    .expect("save provider config");
    assert!(is_text_only_model_hint("deepseek-chat"));
    assert!(!is_text_only_model_hint("gpt-4o"));
    assert_eq!(saved.providers.byok.api_protocol, ApiProtocolMode::Responses);
    assert!(!saved.providers.byok.vision_enabled, "text-only deepseek-chat must force vision_enabled=false");
    let pub_view = to_public_settings(&saved);
    assert_eq!(pub_view.providers.byok.api_protocol, ApiProtocolMode::Responses);
    assert!(!pub_view.providers.byok.vision_enabled);
}

#[test]
fn p1_1_daily_token_limit_boundaries_79_80_100_and_hard_circuit_breaker() {
    let conn = Connection::open_in_memory().unwrap();
    init_metering_schema(&conn).unwrap();

    let now_ts = chrono::Utc::now().timestamp();
    set_daily_token_limit(&conn, Some(1000), now_ts).unwrap();

    // 前一天消耗（不应计入今日自然日）
    record_ai_usage(
        &conn,
        &AiUsageInput {
            execution_id: "yesterday-heavy".into(),
            provider: "openai".into(),
            model: "gpt-4o".into(),
            billing_mode: "api_key".into(),
            currency: "USD".into(),
            input_tokens: 9000,
            output_tokens: 1000,
            created_at_ts: now_ts - 90_000,
            ..AiUsageInput::default()
        },
    )
    .unwrap();

    // 本机零外泄免费调用（不应挤占云端每日限额）
    record_ai_usage(
        &conn,
        &AiUsageInput {
            execution_id: "today-local-free".into(),
            provider: "local_loopback".into(),
            model: "qwen3-8b".into(),
            billing_mode: "local_free".into(),
            currency: "USD".into(),
            input_tokens: 5000,
            output_tokens: 500,
            created_at_ts: now_ts,
            ..AiUsageInput::default()
        },
    )
    .unwrap();

    // 边界 1：79% (790 / 1000) -> normal
    record_ai_usage(
        &conn,
        &AiUsageInput {
            execution_id: "today-79".into(),
            provider: "openai".into(),
            model: "gpt-4o".into(),
            billing_mode: "api_key".into(),
            currency: "USD".into(),
            input_tokens: 700,
            output_tokens: 90,
            created_at_ts: now_ts,
            ..AiUsageInput::default()
        },
    )
    .unwrap();
    let s79 = get_daily_token_status(&conn, now_ts).unwrap();
    assert_eq!(s79.today_tokens_used, 790);
    assert_eq!(s79.daily_token_limit, Some(1000));
    assert!((s79.usage_ratio - 0.79).abs() < 1e-6);
    assert_eq!(s79.warning_level, "normal");
    assert!(!s79.cloud_blocked);
    assert!(check_cloud_budget_gate(&conn, 0.01, now_ts).unwrap().allowed);

    // 边界 2：80% (800 / 1000) -> amber_80（尚未熔断）
    record_ai_usage(
        &conn,
        &AiUsageInput {
            execution_id: "today-80".into(),
            provider: "openai".into(),
            model: "gpt-4o".into(),
            billing_mode: "api_key".into(),
            currency: "USD".into(),
            input_tokens: 10,
            output_tokens: 0,
            created_at_ts: now_ts,
            ..AiUsageInput::default()
        },
    )
    .unwrap();
    let s80 = get_daily_token_status(&conn, now_ts).unwrap();
    assert_eq!(s80.today_tokens_used, 800);
    assert!((s80.usage_ratio - 0.80).abs() < 1e-6);
    assert_eq!(s80.warning_level, "amber_80");
    assert!(!s80.cloud_blocked);
    assert!(check_cloud_budget_gate(&conn, 0.01, now_ts).unwrap().allowed);

    // 边界 3：100% (1000 / 1000) -> blocked_100 硬熔断
    record_ai_usage(
        &conn,
        &AiUsageInput {
            execution_id: "today-100".into(),
            provider: "openai".into(),
            model: "gpt-4o".into(),
            billing_mode: "api_key".into(),
            currency: "USD".into(),
            input_tokens: 150,
            output_tokens: 50,
            created_at_ts: now_ts,
            ..AiUsageInput::default()
        },
    )
    .unwrap();
    let s100 = get_daily_token_status(&conn, now_ts).unwrap();
    assert_eq!(s100.today_tokens_used, 1000);
    assert!((s100.usage_ratio - 1.0).abs() < 1e-6);
    assert_eq!(s100.warning_level, "blocked_100");
    assert!(s100.cloud_blocked);

    let gate = check_cloud_budget_gate(&conn, 0.01, now_ts).unwrap();
    assert!(!gate.allowed);
    assert!(gate.degraded_reason.unwrap_or_default().contains("每日上限"));

    // 验证 call_tiered_json 在 blocked_100 时硬熔断，绝不向远端 BYOK 发起请求（自动降级 Tier 1/0）
    let byok_cfg = StoredProviderConfig {
        active: ProviderSlotId::Byok,
        providers: StoredProviderSlots {
            local: StoredProviderSlot {
                provider_type: ProviderProtocol::Ollama,
                base_url: String::new(),
                model: "local-rule-v2".into(),
                api_key: String::new(),
                api_key_env: String::new(),
                api_protocol: ApiProtocolMode::ChatCompletions,
                vision_enabled: false,
            },
            byok: StoredProviderSlot {
                provider_type: ProviderProtocol::Openai,
                base_url: "https://blocked-should-never-connect.invalid/v1".into(),
                model: "gpt-4o".into(),
                api_key: "sk-test".into(),
                api_key_env: String::new(),
                api_protocol: ApiProtocolMode::Responses,
                vision_enabled: false,
            },
            cloud: StoredProviderSlot {
                provider_type: ProviderProtocol::Openai,
                base_url: String::new(),
                model: String::new(),
                api_key: String::new(),
                api_key_env: String::new(),
                api_protocol: ApiProtocolMode::ChatCompletions,
                vision_enabled: false,
            },
        },
        crm_connector: Default::default(),
    };
    let tiered = call_tiered_json(
        Some(&conn),
        &byok_cfg,
        TieredPrivacyScope::StandardAllowConfiguredCloud,
        "test_hard_cap",
        "system",
        "user",
        128,
    );
    if let Some(res) = tiered {
        assert!(!res.leaves_computer, "hard cap must never hit cloud tier 2");
        assert!(res.tier <= 1, "must downgrade to tier 1 or 0");
    }
}

#[test]
fn p1_1_window_tracker_throttle_and_snap_geometry_within_4px() {
    assert!(
        (1000..=1200).contains(&SNAP_FOLLOW_THROTTLE_MS),
        "follow throttle should be 1000..=1200ms, got {SNAP_FOLLOW_THROTTLE_MS}"
    );
    assert!(SNAP_DELTA_THRESHOLD_PX <= 4);

    let screen = Rect { x: 0, y: 25, width: 1512, height: 945 };
    let wechat = Rect { x: 100, y: 80, width: 820, height: 760 };
    let plan = compute_sidecar_snap(Some(wechat), true, screen, 440, 6, false, "test-driver");
    assert!(plan.target_detected);
    assert!(plan.should_show_sidecar);
    assert_eq!(plan.snapped_edge, "right");
    let expected_x = wechat.x + wechat.width + 6;
    assert!((plan.sidecar_rect.x - expected_x).abs() <= 4);
    assert!((plan.sidecar_rect.y - wechat.y).abs() <= 4);
    assert_eq!(plan.sidecar_rect.width, 440);

    // 微信轻微抖动 <= 4px 不触发重定位；移动 > 4px 立刻触发跟随
    let jittered = Rect { x: plan.sidecar_rect.x + 3, y: plan.sidecar_rect.y - 2, ..plan.sidecar_rect };
    assert_eq!(snap_rect_delta_px(&plan.sidecar_rect, &jittered), 3);
    assert!(!should_apply_snap_update(Some(&plan.sidecar_rect), &jittered, SNAP_DELTA_THRESHOLD_PX));

    let moved = Rect { x: plan.sidecar_rect.x + 28, y: plan.sidecar_rect.y + 12, ..plan.sidecar_rect };
    assert!(should_apply_snap_update(Some(&plan.sidecar_rect), &moved, SNAP_DELTA_THRESHOLD_PX));
}

#[test]
fn p1_1_preset_skills_quick_actions_clear_chat_and_rpc_meter_roundtrip() {
    let tmp = TempDirGuard::new("rpc-roundtrip");
    let db_path = tmp.dir.join("weslack.db");
    let mut store = HybridStore::open(&db_path).expect("open store");
    let now_ts = chrono::Utc::now().timestamp();

    // 1. 预置 Excel 订单整理 & 按模板出 PI 报价单技能
    ensure_living_brain_bootstrapped(&store, now_ts).unwrap();
    let skills_dir = resolve_skills_dir(&store);
    assert!(skills_dir.join("order-to-excel/SKILL.md").is_file());
    assert!(skills_dir.join("pi-template-filler/SKILL.md").is_file());

    let matched_excel = match_skills_for_text_with_extra("帮我把订单整理成 Excel 表格", &[skills_dir.clone()], 3);
    assert!(
        matched_excel.iter().any(|s| s.skill_id == "order-to-excel"),
        "expected order-to-excel skill match, got: {:?}",
        matched_excel
    );
    let matched_pi = match_skills_for_text_with_extra("按模板出 PI 报价单", &[skills_dir], 3);
    assert!(
        matched_pi.iter().any(|s| s.skill_id == "pi-template-filler"),
        "expected pi-template-filler skill match, got: {:?}",
        matched_pi
    );

    // 2. 注入会话消息并测试快捷三键（summarize / suggest_reply / extract_order）
    store
        .upsert_session("sess-sales-01", "外贸客户-Acme", false, 2, true, false)
        .unwrap();
    store
        .ingest_raw_message(
            &RawChatMessage {
                message_id: "m-1".into(),
                session_id: "sess-sales-01".into(),
                session_title: "外贸客户-Acme".into(),
                sender_id: "u-acme".into(),
                sender_name: "Alice".into(),
                timestamp: now_ts - 120,
                msg_type: "text".into(),
                content: "Please send PI for 500 pcs Model-X, USD 12 each, ship by Friday.".into(),
                quoted_sender: None,
                quoted_preview: None,
                transcript: None,
                source_channel: "wechat_vault".into(),
            },
            None,
        )
        .unwrap();
    drop(store);

    // 保存日限额并核对 RPC 返回
    let save_lim = dispatch_rpc(&db_path, "save_daily_token_limit", &json!({ "daily_token_limit": 50000 }));
    assert_eq!(save_lim["ok"], json!(true));
    assert_eq!(save_lim["data"]["daily_token_meter"]["daily_token_limit"], json!(50000));
    assert_eq!(save_lim["data"]["daily_token_meter"]["warning_level"], json!("normal"));

    let meter = dispatch_rpc(&db_path, "get_daily_token_meter", &json!({}));
    assert_eq!(meter["ok"], json!(true));
    assert_eq!(meter["data"]["daily_token_limit"], json!(50000));

    // 快捷三键：总结 / 回复建议 / 提取订单
    let sum_res = dispatch_rpc(
        &db_path,
        "personal_agent_turn",
        &json!({ "message": "总结", "session_id": "sess-sales-01", "quick_action": "summarize" }),
    );
    assert_eq!(sum_res["ok"], json!(true));
    assert!(sum_res["data"]["reply_text"].as_str().unwrap_or("").contains("外贸客户-Acme"));

    let reply_res = dispatch_rpc(
        &db_path,
        "personal_agent_turn",
        &json!({ "message": "回复建议", "session_id": "sess-sales-01", "quick_action": "suggest_reply" }),
    );
    assert_eq!(reply_res["ok"], json!(true));
    assert!(
        reply_res["data"]["dual_reply_bundle"]["strategies"]
            .as_array()
            .map(|a| a.len() == 2)
            .unwrap_or(false),
        "quick suggest_reply must return dual_reply_bundle with 2 strategies"
    );

    let extract_res = dispatch_rpc(
        &db_path,
        "personal_agent_turn",
        &json!({ "message": "提取订单", "session_id": "sess-sales-01", "quick_action": "extract_order" }),
    );
    assert_eq!(extract_res["ok"], json!(true));
    assert_eq!(extract_res["data"]["route"], json!("deep_delegate"));

    // 清空对话 RPC 仅清临时对话气泡，不动原始消息
    let clear_res = dispatch_rpc(&db_path, "clear_agent_chat_turns", &json!({ "chat_id": "chat-chief-of-staff" }));
    assert_eq!(clear_res["ok"], json!(true));
}
