use serde_json::json;

use weslack_core::agent_acp::{option_by_kind, permission_category};

/// 「本会话总是允许」依赖稳定的工具类别：优先 toolCall.kind，其次标题首词。
#[test]
fn permission_category_derives_stable_key() {
    let with_kind = json!({ "toolCall": { "kind": "execute", "title": "Running: ls" } });
    assert_eq!(permission_category(&with_kind), "execute");

    let title_only = json!({ "toolCall": { "title": "Bash: cat note.txt" } });
    assert_eq!(permission_category(&title_only), "Bash");

    let empty = json!({});
    assert_eq!(permission_category(&empty), "tool");
}

/// 决定必须落在 agent 真正提供的 optionId 上：不能凭空造 id，也不能在缺失时默认放行。
#[test]
fn option_by_kind_maps_acp_kinds_and_falls_back_to_id_prefix() {
    let standard = vec![
        json!({ "optionId": "once-1", "kind": "allow_once" }),
        json!({ "optionId": "always-1", "kind": "allow_always" }),
        json!({ "optionId": "reject-1", "kind": "reject_once" }),
    ];
    assert_eq!(
        option_by_kind(&standard, &["allow_always"]).as_deref(),
        Some("always-1")
    );
    assert_eq!(
        option_by_kind(&standard, &["allow_once"]).as_deref(),
        Some("once-1")
    );
    assert_eq!(
        option_by_kind(&standard, &["reject_once"]).as_deref(),
        Some("reject-1")
    );
    // agent 只给逐次选项时，「总是允许」不能退化成 reject。
    let once_only = vec![
        json!({ "optionId": "once-1", "kind": "allow_once" }),
        json!({ "optionId": "reject-1", "kind": "reject_once" }),
    ];
    assert_eq!(option_by_kind(&once_only, &["allow_always"]), None);

    // 缺 kind 时按 optionId 前缀兜底（部分 agent 只给名字）。
    let no_kind = vec![
        json!({ "optionId": "allow_once_now" }),
        json!({ "optionId": "reject_once" }),
    ];
    assert_eq!(
        option_by_kind(&no_kind, &["allow_once"]).as_deref(),
        Some("allow_once_now")
    );
    assert_eq!(
        option_by_kind(&no_kind, &["reject_once"]).as_deref(),
        Some("reject_once")
    );

    // 空选项集合必须明确返回 None，由调用方报错而不是默默放行。
    assert_eq!(option_by_kind(&[], &["allow_once"]), None);
}
