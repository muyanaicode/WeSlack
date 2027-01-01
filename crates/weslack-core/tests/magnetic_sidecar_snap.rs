use weslack_core::models::{AppSettings, Rect};
use weslack_core::window_tracker::{
    compute_sidecar_snap_adaptive, is_wechat_owner_name, pick_display_for_rect,
    select_wechat_main_window, should_apply_snap_update, DesktopWindowCandidate,
    SNAP_DELTA_THRESHOLD_PX,
};

#[test]
fn selects_real_wechat_main_window_and_excludes_input_method_and_dummies() {
    let candidates = vec![
        DesktopWindowCandidate {
            owner: "微信输入法".to_string(),
            title: "候选栏".to_string(),
            layer: 0,
            onscreen: true,
            rect: Rect { x: 200, y: 200, width: 900, height: 700 },
        },
        DesktopWindowCandidate {
            owner: "微信".to_string(),
            title: "".to_string(),
            layer: 0,
            onscreen: false,
            rect: Rect { x: 0, y: 456, width: 500, height: 500 },
        },
        DesktopWindowCandidate {
            owner: "微信".to_string(),
            title: "".to_string(),
            layer: 0,
            onscreen: true,
            rect: Rect { x: 1470, y: 0, width: 2560, height: 30 },
        },
        DesktopWindowCandidate {
            owner: "微信".to_string(),
            title: "微信".to_string(),
            layer: 0,
            onscreen: true,
            rect: Rect { x: 595, y: 271, width: 280, height: 380 },
        },
        DesktopWindowCandidate {
            owner: "微信".to_string(),
            title: "微信".to_string(),
            layer: 0,
            onscreen: false,
            rect: Rect { x: 196, y: 33, width: 1020, height: 834 },
        },
    ];

    assert!(!is_wechat_owner_name("微信输入法"));
    assert!(is_wechat_owner_name("微信"));
    assert!(is_wechat_owner_name("WeChat"));

    let chosen = select_wechat_main_window(&candidates).expect("must find main WeChat window");
    assert_eq!(chosen.rect, Rect { x: 196, y: 33, width: 1020, height: 834 });
    assert_eq!(chosen.title, "微信");
}

#[test]
fn multi_monitor_picks_correct_display_and_snaps_zero_overlap() {
    let laptop = Rect { x: 0, y: 33, width: 1470, height: 923 };
    let external = Rect { x: 1470, y: 0, width: 2560, height: 1440 };
    let displays = [laptop, external];

    // 微信拖到外接 2K 屏
    let wechat_ext = Rect { x: 1620, y: 80, width: 1120, height: 900 };
    let screen = pick_display_for_rect(&displays, wechat_ext, laptop);
    assert_eq!(screen, external);

    let plan = compute_sidecar_snap_adaptive(
        Some(wechat_ext),
        true,
        screen,
        420,
        380,
        4,
        true,
        "macos-cg-window-observer",
    );
    assert!(plan.target_detected);
    assert!(plan.should_show_sidecar);
    assert_eq!(plan.snapped_edge, "right");
    assert_eq!(plan.sidecar_rect.x, 1620 + 1120 + 4);
    assert_eq!(plan.sidecar_rect.y, 80);
    assert_eq!(plan.sidecar_rect.width, 420);
    assert_eq!(plan.sidecar_rect.height, 900);

    // 微信贴近外接屏右边缘 -> 自动切左侧贴靠，零重叠
    let wechat_far_right = Rect { x: 2850, y: 60, width: 1100, height: 880 };
    let plan_left = compute_sidecar_snap_adaptive(
        Some(wechat_far_right),
        true,
        external,
        420,
        380,
        4,
        true,
        "macos-cg-window-observer",
    );
    assert_eq!(plan_left.snapped_edge, "left");
    assert_eq!(plan_left.sidecar_rect.x, 2850 - 4 - 420);
    assert_eq!(plan_left.sidecar_rect.width, 420);
}

#[test]
fn narrow_laptop_adaptive_width_and_never_hides_when_unfocused() {
    let laptop = Rect { x: 0, y: 33, width: 1470, height: 923 };
    // 右侧剩余 396px（介于 min 380 和 preferred 420 之间）-> 自适应收窄到 396px 零重叠
    let wechat_tight = Rect { x: 50, y: 33, width: 1020, height: 834 };
    let plan_tight = compute_sidecar_snap_adaptive(
        Some(wechat_tight),
        false, // 微信暂时不在前台，WeSlack 仍须保持可见
        laptop,
        420,
        380,
        4,
        true,
        "macos-cg-window-observer",
    );
    assert_eq!(plan_tight.snapped_edge, "right");
    assert_eq!(plan_tight.sidecar_rect.x, 50 + 1020 + 4);
    assert_eq!(plan_tight.sidecar_rect.width, 396);
    assert!(plan_tight.should_show_sidecar, "must not hide WeSlack while user interacts");

    // 两侧均不足 380px -> 紧贴剩余空间更大的一侧并按 380px 最小宽减少遮挡
    let wechat_center = Rect { x: 196, y: 33, width: 1020, height: 834 };
    let plan_clamped = compute_sidecar_snap_adaptive(
        Some(wechat_center),
        true,
        laptop,
        420,
        380,
        4,
        true,
        "macos-cg-window-observer",
    );
    assert_eq!(plan_clamped.snapped_edge, "right-clamped");
    assert_eq!(plan_clamped.sidecar_rect.x, 1470 - 380);
    assert_eq!(plan_clamped.sidecar_rect.width, 380);
    assert!(should_apply_snap_update(
        Some(&plan_tight.sidecar_rect),
        &plan_clamped.sidecar_rect,
        SNAP_DELTA_THRESHOLD_PX,
    ));
}

#[test]
fn legacy_settings_json_without_snap_key_defaults_to_enabled() {
    let legacy = r#"{
        "ingestion_mode": "wechat_vault",
        "staging_dir": ".weslack-data/staging",
        "llm_base_url": "https://api.deepseek.com/v1",
        "llm_model": "deepseek-chat",
        "llm_api_key_env": "DEEPSEEK_API_KEY",
        "embedding_dim": 64,
        "feishu_webhook_url": "",
        "notion_webhook_url": "",
        "always_on_top": true,
        "auto_snap_wechat": true,
        "current_user_aliases": ["@我"]
    }"#;
    let parsed: AppSettings = serde_json::from_str(legacy).expect("parse legacy settings");
    assert!(parsed.snap_to_wechat_right, "legacy settings with auto_snap_wechat=true should default snap_to_wechat_right=true");

    let explicit_off = legacy.replace(
        "\"auto_snap_wechat\": true,",
        "\"auto_snap_wechat\": false, \"snap_to_wechat_right\": false,",
    );
    let parsed_off: AppSettings = serde_json::from_str(&explicit_off).expect("parse explicit off");
    assert!(!parsed_off.snap_to_wechat_right);
}
