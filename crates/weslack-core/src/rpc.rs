use crate::agent_chat::{
    create_agent_chat, preview_agent_context, send_agent_chat_message,
};
use crate::agent_tasks::{
    agent_executors, approve_agent_task, complete_agent_task, dismiss_agent_task,
    refresh_agent_tasks, scan_actionable_events,
};
use crate::beeper_adapter::BeeperAdapter;
use crate::channels::{
    assign_span_to_channel, confirm_proposed_channel, normalize_customer_domain,
    rebuild_virtual_channels,
};
use crate::cloud_events;
use crate::cognitive::analyze_session_messages;
use crate::connectors::{
    build_cluster_webhook_payload, build_crm_quote_event_payload, build_dingtalk_todo_payload,
    build_feishu_todo_payload, build_im_brief_payload, build_notion_todo_payload,
    build_wecom_todo_payload, deliver_crm_quote_event, deliver_webhook_json,
};
use crate::daemon::{
    install_macos_app_launch_agent, install_macos_launch_agent, read_daemon_status, run_daemon_tick,
    uninstall_macos_app_launch_agent, uninstall_macos_launch_agent,
};
use crate::deep_analysis::analyze_text_with_usage;
use crate::degrade::VisualOcrDeduplicator;
use crate::demo_seed::seed_demo_workspace;
use crate::error::{Result, WeSlackError};
use crate::models::{
    ActionTodo, AnalysisEntry, AnchorType, AppSettings, ChannelAnchor, ChannelKind, CircleTier,
    ContactEntry, CrmQuoteSummary, MaterialAsset, MaterialKind, PersonalAgentPersona,
    ProactiveSettings, ProactiveStatus, RawChatMessage, SessionRoutingMode, TodoCategory,
    VirtualChannel, WatchSubscription, TRIAGE_INBOX_CHANNEL_ID,
};
use crate::proactive::{
    create_manual_reminder, evaluate_session_proactive_events, stage_material_for_send,
};
use crate::provider_config::{
    list_provider_presets, load_provider_config, resolve_crm_auth_credential, to_public_settings,
    update_provider_config,
};
use crate::storage::HybridStore;
use crate::temporal::compute_snooze_until;
use crate::vault_adapter::WechatVaultAdapter;
use crate::window_tracker::probe_desktop_wechat_snap;
use serde_json::{json, Value};
use std::path::Path;

/// 桌面 Tauri IPC 与本地验证预览服务共用的确定性 RPC 分发器。
pub fn dispatch_rpc(db_path: &Path, method: &str, params: &Value) -> Value {
    match execute_rpc(db_path, method, params) {
        Ok(data) => json!({ "ok": true, "data": data }),
        Err(err) => json!({
            "ok": false,
            "error": err.to_self_healing()
        }),
    }
}

fn execute_rpc(db_path: &Path, method: &str, params: &Value) -> Result<Value> {
    // 进程重启后 ACP 子进程不复存在：先把上次遗留的执行态收敛掉。
    crate::agent_acp::recover_once(db_path);
    let mut store = HybridStore::open_pooled(db_path)?;

    match method {
        "bootstrap" => {
            let mut sessions = store.list_sessions()?;
            let auto_seed = params.get("auto_seed").and_then(|v| v.as_bool()).unwrap_or(true);
            if sessions.is_empty() && auto_seed {
                seed_demo_workspace(&mut store)?;
                sessions = store.list_sessions()?;
            }
            let now_ts_boot = chrono::Utc::now().timestamp();
            let _ = crate::personal_brain::maybe_run_auto_hygiene(&mut store, now_ts_boot);
            let chief_chat = crate::personal_brain::ensure_chief_of_staff_chat(db_path).ok();
            let chief_chat_id = chief_chat
                .as_ref()
                .map(|c| c.chat_id.clone())
                .unwrap_or_else(|| crate::models::CHIEF_OF_STAFF_CHAT_ID.to_string());
            let chief_turns = store
                .list_agent_turns(&chief_chat_id, 60)
                .unwrap_or_default();
            let owner_voice_profile = crate::personal_brain::learn_owner_voice_profile(&store);
            let settings = store.load_settings()?;
            let active_sid = params
                .get("session_id")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| {
                    sessions
                        .iter()
                        .find(|s| s.whitelisted && !s.blacklisted)
                        .map(|s| s.session_id.clone())
                });

            let (clusters, messages) = match active_sid.as_deref() {
                Some(sid) => {
                    let cls = store.list_clusters(sid).unwrap_or_default();
                    let msgs = store.get_session_messages(sid, 100).unwrap_or_default();
                    (cls, msgs)
                }
                None => (Vec::new(), Vec::new()),
            };
            let todos = store.list_todos(active_sid.as_deref())?;
            let snap = probe_desktop_wechat_snap(390);
            let vault = build_vault_adapter(&settings);
            let vault_status = vault.status();
            let provider_cfg = load_provider_config(Some(&settings));
            let provider_settings = to_public_settings(&provider_cfg);
            let mut entries = store.list_analysis_entries("", 50)?;
            hydrate_entry_quotes(&store, &mut entries);
            let proactive_items = store.list_proactive_items(None, false, 60)?;
            let subscriptions = store.list_subscriptions()?;
            let materials = store.list_materials("", 60)?;
            let proactive_settings = store.load_proactive_settings()?;
            let daemon_status = read_daemon_status(db_path, &store);
            let proactive_rev = store.current_proactive_rev()?;
            let contacts = store.list_contacts()?;
            let mut channels = store.list_virtual_channels()?;
            if channels.len() <= 1 && sessions.iter().any(|s| s.whitelisted && !s.blacklisted) {
                channels = rebuild_virtual_channels(&mut store).unwrap_or(channels);
            }
            let active_channel_id = params
                .get("channel_id")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| {
                    channels
                        .iter()
                        .find(|c| c.channel_id == TRIAGE_INBOX_CHANNEL_ID && c.span_count > 0)
                        .map(|c| c.channel_id.clone())
                })
                .or_else(|| {
                    channels
                        .iter()
                        .find(|c| c.kind == ChannelKind::CustomerDeal && c.span_count > 0)
                        .map(|c| c.channel_id.clone())
                })
                .or_else(|| channels.first().map(|c| c.channel_id.clone()));
            let channel_spans = match active_channel_id.as_deref() {
                Some(cid) => store.list_channel_spans(cid, 80).unwrap_or_default(),
                None => Vec::new(),
            };
            let last_channel_op = store.latest_channel_bind_op().ok().flatten();
            let memory_profiles_raw = store
                .list_memory_profiles(None, "", true, 80)
                .unwrap_or_default();
            let memory_profiles: Vec<Value> =
                crate::memory::enrich_memory_profiles_batch(&store, &memory_profiles_raw);
            let extra_skills_dir = crate::living_brain::resolve_skills_dir(&store);
            let agent_skills =
                crate::skills_registry::discover_local_skills_with_extra(&[extra_skills_dir]);
            let provider_presets = list_provider_presets();
            let agent_persona = store.load_agent_persona().unwrap_or_default();
            let unified_counters = crate::ops_engine::compute_unified_counters(
                store.raw_conn(),
                now_ts_boot,
                true,
            )
            .ok();
            let daily_token_meter =
                crate::ai_metering::get_daily_token_status(store.raw_conn(), now_ts_boot).ok();
            Ok(json!({
                "sessions": sessions,
                "contacts": contacts,
                "channels": channels,
                "active_channel_id": active_channel_id,
                "channel_spans": channel_spans,
                "last_channel_op": last_channel_op,
                "active_session_id": active_sid,
                "clusters": clusters,
                "messages": messages,
                "todos": todos,
                "settings": settings,
                "provider_settings": provider_settings,
                "provider_presets": provider_presets,
                "agent_persona": agent_persona,
                "entries": entries,
                "proactive_items": proactive_items,
                "subscriptions": subscriptions,
                "materials": materials,
                "proactive_settings": proactive_settings,
                "daemon_status": daemon_status,
                "proactive_rev": proactive_rev,
                "unified_counters": unified_counters,
                "daily_token_meter": daily_token_meter,
                "agent_tasks": store.list_agent_tasks(30).unwrap_or_default(),
                "agent_chats": store.list_agent_chats(40).unwrap_or_default(),
                "chief_chat_id": chief_chat_id,
                "chief_turns": chief_turns,
                "owner_voice_profile": owner_voice_profile,
                "memory_profiles": memory_profiles,
                "agent_skills": agent_skills,
                "local_runtime": crate::local_runtime::probe_local_inference_runtime(&provider_cfg),
                "hardware_pod": crate::hardware_pod::hardware_pod_status(db_path),
                "snap": snap,
                "vault_status": vault_status,
                "total_indexed": store.total_whitelisted_messages()?
            }))
        }
        "apply_denoise_all" => {
            // 全量降噪：除黑名单与家人私密外，把所有本机会话纳入只读清洗。
            let sessions = store.list_sessions()?;
            let mut enabled = 0usize;
            let mut skipped = 0usize;
            for s in &sessions {
                let family_title = ["一家", "家人", "家族", "爸妈", "老婆", "老公", "儿子", "女儿", "宝贝"]
                    .iter()
                    .any(|k| s.title.contains(k));
                if s.blacklisted || s.circle == CircleTier::FamilyInner || family_title {
                    skipped += 1;
                    continue;
                }
                if !s.whitelisted {
                    store.set_session_whitelist(&s.session_id, true)?;
                    enabled += 1;
                }
            }
            Ok(json!({
                "enabled": enabled,
                "skipped": skipped,
                "sessions": store.list_sessions()?
            }))
        }
        "agent_tasks" => {
            let _ = refresh_agent_tasks(db_path);
            Ok(json!({ "tasks": store.list_agent_tasks(30)? }))
        }
        "agent_task_scan" => {
            let created = scan_actionable_events(&store)?;
            Ok(json!({
                "created": created.len(),
                "tasks": store.list_agent_tasks(30)?
            }))
        }
        "events_scan" => {
            let now_ts = chrono::Utc::now().timestamp();
            let events = crate::events::scan_business_events(&store, now_ts)?;
            let created = crate::events::persist_events(&store, &events)?;
            Ok(json!({
                "created": created,
                "events": events.iter().map(|e| {
                    json!({
                        "event_id": e.item.item_id,
                        "type": e.event_type,
                        "entity": e.entity,
                        "lifecycle": e.lifecycle,
                        "suggested_action": e.suggested_action,
                        "title": e.item.title,
                        "summary": e.item.summary,
                    })
                }).collect::<Vec<_>>()
            }))
        }
        "events_today" => {
            let limit = params.get("limit").and_then(|v| v.as_u64()).unwrap_or(10) as usize;
            let events = crate::events::get_today_events(&store, limit)?;
            Ok(json!({
                "events": events.iter().map(|e| json!({
                    "item_id": e.item_id,
                    "title": e.title,
                    "kind": e.kind.as_str(),
                    "priority": e.priority.as_str(),
                    "session_title": e.session_title,
                    "summary": e.summary,
                    "suggested_reply": e.suggested_reply,
                    "created_at_ts": e.created_at_ts,
                })).collect::<Vec<_>>()
            }))
        }
        "agent_task_approve" => {
            let task_id = req_str(params, "task_id")?;
            let agent_id = params.get("agent").and_then(|v| v.as_str());
            let task = approve_agent_task(db_path, &task_id, agent_id)?;
            Ok(json!({
                "task": task,
                "tasks": store.list_agent_tasks(30)?
            }))
        }
        "agent_executors" => Ok(json!({
            "executors": agent_executors()
                .into_iter()
                .map(|(id, label, available)| json!({
                    "id": id, "label": label, "available": available
                }))
                .collect::<Vec<_>>(),
            "acp_executors": crate::agent_acp::acp_agent_list()
        })),
        "agent_task_dismiss" => {
            let task_id = req_str(params, "task_id")?;
            let existing_task = store.get_agent_task(&task_id).ok().flatten();
            dismiss_agent_task(db_path, &task_id)?;
            if let Some(task) = existing_task {
                let now_ts = chrono::Utc::now().timestamp();
                let circle = store
                    .get_session(&task.source_session_id)
                    .ok()
                    .flatten()
                    .map(|s| s.circle)
                    .unwrap_or(CircleTier::CustomerDelivery);
                let sender = extract_sender_hint_from_excerpt(&task.trigger_text);
                let _ = crate::ops_engine::record_feedback_event(
                    store.raw_conn(),
                    "dismiss",
                    "agent_task",
                    &task.task_id,
                    &task.source_session_id,
                    "order_or_service",
                    circle.as_str(),
                    &sender,
                    &task.title,
                    "",
                    "",
                    now_ts,
                );
            }
            Ok(json!({ "tasks": store.list_agent_tasks(30)? }))
        }
        "agent_task_complete" => {
            let task_id = req_str(params, "task_id")?;
            let task = complete_agent_task(db_path, &task_id)?;
            Ok(json!({
                "task": task,
                "tasks": store.list_agent_tasks(30)?,
                "proactive_items": store.list_proactive_items(None, false, 60)?
            }))
        }
        "agent_task_prune" => {
            let secs = params
                .get("stale_after_secs")
                .and_then(|v| v.as_i64())
                .unwrap_or(24 * 3600);
            let cleared =
                store.prune_stale_agent_proposals(chrono::Utc::now().timestamp(), secs)?;
            Ok(json!({
                "cleared": cleared,
                "tasks": store.list_agent_tasks(30)?
            }))
        }
        "agent_chats" => {
            let limit = params.get("limit").and_then(|v| v.as_u64()).unwrap_or(40) as usize;
            Ok(json!({ "chats": store.list_agent_chats(limit)? }))
        }
        "agent_chat_create" => {
            let session_id = params
                .get("session_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let title = params.get("title").and_then(|v| v.as_str()).unwrap_or("");
            let channel_id = params
                .get("channel_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let agent_id = params
                .get("agent")
                .and_then(|v| v.as_str())
                .unwrap_or(crate::agent_tasks::DEFAULT_AGENT);
            let chat = create_agent_chat(db_path, title, &session_id, &channel_id, agent_id)?;
            let context = preview_agent_context(
                &store,
                &session_id,
                params.get("span_id").and_then(|v| v.as_str()),
            )?;
            Ok(json!({
                "chat": chat,
                "context": context,
                "chats": store.list_agent_chats(40)?
            }))
        }
        "agent_chat_turns" => {
            let chat_id = req_str(params, "chat_id")?;
            let (always_allowed, pending_permission) =
                crate::agent_acp::chat_permission_state(&chat_id);
            Ok(json!({
                "chat": store.get_agent_chat(&chat_id)?,
                "turns": store.list_agent_turns(&chat_id, 200)?,
                "alive": crate::agent_acp::chat_process_alive(&chat_id),
                "always_allowed": always_allowed,
                "pending_permission": pending_permission
            }))
        }
        "agent_chat_send" => {
            let chat_id = req_str(params, "chat_id")?;
            let text = req_str(params, "text")?;
            let agent = params.get("agent").and_then(|v| v.as_str());
            let span_id = params.get("span_id").and_then(|v| v.as_str());
            let turn = send_agent_chat_message(db_path, &chat_id, &text, agent, span_id)?;
            Ok(json!({
                "turn": turn,
                "chat": store.get_agent_chat(&chat_id)?,
                "turns": store.list_agent_turns(&chat_id, 200)?,
                "chats": store.list_agent_chats(40)?
            }))
        }
        "agent_permission_respond" => {
            let chat_id = req_str(params, "chat_id")?;
            // decision: once | always | reject（allow 布尔值兼容旧调用）
            let decision_raw = params
                .get("decision")
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| {
                    if params.get("allow").and_then(|v| v.as_bool()).unwrap_or(false) {
                        "once".to_string()
                    } else {
                        "reject".to_string()
                    }
                });
            let decision = match decision_raw.as_str() {
                "always" => crate::agent_acp::PermissionDecision::AllowAlways,
                "once" | "allow" => crate::agent_acp::PermissionDecision::AllowOnce,
                _ => crate::agent_acp::PermissionDecision::Reject,
            };
            crate::agent_acp::respond_permission(&chat_id, decision)?;
            if decision != crate::agent_acp::PermissionDecision::Reject {
                let _ = store.update_agent_chat(
                    &chat_id,
                    Some("running"),
                    None,
                    None,
                    None,
                    chrono::Utc::now().timestamp(),
                );
            }
            Ok(json!({
                "ok": true,
                "always_allowed": crate::agent_acp::always_allowed_categories(&chat_id),
                "turns": store.list_agent_turns(&chat_id, 200)?,
                "chat": store.get_agent_chat(&chat_id)?
            }))
        }
        "agent_permission_clear_always" => {
            let chat_id = req_str(params, "chat_id")?;
            let cleared = crate::agent_acp::clear_always_allowed(&chat_id)?;
            Ok(json!({ "cleared": cleared }))
        }
        "agent_chat_cancel" => {
            let chat_id = req_str(params, "chat_id")?;
            crate::agent_acp::cancel_chat(&chat_id)?;
            Ok(json!({ "cancelled": true }))
        }
        "agent_context_preview" => {
            let session_id = params
                .get("session_id")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let span_id = params.get("span_id").and_then(|v| v.as_str());
            Ok(json!({
                "context": preview_agent_context(&store, session_id, span_id)?
            }))
        }
        "seed_demo" => {
            let count = seed_demo_workspace(&mut store)?;
            Ok(json!({ "inserted": count }))
        }
        "select_session" => {
            let sid = req_str(params, "session_id")?;
            let clusters = store.list_clusters(&sid)?;
            let messages = store.get_session_messages(&sid, 100)?;
            let todos = store.list_todos(Some(&sid))?;
            Ok(json!({
                "session_id": sid,
                "clusters": clusters,
                "messages": messages,
                "todos": todos
            }))
        }
        "refresh_clusters" => {
            let sid = req_str(params, "session_id")?;
            let messages = store.get_session_messages(&sid, 200)?;
            let settings = store.load_settings()?;
            let out = analyze_session_messages(&sid, &messages, &settings)?;
            store.save_clusters(&sid, &out.clusters)?;
            for todo in &out.todos {
                store.upsert_todo(todo)?;
            }
            let todos = store.list_todos(Some(&sid))?;
            Ok(json!({
                "clusters": out.clusters,
                "todos": todos,
                "fallback_notice": out.fallback_notice
            }))
        }
        "set_session_whitelist" => {
            let sid = req_str(params, "session_id")?;
            let whitelisted = params
                .get("whitelisted")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            store.set_session_whitelist(&sid, whitelisted)?;
            if whitelisted {
                let msgs = store.get_session_messages(&sid, 200)?;
                if !msgs.is_empty() {
                    let settings = store.load_settings()?;
                    let out = analyze_session_messages(&sid, &msgs, &settings)?;
                    store.save_clusters(&sid, &out.clusters)?;
                }
            }
            let channels = rebuild_virtual_channels(&mut store).unwrap_or_default();
            Ok(json!({ "sessions": store.list_sessions()?, "channels": channels }))
        }
        "hybrid_search" => {
            let query = params.get("query").and_then(|v| v.as_str()).unwrap_or("");
            let sid = params
                .get("session_id")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty());
            let cid = params
                .get("channel_id")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty());
            let top_k = params.get("top_k").and_then(|v| v.as_u64()).unwrap_or(12) as usize;
            let res = if let Some(channel_id) = cid {
                store.hybrid_search_in_channel(query, channel_id, top_k)?
            } else {
                store.hybrid_search(query, sid, top_k)?
            };
            Ok(serde_json::to_value(res).unwrap_or_default())
        }
        "update_todo" => {
            let todo_id = req_str(params, "todo_id")?;
            let completed = params.get("completed").and_then(|v| v.as_bool());
            let title = params.get("title").and_then(|v| v.as_str());
            let updated = store.update_todo_state(&todo_id, completed, title)?;
            Ok(serde_json::to_value(updated).unwrap_or_default())
        }
        "delete_todo" => {
            let todo_id = req_str(params, "todo_id")?;
            store.delete_todo(&todo_id)?;
            Ok(json!({ "deleted": todo_id }))
        }
        "push_todo_external" => {
            let todo_id = req_str(params, "todo_id")?;
            let target = req_str(params, "target")?;
            let dry_run = params.get("dry_run").and_then(|v| v.as_bool()).unwrap_or(false);
            let todo = store.get_todo(&todo_id)?;
            store.ensure_session_allows_external_sync(&todo.session_id)?;
            let settings = store.load_settings()?;

            let (url, payload, label) = match target.as_str() {
                "feishu" => (
                    settings.feishu_webhook_url.clone(),
                    build_feishu_todo_payload(&todo),
                    "飞书多维表格",
                ),
                "notion" => (
                    settings.notion_webhook_url.clone(),
                    build_notion_todo_payload(&todo),
                    "Notion 数据库",
                ),
                "wecom" => (
                    settings.wecom_webhook_url.clone(),
                    build_wecom_todo_payload(&todo),
                    "企业微信群机器人",
                ),
                "dingtalk" => (
                    settings.dingtalk_webhook_url.clone(),
                    build_dingtalk_todo_payload(&todo),
                    "钉钉机器人",
                ),
                other => {
                    return Err(WeSlackError::InvalidInput(format!(
                        "不支持的目标连接器: {}",
                        other
                    )))
                }
            };

            if dry_run {
                let updated = store.mark_todo_pushed(&todo_id, label)?;
                return Ok(json!({
                    "receipt": {
                        "target": label,
                        "status_code": 200,
                        "delivered_at": chrono::Utc::now().to_rfc3339(),
                        "mapped_payload": payload,
                        "mode": "template_preview"
                    },
                    "todo": updated
                }));
            }

            let receipt = deliver_webhook_json(label, &url, payload)?;
            let updated = store.mark_todo_pushed(&todo_id, label)?;
            Ok(json!({ "receipt": receipt, "todo": updated }))
        }
        "push_cluster_external" => {
            let sid = req_str(params, "session_id")?;
            store.ensure_session_allows_external_sync(&sid)?;
            let cluster_id = req_str(params, "cluster_id")?;
            let target = req_str(params, "target")?;
            let dry_run = params.get("dry_run").and_then(|v| v.as_bool()).unwrap_or(false);
            let cards = store.list_clusters(&sid)?;
            let card = cards
                .into_iter()
                .find(|c| c.cluster_id == cluster_id)
                .ok_or_else(|| WeSlackError::InvalidInput(format!("未找到聚类卡片 {}", cluster_id)))?;
            let settings = store.load_settings()?;
            let (url, label) = match target.as_str() {
                "notion" => (settings.notion_webhook_url, "Notion 数据库"),
                "wecom" => (settings.wecom_webhook_url, "企业微信群机器人"),
                "dingtalk" => (settings.dingtalk_webhook_url, "钉钉机器人"),
                _ => (settings.feishu_webhook_url, "飞书多维表格"),
            };
            let payload = build_cluster_webhook_payload(label, &card);
            if dry_run {
                return Ok(json!({
                    "receipt": {
                        "target": label,
                        "status_code": 200,
                        "delivered_at": chrono::Utc::now().to_rfc3339(),
                        "mapped_payload": payload,
                        "mode": "template_preview"
                    }
                }));
            }
            let receipt = deliver_webhook_json(label, &url, payload)?;
            Ok(json!({ "receipt": receipt }))
        }
        "save_settings" => {
            let next: AppSettings = serde_json::from_value(
                params
                    .get("settings")
                    .cloned()
                    .ok_or_else(|| WeSlackError::InvalidInput("缺少 settings 对象".into()))?,
            )
            .map_err(|e| WeSlackError::InvalidInput(format!("设置字段格式错误: {}", e)))?;
            let now_ts = chrono::Utc::now().timestamp();
            store.save_settings(&next)?;
            let _ = crate::ai_metering::set_daily_token_limit(
                store.raw_conn(),
                next.daily_token_limit,
                now_ts,
            );
            crate::vault_adapter::invalidate_vault_status_cache();
            crate::local_runtime::invalidate_local_runtime_cache();
            crate::personal_brain::invalidate_owner_voice_cache();
            let daily_token_meter =
                crate::ai_metering::get_daily_token_status(store.raw_conn(), now_ts).ok();
            Ok(json!({
                "settings": store.load_settings()?,
                "daily_token_meter": daily_token_meter
            }))
        }
        "rebuild_vectors" => {
            let new_dim = params
                .get("embedding_dim")
                .and_then(|v| v.as_u64())
                .unwrap_or(64) as usize;
            let rebuilt = store.rebuild_vector_index(new_dim)?;
            Ok(json!({
                "rebuilt_count": rebuilt,
                "embedding_dim": store.locked_embedding_dim()?,
                "settings": store.load_settings()?
            }))
        }
        "ingest_ocr_batch" => {
            let sid = req_str(params, "session_id")?;
            let title = params
                .get("session_title")
                .and_then(|v| v.as_str())
                .unwrap_or("视觉捕获会话");
            let lines = params
                .get("lines")
                .and_then(|v| v.as_array())
                .ok_or_else(|| WeSlackError::InvalidInput("缺少 OCR 文本数组 lines".into()))?;

            let mut dedup = VisualOcrDeduplicator::new(32, 0.85);
            let mut accepted = 0usize;
            let now_ts = chrono::Utc::now().timestamp();
            for (idx, line_val) in lines.iter().enumerate() {
                if let Some(line) = line_val.as_str() {
                    if dedup.should_accept(&sid, line) {
                        let (sender, body) = line
                            .split_once(':')
                            .or_else(|| line.split_once('：'))
                            .map(|(s, b)| (s.trim(), b.trim()))
                            .unwrap_or(("视觉捕获成员", line.trim()));
                        let raw = RawChatMessage {
                            message_id: format!("ocr-{}-{}-{}", sid, now_ts, idx),
                            session_id: sid.clone(),
                            session_title: title.to_string(),
                            sender_id: format!("ocr-{}", sender),
                            sender_name: sender.to_string(),
                            timestamp: now_ts + idx as i64,
                            msg_type: "text".into(),
                            content: body.to_string(),
                            quoted_sender: None,
                            quoted_preview: None,
                            transcript: None,
                            source_channel: "visual_ocr".into(),
                        };
                        if store.ingest_raw_message(&raw, None)?.is_some() {
                            accepted += 1;
                        }
                    }
                }
            }
            let msgs = store.get_session_messages(&sid, 200)?;
            let settings = store.load_settings()?;
            let out = analyze_session_messages(&sid, &msgs, &settings)?;
            store.save_clusters(&sid, &out.clusters)?;
            for todo in &out.todos {
                store.upsert_todo(todo)?;
            }
            Ok(json!({
                "accepted": accepted,
                "clusters": out.clusters,
                "todos": store.list_todos(Some(&sid))?,
                "messages": msgs
            }))
        }
        "probe_snap" => {
            let width = params.get("width").and_then(|v| v.as_i64()).unwrap_or(390) as i32;
            Ok(serde_json::to_value(probe_desktop_wechat_snap(width)).unwrap_or_default())
        }
        "vault_status" => {
            let settings = store.load_settings()?;
            let vault = build_vault_adapter(&settings);
            Ok(serde_json::to_value(vault.status()).unwrap_or_default())
        }
        "sync_vault_sessions" => {
            let limit = params.get("limit").and_then(|v| v.as_u64()).unwrap_or(5000) as usize;
            let refresh = params
                .get("refresh_incremental")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let settings = store.load_settings()?;
            let vault = build_vault_adapter(&settings);
            if refresh {
                let _ = vault.refresh_incremental();
            }
            let discovered = vault.fetch_recent_sessions(limit)?;
            let existing = store.list_sessions()?;
            let mut imported = 0usize;
            for item in &discovered {
                let prev = existing.iter().find(|s| s.session_id == item.session_id);
                let keep_wl = prev.map(|s| s.whitelisted).unwrap_or(false);
                let keep_bl = prev.map(|s| s.blacklisted).unwrap_or(false);
                store.upsert_session(
                    &item.session_id,
                    &item.title,
                    item.is_group,
                    if item.is_group { 20 } else { 2 },
                    keep_wl,
                    keep_bl,
                )?;
                imported += 1;
            }
            Ok(json!({
                "imported": imported,
                "sessions": store.list_sessions()?,
                "vault_status": vault.status()
            }))
        }
        "sync_vault_history" => {
            let sid = req_str(params, "session_id")?;
            store.ensure_session_whitelisted(&sid)?;
            let limit = params.get("limit").and_then(|v| v.as_u64()).unwrap_or(500) as usize;
            let start_time = params.get("start_time").and_then(|v| v.as_str());
            let refresh = params.get("refresh_incremental").and_then(|v| v.as_bool()).unwrap_or(false);
            let settings = store.load_settings()?;
            let vault = build_vault_adapter(&settings);
            if refresh {
                vault.refresh_incremental()?;
            }
            let raw_msgs = vault.fetch_chat_history(&sid, start_time, limit)?;
            let mut inserted = 0usize;
            for raw in &raw_msgs {
                // 若 vault 解析出的 canonical username 与传入 query 不同，确保会话记录一致
                if raw.session_id != sid {
                    store.upsert_session(&raw.session_id, &raw.session_title, true, 10, true, false)?;
                }
                if store.ingest_raw_message(raw, None)?.is_some() {
                    inserted += 1;
                }
            }
            let target_sid = raw_msgs
                .first()
                .map(|m| m.session_id.clone())
                .unwrap_or(sid);
            let messages = store.get_session_messages(&target_sid, 200)?;
            let out = analyze_session_messages(&target_sid, &messages, &settings)?;
            store.save_clusters(&target_sid, &out.clusters)?;
            for todo in &out.todos {
                store.upsert_todo(todo)?;
            }
            let channels = rebuild_virtual_channels(&mut store).unwrap_or_default();
            Ok(json!({
                "session_id": target_sid,
                "fetched": raw_msgs.len(),
                "inserted": inserted,
                "clusters": out.clusters,
                "messages": messages,
                "todos": store.list_todos(Some(&target_sid))?,
                "channels": channels,
                "total_indexed": store.total_whitelisted_messages()?
            }))
        }
        "beeper_status" => {
            let settings = store.load_settings()?;
            let adapter = BeeperAdapter::from_settings(&settings)?;
            Ok(serde_json::to_value(adapter.status()).unwrap_or_default())
        }
        "sync_beeper_sessions" => {
            let limit = params.get("limit").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
            let settings = store.load_settings()?;
            let adapter = BeeperAdapter::from_settings(&settings)?;
            let discovered = adapter.fetch_sessions(limit)?;
            let existing = store.list_sessions()?;
            let mut imported = 0usize;
            for item in &discovered {
                let prev = existing.iter().find(|s| s.session_id == item.session_id);
                let keep_wl = prev.map(|s| s.whitelisted).unwrap_or(false);
                let keep_bl = prev.map(|s| s.blacklisted).unwrap_or(false);
                store.upsert_session(
                    &item.session_id,
                    &item.title,
                    item.is_group,
                    item.participant_count,
                    keep_wl,
                    keep_bl,
                )?;
                imported += 1;
            }
            Ok(json!({
                "imported": imported,
                "sessions": store.list_sessions()?,
                "source": adapter.status()
            }))
        }
        "sync_beeper_history" => {
            let sid = req_str(params, "session_id")?;
            let limit = params.get("limit").and_then(|v| v.as_u64()).unwrap_or(500) as usize;
            let settings = store.load_settings()?;
            let adapter = BeeperAdapter::from_settings(&settings)?;
            let raw_msgs = adapter.fetch_history(&sid, limit)?;
            let mut inserted = 0usize;
            let mut target_sid = sid.clone();
            for raw in &raw_msgs {
                if raw.session_id != target_sid {
                    target_sid = raw.session_id.clone();
                }
                if store.ingest_raw_message(raw, None)?.is_some() {
                    inserted += 1;
                }
            }
            let messages = store.get_session_messages(&target_sid, 200)?;
            let out = analyze_session_messages(&target_sid, &messages, &settings)?;
            store.save_clusters(&target_sid, &out.clusters)?;
            for todo in &out.todos {
                store.upsert_todo(todo)?;
            }
            let channels = rebuild_virtual_channels(&mut store).unwrap_or_default();
            Ok(json!({
                "session_id": target_sid,
                "fetched": raw_msgs.len(),
                "inserted": inserted,
                "clusters": out.clusters,
                "messages": messages,
                "todos": store.list_todos(Some(&target_sid))?,
                "channels": channels,
                "total_indexed": store.total_whitelisted_messages()?
            }))
        }
        "sync_insight" => {
            let kind = req_str(params, "kind")?;
            let id = req_str(params, "id")?;
            let session_id = req_str(params, "session_id")?;
            store.ensure_session_allows_external_sync(&session_id)?;
            let revision = params.get("revision").and_then(|v| v.as_u64()).unwrap_or_else(cloud_events::now_revision);
            let token = std::env::var("WESLACK_EDGE_TOKEN").unwrap_or_default();
            let url = std::env::var("WESLACK_INSIGHT_URL").unwrap_or_default();
            let account = std::env::var("WESLACK_EDGE_ACCOUNT_ID").unwrap_or_default();
            if token.trim().is_empty() || url.trim().is_empty() || account.trim().is_empty() {
                return Err(WeSlackError::WebhookDeliveryFailed(
                    "云端网关未配置（WESLACK_INSIGHT_URL / WESLACK_EDGE_TOKEN / WESLACK_EDGE_ACCOUNT_ID）".to_string(),
                ));
            }
            let secret = token.trim();
            let insight = match kind.as_str() {
                "topic" => {
                    let cards = store.list_clusters(&session_id)?;
                    let card = cards.into_iter().find(|c| c.cluster_id == id)
                        .ok_or_else(|| WeSlackError::InvalidInput("未找到话题卡".into()))?;
                    let session_title = store.list_sessions()?
                        .into_iter().find(|s| s.session_id == session_id)
                        .map(|s| s.title).unwrap_or_else(|| "[会话]".to_string());
                    cloud_events::topic_insight(&card, secret, account.trim(), revision, &session_title)?
                }
                "action" => {
                    let todo = store.get_todo(&id)?;
                    cloud_events::action_insight(&todo, secret, account.trim(), revision)?
                }
                _ => return Err(WeSlackError::InvalidInput("kind 只支持 topic/action".into())),
            };
            let payload = serde_json::to_value(&insight).unwrap_or_default();
            let body = serde_json::to_string(&payload).unwrap_or_default();
            if body.len() > 16 * 1024 {
                return Err(WeSlackError::InvalidInput("云同步载荷超过 16KB".into()));
            }
            let allow_loopback = crate::security::is_loopback_url(url.trim(), true);
            let auth_hdr = format!("Bearer {}", secret);
            let response = crate::net_guard::safe_post_json(
                url.trim(),
                &[("Authorization", auth_hdr.as_str())],
                &body,
                8,
                1024 * 1024,
                allow_loopback,
            )
            .map_err(|e| WeSlackError::WebhookDeliveryFailed(e.to_string()))?;
            if !(200..300).contains(&response.status) {
                return Err(WeSlackError::WebhookDeliveryFailed(format!("HTTP {}", response.status)));
            }
            store.engine_set(
                &format!("cloud_sync:{}", insight.event_id),
                &serde_json::json!({ "synced_at": chrono::Utc::now().to_rfc3339(), "entity_id": insight.entity_id }).to_string(),
            )?;
            Ok(serde_json::to_value(insight).unwrap_or_default())
        }
        "get_provider_settings" => {
            let settings = store.load_settings()?;
            let cfg = load_provider_config(Some(&settings));
            Ok(serde_json::to_value(to_public_settings(&cfg)).unwrap_or_default())
        }
        "save_provider_settings" => {
            let mut settings = store.load_settings()?;
            let patch = params.get("provider_settings").unwrap_or(params);
            let updated = update_provider_config(patch, Some(&settings))?;
            // 同步非敏感元数据到 AppSettings 以兼容旧视图字段（绝不写入 api_key）
            if !updated.providers.byok.base_url.is_empty() {
                settings.llm_base_url = updated.providers.byok.base_url.clone();
            }
            if !updated.providers.byok.model.is_empty() {
                settings.llm_model = updated.providers.byok.model.clone();
            }
            if !updated.providers.byok.api_key_env.is_empty() {
                settings.llm_api_key_env = updated.providers.byok.api_key_env.clone();
            }
            let _ = store.save_settings(&settings);
            crate::local_runtime::invalidate_local_runtime_cache();
            crate::vault_adapter::invalidate_vault_status_cache();
            let pub_view = to_public_settings(&updated);
            let _ = crate::ops_engine::append_audit_event(
                store.raw_conn(),
                chrono::Utc::now().timestamp(),
                "owner",
                "save_provider_settings",
                "provider_config",
                "active",
                "{}",
                &json!({
                    "active": pub_view.active,
                    "leaves_computer": pub_view.leaves_computer,
                    "destination_host": pub_view.destination_host,
                    "active_model": pub_view.active_model
                })
                .to_string(),
                "{}",
                false,
            );
            Ok(serde_json::to_value(pub_view).unwrap_or_default())
        }
        "analyze_text" => {
            let text = params
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let chat = params
                .get("chat")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let settings = store.load_settings()?;
            let now_ts = chrono::Utc::now().timestamp();
            let p_cfg_pre = load_provider_config(Some(&settings));
            let budget_gate = if crate::provider_config::slot_leaves_computer(&p_cfg_pre) {
                crate::ai_metering::check_cloud_budget_gate(store.raw_conn(), 0.01, now_ts).ok()
            } else {
                None
            };
            let (draft, usage_opt) = if let Some(ref gate) = budget_gate {
                if !gate.allowed {
                    let clean_chat: String = chat.trim().chars().take(200).collect();
                    let (summary, todos, drafts, deep) =
                        crate::deep_analysis::analyze_text_deterministic(&clean_chat, text.trim());
                    (
                        crate::deep_analysis::DraftAnalysisEntry {
                            chat: clean_chat,
                            raw: text.trim().to_string(),
                            summary,
                            todos,
                            drafts,
                            deep,
                            engine_source: "local-rule-v2".to_string(),
                            warning: gate.degraded_reason.clone(),
                        },
                        None,
                    )
                } else {
                    analyze_text_with_usage(chat, text, &settings)?
                }
            } else {
                analyze_text_with_usage(chat, text, &settings)?
            };
            let entry = store.save_analysis_entry(&draft)?;
            if let Some(usage) = usage_opt {
                let p_cfg = load_provider_config(Some(&settings));
                let provider_label = format!("{:?}", p_cfg.active).to_lowercase();
                let model_label = to_public_settings(&p_cfg).active_model;
                let _ = crate::ai_metering::record_ai_usage(
                    store.raw_conn(),
                    &crate::ai_metering::AiUsageInput {
                        execution_id: format!("analyze-entry-{}", entry.id),
                        provider: provider_label,
                        model: model_label,
                        billing_mode: "api_key".to_string(),
                        currency: "USD".to_string(),
                        input_tokens: usage.input_tokens,
                        output_tokens: usage.output_tokens,
                        cache_read_tokens: usage.cache_read_tokens,
                        cache_write_tokens: usage.cache_write_tokens,
                        reasoning_tokens: usage.reasoning_tokens,
                        explicit_cost_micro: usage.provider_cost_micro,
                        rounds_count: 1,
                        context_breakdown: json!({
                            "paste_chars": text.chars().count() as i64
                        }),
                        session_scope_hash: format!("entry:{}", entry.id),
                        created_at_ts: chrono::Utc::now().timestamp(),
                    },
                );
            }
            let mut entries = store.list_analysis_entries("", 50)?;
            hydrate_entry_quotes(&store, &mut entries);
            Ok(json!({
                "entry": entry,
                "entries": entries
            }))
        }
        "list_entries" => {
            let query = params
                .get("query")
                .or_else(|| params.get("q"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let limit = params.get("limit").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
            let mut entries = store.list_analysis_entries(query, limit)?;
            hydrate_entry_quotes(&store, &mut entries);
            Ok(json!({ "entries": entries }))
        }
        "delete_entry" => {
            let id = params
                .get("id")
                .and_then(|v| v.as_i64())
                .ok_or_else(|| WeSlackError::InvalidInput("缺少有效的归档 id".into()))?;
            let deleted = store.delete_analysis_entry(id)?;
            Ok(json!({ "deleted": deleted }))
        }
        "promote_entry_todos" => {
            let id = params
                .get("id")
                .and_then(|v| v.as_i64())
                .ok_or_else(|| WeSlackError::InvalidInput("缺少有效的归档 id".into()))?;
            let entry = store.get_analysis_entry(id)?;
            let archive_sid = "paste-archive";
            let archive_title = "粘贴深析事实台账";
            store.upsert_session(archive_sid, archive_title, true, 1, true, false)?;
            let now_ts = chrono::Utc::now().timestamp();
            let mut promoted = 0usize;
            for (idx, item) in entry.todos.iter().enumerate() {
                if item.task.trim().is_empty() {
                    continue;
                }
                let lower = item.task.to_lowercase();
                let category = if lower.contains("报价")
                    || lower.contains("单价")
                    || lower.contains("usd")
                    || lower.contains("rmb")
                    || lower.contains("fob")
                {
                    TodoCategory::Quote
                } else if !item.due.trim().is_empty() {
                    TodoCategory::Deadline
                } else {
                    TodoCategory::Commitment
                };
                let todo = ActionTodo {
                    todo_id: format!("todo-entry-{}-{}", entry.id, idx + 1),
                    session_id: archive_sid.to_string(),
                    session_title: if entry.chat.trim().is_empty() {
                        archive_title.to_string()
                    } else {
                        entry.chat.clone()
                    },
                    title: if item.who.trim().is_empty() {
                        item.task.clone()
                    } else {
                        format!("{}：{}", item.who.trim(), item.task.trim())
                    },
                    category,
                    due_hint: if item.due.trim().is_empty() {
                        None
                    } else {
                        Some(item.due.trim().to_string())
                    },
                    amount_hint: None,
                    owner_name: if item.who.trim().is_empty() {
                        "待分配".to_string()
                    } else {
                        item.who.trim().to_string()
                    },
                    completed: false,
                    source_message_id: format!("entry-{}", entry.id),
                    source_excerpt: entry.summary.clone(),
                    pushed_targets: Vec::new(),
                    created_at: now_ts + idx as i64,
                };
                store.upsert_todo(&todo)?;
                promoted += 1;
            }
            Ok(json!({
                "promoted": promoted,
                "session_id": archive_sid,
                "todos": store.list_todos(Some(archive_sid))?,
                "sessions": store.list_sessions()?
            }))
        }
        "trigger_crm_quote" => {
            let id = params
                .get("id")
                .and_then(|v| v.as_i64())
                .ok_or_else(|| WeSlackError::InvalidInput("缺少有效的台账记录 id".into()))?;
            let dry_run = params
                .get("dry_run")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let entry = store.get_analysis_entry(id)?;
            store.ensure_chat_title_allows_external_sync(&entry.chat)?;
            let settings = store.load_settings()?;
            let provider_cfg = load_provider_config(Some(&settings));
            let crm_cfg = &provider_cfg.crm_connector;
            let tenant_id = params
                .get("tenant_id")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(crm_cfg.tenant_id.as_str());
            let customer_company = params.get("customer_company").and_then(|v| v.as_str());
            let contact_name = params.get("contact_name").and_then(|v| v.as_str());
            let domain = params.get("domain").and_then(|v| v.as_str());
            let ad_budget_amount = params.get("ad_budget_amount").and_then(|v| v.as_f64());
            let no_discount = params.get("no_discount").and_then(|v| v.as_bool());

            let payload = build_crm_quote_event_payload(
                &entry,
                tenant_id,
                customer_company,
                contact_name,
                domain,
                ad_budget_amount,
                no_discount,
            );

            if dry_run {
                return Ok(json!({
                    "receipt": {
                        "target": "CRM 自动报价",
                        "status_code": 200,
                        "delivered_at": chrono::Utc::now().to_rfc3339(),
                        "mode": "template_preview",
                        "mapped_payload": payload
                    }
                }));
            }

            let bearer = resolve_crm_auth_credential(crm_cfg);
            let receipt = deliver_crm_quote_event(
                &crm_cfg.endpoint_url,
                bearer.as_deref(),
                payload,
            )?;

            if let Some(ref summary) = receipt.quote {
                if let Ok(serialized) = serde_json::to_string(summary) {
                    let _ = store.engine_set(&format!("crm_quote:entry:{}", id), &serialized);
                }
            }

            let mut entries = store.list_analysis_entries("", 50)?;
            hydrate_entry_quotes(&store, &mut entries);
            Ok(json!({
                "receipt": receipt,
                "entries": entries
            }))
        }
        "set_session_circle" => {
            let sid = req_str(params, "session_id")?;
            let circle_raw = req_str(params, "circle")?;
            let circle = CircleTier::from_str_lossy(&circle_raw);
            let proactive_muted = params.get("proactive_muted").and_then(|v| v.as_bool());
            let updated = store.set_session_circle(&sid, circle, proactive_muted)?;
            let dismissed = if proactive_muted == Some(true) {
                store.dismiss_proactive_items_for_session(&sid).unwrap_or(0)
            } else {
                0
            };
            if updated.whitelisted && !updated.blacklisted {
                let now_ts = chrono::Utc::now().timestamp();
                let _ = evaluate_session_proactive_events(&store, &updated, now_ts, true)?;
            }
            let channels = rebuild_virtual_channels(&mut store).unwrap_or_default();
            Ok(json!({
                "session": updated,
                "sessions": store.list_sessions()?,
                "channels": channels,
                "dismissed": dismissed,
                "proactive_items": store.list_proactive_items(None, false, 60)?,
                "daemon_status": read_daemon_status(db_path, &store),
                "proactive_rev": store.current_proactive_rev()?
            }))
        }
        "mute_channel" => {
            let channel_id = req_str(params, "channel_id")?;
            let spans = store.list_channel_spans(&channel_id, 500)?;
            let sessions = store.list_sessions()?;
            let mut muted_sessions = Vec::new();
            let mut dismissed = 0usize;
            let mut seen = std::collections::HashSet::new();
            for span in &spans {
                if !seen.insert(span.session_id.clone()) {
                    continue;
                }
                if let Some(target) = sessions.iter().find(|s| s.session_id == span.session_id) {
                    let updated =
                        store.set_session_circle(&target.session_id, target.circle, Some(true))?;
                    dismissed += store
                        .dismiss_proactive_items_for_session(&target.session_id)
                        .unwrap_or(0);
                    muted_sessions.push(updated);
                }
            }
            Ok(json!({
                "channel_id": channel_id,
                "muted_sessions": muted_sessions,
                "dismissed": dismissed,
                "sessions": store.list_sessions()?,
                "proactive_items": store.list_proactive_items(None, false, 60)?,
                "daemon_status": read_daemon_status(db_path, &store),
                "proactive_rev": store.current_proactive_rev()?
            }))
        }
        "list_proactive_feed" => {
            let circle = params
                .get("circle")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty() && *s != "all")
                .map(CircleTier::from_str_lossy);
            let include_resolved = params
                .get("include_resolved")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let limit = params.get("limit").and_then(|v| v.as_u64()).unwrap_or(120) as usize;
            Ok(json!({
                "items": store.list_proactive_items(circle, include_resolved, limit)?,
                "agent_tasks": store.list_agent_tasks(40)?,
                "daemon_status": read_daemon_status(db_path, &store),
                "proactive_rev": store.current_proactive_rev()?
            }))
        }
        "act_proactive_item" => {
            let item_id = req_str(params, "item_id")?;
            let action = req_str(params, "action")?;
            let now_ts = chrono::Utc::now().timestamp();
            // D-031 下行桥回程：公司待批卡先向工厂裁决，成功后才落本地状态（失败保持原状，绝不假办妥）；
            // snooze 不裁决。
            let dedup_key = store.proactive_item_dedup_key(&item_id)?;
            let mut company_decision: Option<serde_json::Value> = None;
            if dedup_key
                .as_deref()
                .map(|d| d.starts_with("company-run:"))
                .unwrap_or(false)
                && matches!(action.as_str(), "done" | "dismiss")
            {
                let run_id = dedup_key
                    .as_deref()
                    .and_then(|d| d.strip_prefix("company-run:"))
                    .unwrap_or("")
                    .to_string();
                let approve = action == "done";
                let note = crate::personal_brain::decide_company_run(&run_id, approve)?;
                let _ = crate::ops_engine::append_audit_event(
                    store.raw_conn(),
                    now_ts,
                    "owner",
                    "decide_company_run",
                    "company_run",
                    &run_id,
                    "{}",
                    &json!({ "approve": approve, "note": note }).to_string(),
                    "{}",
                    false,
                );
                company_decision = Some(json!({
                    "ok": true,
                    "run_id": run_id,
                    "note": note,
                }));
            }
            // D-031 P2：云端待批卡同理先回写 Cloud Runtime（bridge 共享密钥），成功后落本地状态。
            let mut cloud_decision: Option<serde_json::Value> = None;
            if let Some(key) = dedup_key.as_deref() {
                if key.starts_with("cloud-approval:") && matches!(action.as_str(), "done" | "dismiss") {
                    let approve = action == "done";
                    let note = crate::personal_brain::decide_cloud_approval(key, approve)?;
                    let _ = crate::ops_engine::append_audit_event(
                        store.raw_conn(),
                        now_ts,
                        "owner",
                        "decide_cloud_approval",
                        "cloud_approval",
                        key,
                        "{}",
                        &json!({ "approve": approve, "note": note }).to_string(),
                        "{}",
                        false,
                    );
                    cloud_decision = Some(json!({
                        "ok": true,
                        "dedup_key": key,
                        "note": note,
                    }));
                }
            }
            // D-032：决策账本卡办妥/忽略前先回写本地 daemon 账本（CAS/TTL），成功后落本地状态。
            let mut ledger_decision: Option<serde_json::Value> = None;
            if let Some(key) = dedup_key.as_deref() {
                if key.starts_with("decision-ledger:") && matches!(action.as_str(), "done" | "dismiss") {
                    let decision_id = key.strip_prefix("decision-ledger:").unwrap_or("");
                    let approve = action == "done";
                    let note = crate::personal_brain::decide_ledger_decision(decision_id, approve)?;
                    let _ = crate::ops_engine::append_audit_event(
                        store.raw_conn(),
                        now_ts,
                        "owner",
                        "decide_ledger_decision",
                        "decision_ledger",
                        decision_id,
                        "{}",
                        &json!({ "approve": approve, "note": note }).to_string(),
                        "{}",
                        false,
                    );
                    ledger_decision = Some(json!({
                        "ok": true,
                        "decision_id": decision_id,
                        "note": note,
                    }));
                }
            }
            let updated = match action.as_str() {
                "done" => store.update_proactive_item_status(&item_id, ProactiveStatus::Done, None)?,
                "dismiss" => {
                    store.update_proactive_item_status(&item_id, ProactiveStatus::Dismissed, None)?
                }
                "snooze" => {
                    let preset = params
                        .get("snooze_preset")
                        .and_then(|v| v.as_str())
                        .unwrap_or("30m");
                    let until = compute_snooze_until(now_ts, preset);
                    store.update_proactive_item_status(
                        &item_id,
                        ProactiveStatus::Snoozed,
                        Some(until),
                    )?
                }
                other => {
                    return Err(WeSlackError::InvalidInput(format!(
                        "不支持的主动简报操作: {}",
                        other
                    )))
                }
            };
            let is_external_approval = dedup_key
                .as_deref()
                .map(|d| {
                    d.starts_with("company-run:")
                        || d.starts_with("cloud-approval:")
                        || d.starts_with("decision-ledger:")
                })
                .unwrap_or(false);
            if !is_external_approval && matches!(action.as_str(), "dismiss" | "snooze") {
                let sender = extract_sender_hint_from_excerpt(&updated.evidence_excerpt);
                let _ = crate::ops_engine::record_feedback_event(
                    store.raw_conn(),
                    action.as_str(),
                    "proactive_item",
                    &updated.item_id,
                    &updated.session_id,
                    updated.kind.as_str(),
                    updated.circle.as_str(),
                    &sender,
                    &updated.title,
                    &updated.suggested_reply,
                    "",
                    now_ts,
                );
            }
            Ok(json!({
                "item": updated,
                "items": store.list_proactive_items(None, false, 60)?,
                "daemon_status": read_daemon_status(db_path, &store),
                "proactive_rev": store.current_proactive_rev()?,
                "company_decision": company_decision,
                "cloud_decision": cloud_decision,
                "ledger_decision": ledger_decision
            }))
        }
        "create_manual_reminder" => {
            let title = req_str(params, "title")?;
            let session_id = params.get("session_id").and_then(|v| v.as_str());
            let when_text = params.get("when_text").and_then(|v| v.as_str());
            let remind_at_ts = params.get("remind_at_ts").and_then(|v| v.as_i64());
            let now_ts = chrono::Utc::now().timestamp();
            let item = create_manual_reminder(
                &store,
                &title,
                session_id,
                when_text,
                remind_at_ts,
                now_ts,
            )?;
            Ok(json!({
                "item": item,
                "items": store.list_proactive_items(None, false, 60)?,
                "daemon_status": read_daemon_status(db_path, &store),
                "proactive_rev": store.current_proactive_rev()?
            }))
        }
        "run_proactive_tick" => {
            let refresh_sources = params
                .get("refresh_sources")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let send_os_notification = params
                .get("send_os_notification")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let now_ts = params
                .get("now_ts")
                .and_then(|v| v.as_i64())
                .unwrap_or_else(|| chrono::Utc::now().timestamp());
            drop(store);
            let report = run_daemon_tick(db_path, now_ts, refresh_sources, send_os_notification)?;
            let refreshed_store = HybridStore::open_pooled(db_path)?;
            Ok(json!({
                "report": report,
                "items": refreshed_store.list_proactive_items(None, false, 60)?,
                "daemon_status": read_daemon_status(db_path, &refreshed_store),
                "proactive_rev": refreshed_store.current_proactive_rev()?
            }))
        }
        "save_proactive_settings" => {
            let raw_cfg = params.get("proactive_settings").unwrap_or(params);
            let next: ProactiveSettings = serde_json::from_value(raw_cfg.clone())
                .map_err(|e| WeSlackError::InvalidInput(format!("守护配置格式无效: {}", e)))?;
            store.save_proactive_settings(&next)?;
            let skip_la = std::env::var("WESLACK_SKIP_LAUNCHAGENT")
                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                .unwrap_or(false);
            if !skip_la {
                if next.autostart_enabled {
                    if let Ok(exe) = std::env::current_exe() {
                        let is_desktop = exe
                            .file_name()
                            .and_then(|n| n.to_str())
                            .map(|s| s.contains("weslack-desktop"))
                            .unwrap_or(false);
                        if is_desktop {
                            let _ = install_macos_app_launch_agent(&exe, db_path, None);
                        } else {
                            let _ = install_macos_launch_agent(&exe, db_path, None);
                        }
                    }
                } else {
                    let _ = uninstall_macos_app_launch_agent(None);
                    let _ = uninstall_macos_launch_agent(None);
                }
            }
            Ok(json!({
                "proactive_settings": next,
                "daemon_status": read_daemon_status(db_path, &store),
                "proactive_rev": store.current_proactive_rev()?
            }))
        }
        "upsert_subscription" => {
            let now_ts = chrono::Utc::now().timestamp();
            let name = req_str(params, "name")?;
            let intent_query = req_str(params, "intent_query")?;
            let sub_id = params
                .get("sub_id")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("sub-{}", now_ts));
            let exclude_keywords = params
                .get("exclude_keywords")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let notify_level = params
                .get("notify_level")
                .and_then(|v| v.as_str())
                .unwrap_or("p1_important")
                .to_string();
            let enabled = params
                .get("enabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let scope_circles: Vec<CircleTier> = params
                .get("scope_circles")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|s| s.as_str().map(CircleTier::from_str_lossy))
                        .collect()
                })
                .filter(|v: &Vec<CircleTier>| !v.is_empty())
                .unwrap_or_else(|| {
                    vec![
                        CircleTier::CommunityRadar,
                        CircleTier::ProspectFollowup,
                        CircleTier::CustomerDelivery,
                        CircleTier::NetworkNurture,
                    ]
                });
            let sub = WatchSubscription {
                sub_id,
                name,
                intent_query,
                exclude_keywords,
                scope_circles,
                notify_level,
                enabled,
                hit_count: 0,
                created_at: now_ts,
            };
            let saved = store.upsert_subscription(&sub)?;
            // 立即回扫已授权白名单会话，使新订阅即时发现已有机会
            let sessions = store.list_sessions()?;
            for sess in sessions.iter().filter(|s| s.whitelisted && !s.blacklisted) {
                let _ = evaluate_session_proactive_events(&store, sess, now_ts, true)?;
            }
            Ok(json!({
                "subscription": saved,
                "subscriptions": store.list_subscriptions()?,
                "items": store.list_proactive_items(None, false, 60)?,
                "proactive_rev": store.current_proactive_rev()?
            }))
        }
        "delete_subscription" => {
            let sub_id = req_str(params, "sub_id")?;
            let deleted = store.delete_subscription(&sub_id)?;
            Ok(json!({
                "deleted": deleted,
                "subscriptions": store.list_subscriptions()?
            }))
        }
        "list_materials" => {
            let query = params.get("query").and_then(|v| v.as_str()).unwrap_or("");
            let limit = params.get("limit").and_then(|v| v.as_u64()).unwrap_or(60) as usize;
            Ok(json!({
                "materials": store.list_materials(query, limit)?
            }))
        }
        "upsert_material" => {
            let now_ts = chrono::Utc::now().timestamp();
            let title = req_str(params, "title")?;
            let kind = params
                .get("kind")
                .and_then(|v| v.as_str())
                .map(MaterialKind::from_str_lossy)
                .unwrap_or(MaterialKind::Snippet);
            let file_path = params
                .get("file_path")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let content_or_url = params
                .get("content_or_url")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let tags = params
                .get("tags")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let asset_id = params
                .get("asset_id")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("mat-{}", now_ts));
            let asset = MaterialAsset {
                asset_id,
                title,
                kind,
                file_path,
                content_or_url,
                tags,
                use_count: 0,
                last_used_ts: 0,
                updated_at: now_ts,
            };
            let saved = store.upsert_material(&asset)?;
            Ok(json!({
                "material": saved,
                "materials": store.list_materials("", 60)?
            }))
        }
        "delete_material" => {
            let asset_id = req_str(params, "asset_id")?;
            let deleted = store.delete_material(&asset_id)?;
            Ok(json!({
                "deleted": deleted,
                "materials": store.list_materials("", 60)?
            }))
        }
        "scan_material_dir" => {
            let dir_str = req_str(params, "dir_path")?;
            let expanded = if let Some(rest) = dir_str.strip_prefix("~/") {
                std::env::var("HOME")
                    .map(|h| std::path::PathBuf::from(h).join(rest))
                    .unwrap_or_else(|_| std::path::PathBuf::from(&dir_str))
            } else {
                std::path::PathBuf::from(&dir_str)
            };
            let indexed = store.scan_material_directory(&expanded, 80)?;
            Ok(json!({
                "indexed": indexed,
                "materials": store.list_materials("", 80)?
            }))
        }
        "stage_material_send" => {
            let asset_id = req_str(params, "asset_id")?;
            let mode = params
                .get("mode")
                .and_then(|v| v.as_str())
                .unwrap_or("copy_text");
            let staged = stage_material_for_send(&store, &asset_id, mode)?;
            Ok(json!({
                "staged": staged,
                "materials": store.list_materials("", 60)?
            }))
        }
        "list_contacts" => Ok(json!({
            "contacts": store.list_contacts()?
        })),
        "upsert_contact" => {
            let contact_id = req_str(params, "contact_id")?;
            let display_name = req_str(params, "display_name")?;
            let organization_hint = params
                .get("organization_hint")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let role_hint = params
                .get("role_hint")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let entry = ContactEntry {
                contact_id: contact_id.clone(),
                display_name: display_name.clone(),
                organization_hint,
                role_hint: role_hint.clone(),
            };
            store.upsert_contact(&entry)?;

            let ensure_partner_session = params
                .get("ensure_partner_session")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let session_title_param = params
                .get("session_title")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let circle_param = params
                .get("circle")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let is_partner_role = role_hint
                .as_deref()
                .map(|r| r.contains("合作伙伴") || r.contains("渠道"))
                .unwrap_or(false);

            if ensure_partner_session || session_title_param.is_some() || circle_param.is_some() {
                let existing = store.get_session(&contact_id)?;
                let whitelisted = params
                    .get("whitelisted")
                    .and_then(|v| v.as_bool())
                    .unwrap_or_else(|| existing.as_ref().map(|s| s.whitelisted).unwrap_or(true));
                let title = session_title_param
                    .map(str::to_string)
                    .or_else(|| existing.as_ref().map(|s| s.title.clone()))
                    .unwrap_or_else(|| match role_hint.as_deref() {
                        Some(role) => format!("{}（{}）", display_name, role),
                        None => display_name.clone(),
                    });
                store.upsert_session(&contact_id, &title, false, 2, whitelisted, false)?;
                let target_circle = if let Some(c) = circle_param {
                    Some(CircleTier::from_str_lossy(c))
                } else if is_partner_role {
                    Some(CircleTier::NetworkNurture)
                } else {
                    None
                };
                if let Some(circle) = target_circle {
                    let _ = store.set_session_circle(&contact_id, circle, None)?;
                }
            }

            let channels = rebuild_virtual_channels(&mut store).unwrap_or_default();
            Ok(json!({
                "contact": entry,
                "contacts": store.list_contacts()?,
                "sessions": store.list_sessions()?,
                "channels": channels
            }))
        }
        "list_channels" => {
            let channels = store.list_virtual_channels()?;
            Ok(json!({
                "channels": channels,
                "last_channel_op": store.latest_channel_bind_op().ok().flatten()
            }))
        }
        "select_channel" => {
            let channel_id = req_str(params, "channel_id")?;
            let limit = params.get("limit").and_then(|v| v.as_u64()).unwrap_or(80) as usize;
            let channel = store
                .get_virtual_channel(&channel_id)?
                .ok_or_else(|| WeSlackError::InvalidInput(format!("未找到频道 {}", channel_id)))?;
            let spans = store.list_channel_spans(&channel_id, limit)?;
            let todos = store.list_channel_todos(&channel_id)?;
            Ok(json!({
                "channel": channel,
                "spans": spans,
                "todos": todos,
                "last_channel_op": store.latest_channel_bind_op().ok().flatten()
            }))
        }
        "create_channel" => {
            let display_name = req_str(params, "display_name")?;
            let kind = params
                .get("kind")
                .and_then(|v| v.as_str())
                .map(ChannelKind::from_str_lossy)
                .unwrap_or(ChannelKind::CustomerDeal);
            let circle = params
                .get("circle")
                .and_then(|v| v.as_str())
                .map(CircleTier::from_str_lossy)
                .unwrap_or(if kind == ChannelKind::FamilyPrivate {
                    CircleTier::FamilyInner
                } else {
                    CircleTier::ProspectFollowup
                });
            let primary_domain = params
                .get("primary_domain")
                .and_then(|v| v.as_str())
                .and_then(normalize_customer_domain);
            let now_ts = chrono::Utc::now().timestamp();
            let raw_slug: String = display_name
                .trim()
                .to_lowercase()
                .chars()
                .map(|c| if c.is_alphanumeric() || ('\u{4e00}'..='\u{9fff}').contains(&c) { c } else { '-' })
                .collect();
            let channel_id = format!("ch-manual-{}", now_ts);
            let slug = format!("{}-{}", raw_slug.trim_matches('-'), now_ts % 10000);
            let ch = store.upsert_virtual_channel(&VirtualChannel {
                channel_id: channel_id.clone(),
                slug,
                display_name: display_name.clone(),
                kind,
                circle,
                primary_domain: primary_domain.clone(),
                crm_account_hint: Some(display_name.clone()),
                summary_snapshot: String::new(),
                pinned: false,
                archived: false,
                span_count: 0,
                unread_span_count: 0,
                last_active_ts: now_ts,
                anchors: Vec::new(),
                created_at: now_ts,
                updated_at: now_ts,
            })?;
            let norm_name = display_name.trim().to_lowercase();
            if norm_name.chars().count() >= 2 && kind != ChannelKind::FamilyPrivate {
                let _ = store.upsert_channel_anchor(&ChannelAnchor {
                    anchor_id: format!("anc-name-{}-{}", channel_id, now_ts),
                    channel_id: channel_id.clone(),
                    anchor_type: AnchorType::CompanyName,
                    anchor_value: display_name.clone(),
                    normalized_value: norm_name,
                    weight: AnchorType::CompanyName.default_weight(),
                    is_mutex: true,
                    source: "user_confirmed".to_string(),
                    hit_count: 0,
                    created_at: now_ts,
                })?;
            }
            if let Some(dom) = primary_domain {
                let _ = store.upsert_channel_anchor(&ChannelAnchor {
                    anchor_id: format!("anc-dom-{}-{}", channel_id, now_ts),
                    channel_id: channel_id.clone(),
                    anchor_type: AnchorType::Domain,
                    anchor_value: dom.clone(),
                    normalized_value: dom,
                    weight: AnchorType::Domain.default_weight(),
                    is_mutex: true,
                    source: "user_confirmed".to_string(),
                    hit_count: 0,
                    created_at: now_ts,
                })?;
            }
            let channels = rebuild_virtual_channels(&mut store)?;
            let spans = store.list_channel_spans(&channel_id, 80)?;
            Ok(json!({
                "channel": store.get_virtual_channel(&channel_id)?.unwrap_or(ch),
                "channels": channels,
                "spans": spans
            }))
        }
        "confirm_proposed_channel" => {
            let span_id = req_str(params, "span_id")?;
            let display_name = req_str(params, "display_name")?;
            let primary_domain = params
                .get("primary_domain")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let bind_people: Vec<String> = params
                .get("bind_people")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let extra_aliases: Vec<String> = params
                .get("extra_aliases")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let (channel, op) = confirm_proposed_channel(
                &mut store,
                &span_id,
                &display_name,
                primary_domain,
                &bind_people,
                &extra_aliases,
            )?;
            let channels = store.list_virtual_channels()?;
            let spans = store.list_channel_spans(&channel.channel_id, 80)?;
            let triage_spans = store.list_channel_spans(TRIAGE_INBOX_CHANNEL_ID, 80)?;
            Ok(json!({
                "channel": channel,
                "op": op,
                "channels": channels,
                "spans": spans,
                "triage_spans": triage_spans
            }))
        }
        "assign_span_channel" => {
            let span_id = req_str(params, "span_id")?;
            let target_channel_id = req_str(params, "target_channel_id")?;
            let learn_people: Vec<String> = params
                .get("learn_people")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let learn_domains: Vec<String> = params
                .get("learn_domains")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let (span, op) = assign_span_to_channel(
                &mut store,
                &span_id,
                &target_channel_id,
                &learn_people,
                &learn_domains,
            )?;
            let channels = store.list_virtual_channels()?;
            let target_spans = store.list_channel_spans(&target_channel_id, 80)?;
            let triage_spans = store.list_channel_spans(TRIAGE_INBOX_CHANNEL_ID, 80)?;
            Ok(json!({
                "span": span,
                "op": op,
                "channels": channels,
                "spans": target_spans,
                "triage_spans": triage_spans
            }))
        }
        "split_message_span" => {
            let span_id = req_str(params, "span_id")?;
            let split_at_message_id = req_str(params, "split_at_message_id")?;
            let target_channel_for_tail = params
                .get("target_channel_id")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty());
            let (head, tail, op) =
                store.split_span_at_message(&span_id, &split_at_message_id, target_channel_for_tail)?;
            let channels = store.list_virtual_channels()?;
            let spans = store.list_channel_spans(&head.channel_id, 80)?;
            Ok(json!({
                "head_span": head,
                "tail_span": tail,
                "op": op,
                "channels": channels,
                "spans": spans
            }))
        }
        "upsert_channel_anchor" => {
            let channel_id = req_str(params, "channel_id")?;
            let anchor_value = req_str(params, "anchor_value")?;
            let anchor_type = params
                .get("anchor_type")
                .and_then(|v| v.as_str())
                .map(AnchorType::from_str_lossy)
                .unwrap_or(AnchorType::CompanyName);
            let normalized = if anchor_type == AnchorType::Domain {
                normalize_customer_domain(&anchor_value)
                    .ok_or_else(|| WeSlackError::InvalidInput("请输入有效的企业域名（不能是公共工具域名）".into()))?
            } else {
                anchor_value.trim().to_lowercase()
            };
            let now_ts = chrono::Utc::now().timestamp();
            let anchor = store.upsert_channel_anchor(&ChannelAnchor {
                anchor_id: format!("anc-u-{}-{}", now_ts, normalized.len()),
                channel_id: channel_id.clone(),
                anchor_type,
                anchor_value: anchor_value.trim().to_string(),
                normalized_value: normalized,
                weight: anchor_type.default_weight(),
                is_mutex: anchor_type.default_is_mutex(),
                source: "user_confirmed".to_string(),
                hit_count: 0,
                created_at: now_ts,
            })?;
            let channels = rebuild_virtual_channels(&mut store)?;
            let spans = store.list_channel_spans(&channel_id, 80)?;
            Ok(json!({
                "anchor": anchor,
                "channel": store.get_virtual_channel(&channel_id)?,
                "channels": channels,
                "spans": spans
            }))
        }
        "delete_channel_anchor" => {
            let anchor_id = req_str(params, "anchor_id")?;
            let deleted = store.delete_channel_anchor(&anchor_id)?;
            let channels = rebuild_virtual_channels(&mut store)?;
            Ok(json!({
                "deleted": deleted,
                "channels": channels
            }))
        }
        "set_session_routing" => {
            let sid = req_str(params, "session_id")?;
            let mode_raw = req_str(params, "routing_mode")?;
            let mode = SessionRoutingMode::from_str_lossy(&mode_raw);
            let bound = params
                .get("bound_channel_id")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty());
            let updated = store.set_session_routing(&sid, mode, bound)?;
            let channels = rebuild_virtual_channels(&mut store)?;
            Ok(json!({
                "session": updated,
                "sessions": store.list_sessions()?,
                "channels": channels
            }))
        }
        "undo_channel_op" => {
            let op_id = params.get("op_id").and_then(|v| v.as_i64());
            let undone = store.undo_channel_bind_op(op_id)?;
            let channels = rebuild_virtual_channels(&mut store)?;
            let active_id = if store.get_virtual_channel(&undone.prev_channel_id)?.is_some() {
                undone.prev_channel_id.clone()
            } else {
                TRIAGE_INBOX_CHANNEL_ID.to_string()
            };
            let spans = store.list_channel_spans(&active_id, 80)?;
            Ok(json!({
                "undone_op": undone,
                "active_channel_id": active_id,
                "channels": channels,
                "spans": spans,
                "last_channel_op": store.latest_channel_bind_op().ok().flatten()
            }))
        }
        "rebuild_channels" => {
            let channels = rebuild_virtual_channels(&mut store)?;
            let active_id = params
                .get("channel_id")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| {
                    channels
                        .iter()
                        .find(|c| c.channel_id == TRIAGE_INBOX_CHANNEL_ID && c.span_count > 0)
                        .map(|c| c.channel_id.clone())
                })
                .or_else(|| channels.first().map(|c| c.channel_id.clone()));
            let spans = match active_id.as_deref() {
                Some(cid) => store.list_channel_spans(cid, 80)?,
                None => Vec::new(),
            };
            Ok(json!({
                "channels": channels,
                "active_channel_id": active_id,
                "spans": spans
            }))
        }
        "workspace_bindings" => {
            let bindings = crate::workspace_binding::load_workspace_bindings();
            Ok(json!({ "bindings": bindings }))
        }
        "resolve_session_media" => {
            let sid = req_str(params, "session_id")?;
            let limit = params
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(60)
                .clamp(1, 300) as usize;
            let messages = store.get_recent_session_messages(&sid, limit)?;
            let img_queries: Vec<(String, i64)> = messages
                .iter()
                .filter(|m| m.msg_type.eq_ignore_ascii_case("image"))
                .map(|m| (m.message_id.clone(), m.timestamp))
                .collect();
            let cache_root = db_path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            let resolved = crate::wechat_media::resolve_session_decrypted_images(
                cache_root,
                &sid,
                &img_queries,
            );
            let mut items: Vec<crate::wechat_media::DecryptedMediaItem> = messages
                .iter()
                .filter_map(|m| {
                    let path = resolved.get(&m.message_id)?;
                    let ext = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("jpg")
                        .to_string();
                    Some(crate::wechat_media::DecryptedMediaItem {
                        message_id: m.message_id.clone(),
                        path: path.to_string_lossy().to_string(),
                        ext,
                    })
                })
                .collect();
            items.sort_by(|a, b| a.message_id.cmp(&b.message_id));
            Ok(json!({
                "session_id": sid,
                "count": items.len(),
                "items": items
            }))
        }
        "transcribe_voice_message" => {
            let message_id = req_str(params, "message_id")?;
            let (record, message) =
                crate::wechat_voice::transcribe_voice_message(&store, &message_id)?;
            Ok(json!({
                "record": record,
                "message": message
            }))
        }
        "transcribe_session_voices" => {
            let sid = params
                .get("session_id")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty());
            let limit = params.get("limit").and_then(|v| v.as_u64()).unwrap_or(5) as usize;
            let records = crate::wechat_voice::transcribe_session_voices(&store, sid, limit)?;
            Ok(json!({
                "transcribed": records.len(),
                "records": records
            }))
        }
        "list_memories" => {
            let kind = params
                .get("kind")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty() && *s != "all")
                .map(crate::models::MemoryEntityKind::parse);
            let query = params.get("query").and_then(|v| v.as_str()).unwrap_or("");
            let include_family = params
                .get("include_family")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let limit = params.get("limit").and_then(|v| v.as_u64()).unwrap_or(80) as usize;
            let memories_raw = store.list_memory_profiles(kind, query, include_family, limit)?;
            let memories: Vec<Value> =
                crate::memory::enrich_memory_profiles_batch(&store, &memories_raw);
            Ok(json!({ "memories": memories }))
        }
        "synthesize_memories" => {
            let now_ts = chrono::Utc::now().timestamp();
            let written = crate::memory::synthesize_memories(&store, now_ts)?;
            let memories_raw = store.list_memory_profiles(None, "", true, 80)?;
            let memories: Vec<Value> =
                crate::memory::enrich_memory_profiles_batch(&store, &memories_raw);
            Ok(json!({
                "synthesized": written,
                "memories": memories
            }))
        }
        "upsert_memory" => {
            let title = req_str(params, "title")?;
            let now_ts = chrono::Utc::now().timestamp();
            let kind = params
                .get("kind")
                .and_then(|v| v.as_str())
                .map(crate::models::MemoryEntityKind::parse)
                .unwrap_or(crate::models::MemoryEntityKind::Person);
            let memory_id = params
                .get("memory_id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("mem-{}-{}", kind.as_str(), now_ts));
            let existing = store.get_memory_profile(&memory_id)?;
            let circle = params
                .get("circle")
                .and_then(|v| v.as_str())
                .map(CircleTier::from_str_lossy)
                .or_else(|| existing.as_ref().map(|e| e.circle))
                .unwrap_or(CircleTier::CustomerDelivery);
            let parse_str_list = |key: &str, fallback: Vec<String>| -> Vec<String> {
                if let Some(arr) = params.get(key).and_then(|v| v.as_array()) {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string))
                        .collect()
                } else if let Some(s) = params.get(key).and_then(|v| v.as_str()) {
                    s.lines()
                        .flat_map(|l| l.split('；'))
                        .map(str::trim)
                        .filter(|x| !x.is_empty())
                        .map(str::to_string)
                        .collect()
                } else {
                    fallback
                }
            };
            let prev = existing.unwrap_or(crate::models::MemoryProfile {
                memory_id: memory_id.clone(),
                kind,
                title: title.clone(),
                subtitle: String::new(),
                circle,
                summary: String::new(),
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
                updated_ts: now_ts,
            });
            let profile = crate::models::MemoryProfile {
                memory_id,
                kind,
                title,
                subtitle: params
                    .get("subtitle")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
                    .unwrap_or(prev.subtitle),
                circle,
                summary: params
                    .get("summary")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
                    .unwrap_or(prev.summary),
                key_facts: parse_str_list("key_facts", prev.key_facts),
                commitments: parse_str_list("commitments", prev.commitments),
                preferences: parse_str_list("preferences", prev.preferences),
                linked_session_ids: parse_str_list("linked_session_ids", prev.linked_session_ids),
                linked_channel_id: params
                    .get("linked_channel_id")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
                    .or(prev.linked_channel_id),
                workspace_path: params
                    .get("workspace_path")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .or(prev.workspace_path),
                recent_files: parse_str_list("recent_files", prev.recent_files),
                pinned: params.get("pinned").and_then(|v| v.as_bool()).unwrap_or(prev.pinned),
                manual_notes: params
                    .get("manual_notes")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
                    .unwrap_or(prev.manual_notes),
                source_count: prev.source_count.max(1),
                updated_ts: now_ts,
            };
            let saved = crate::memory::upsert_memory_profile_guarded(&store, &profile, false)?;
            let memories_raw = store.list_memory_profiles(None, "", true, 80)?;
            let memories: Vec<Value> =
                crate::memory::enrich_memory_profiles_batch(&store, &memories_raw);
            Ok(json!({
                "memory": crate::memory::enrich_memory_profile_json(&store, &saved),
                "memories": memories
            }))
        }
        "delete_memory" => {
            let memory_id = req_str(params, "memory_id")?;
            let deleted = store.delete_memory_profile(&memory_id)?;
            let memories_raw = store.list_memory_profiles(None, "", true, 80)?;
            let memories: Vec<Value> =
                crate::memory::enrich_memory_profiles_batch(&store, &memories_raw);
            Ok(json!({
                "deleted": deleted,
                "memories": memories
            }))
        }
        "promote_entry_to_memory" => {
            let id = params
                .get("id")
                .and_then(|v| v.as_i64())
                .ok_or_else(|| WeSlackError::InvalidInput("缺少深析台账 id".to_string()))?;
            let now_ts = chrono::Utc::now().timestamp();
            let memory = crate::memory::promote_analysis_entry_to_memory(&store, id, now_ts)?;
            let memories_raw = store.list_memory_profiles(None, "", true, 80)?;
            let memories: Vec<Value> =
                crate::memory::enrich_memory_profiles_batch(&store, &memories_raw);
            Ok(json!({
                "memory": crate::memory::enrich_memory_profile_json(&store, &memory),
                "memories": memories
            }))
        }
        "agent_skills" => {
            let skills = crate::skills_registry::discover_local_skills();
            Ok(json!({ "skills": skills }))
        }
        "agent_extract_deliverables" => {
            let task_id = params
                .get("task_id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let (text, run_dir, ws_dir) = if let Some(tid) = task_id {
                let task = store
                    .get_agent_task(tid)?
                    .ok_or_else(|| WeSlackError::InvalidInput(format!("任务 {} 不存在", tid)))?;
                let rd = crate::agent_tasks::task_workspace(db_path, tid);
                let ws = crate::workspace_binding::find_binding_for_session(
                    &task.source_session_id,
                    &task.source_session_title,
                )
                .map(|b| b.workspace_path);
                (task.result, Some(rd), ws)
            } else {
                let raw_text = params.get("text").and_then(|v| v.as_str()).unwrap_or("");
                (raw_text.to_string(), None, None)
            };
            let deliverables = crate::handoff::extract_deliverables(
                &text,
                run_dir.as_deref(),
                ws_dir.as_deref(),
            );
            Ok(json!({ "deliverables": deliverables }))
        }
        "agent_handoff_stage" => {
            let mode = params
                .get("mode")
                .and_then(|v| v.as_str())
                .unwrap_or("copy_reply");
            let text = params.get("text").and_then(|v| v.as_str());
            let session_id = params
                .get("session_id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let mut file_paths: Vec<String> = params
                .get("file_paths")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            if let Some(single) = params
                .get("file_path")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if !file_paths.iter().any(|p| p == single) {
                    file_paths.push(single.to_string());
                }
            }
            let activate_wechat = params
                .get("activate_wechat")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let now_ts = chrono::Utc::now().timestamp();
            if let (Some(sid), Some(staged_body)) = (session_id, text.map(str::trim).filter(|s| !s.is_empty())) {
                if matches!(mode, "copy_reply" | "bundle_handoff") {
                    let baseline = find_reply_baseline_for_session(&store, sid);
                    let circle = store
                        .get_session(sid)
                        .ok()
                        .flatten()
                        .map(|s| s.circle)
                        .unwrap_or(CircleTier::CustomerDelivery);
                    let (fb_action, orig) = match baseline.as_deref() {
                        Some(orig) if orig.trim() != staged_body => ("draft_edit", orig.trim()),
                        Some(orig) => ("handoff_copied", orig.trim()),
                        None => ("handoff_copied", ""),
                    };
                    let _ = crate::ops_engine::record_feedback_event(
                        store.raw_conn(),
                        fb_action,
                        "handoff",
                        sid,
                        sid,
                        "",
                        circle.as_str(),
                        "",
                        "",
                        orig,
                        staged_body,
                        now_ts,
                    );
                }
            }
            let staged = crate::handoff::stage_agent_handoff_multi(
                Some(db_path),
                session_id,
                mode,
                text,
                &file_paths,
                activate_wechat,
            )?;
            Ok(json!({ "staged": staged }))
        }
        "provider_presets" => Ok(json!({ "presets": list_provider_presets() })),
        "get_agent_persona" => Ok(json!({ "persona": store.load_agent_persona()? })),
        "save_agent_persona" => {
            let incoming: PersonalAgentPersona = serde_json::from_value(
                params
                    .get("persona")
                    .cloned()
                    .unwrap_or_else(|| params.clone()),
            )
            .map_err(|e| WeSlackError::InvalidInput(format!("分身人设格式无效: {}", e)))?;
            let saved = store.save_agent_persona(&incoming)?;
            crate::personal_brain::invalidate_owner_voice_cache();
            Ok(json!({ "persona": saved }))
        }
        "generate_personal_brief" => {
            let brief = crate::memory::generate_personal_brief(&store)?;
            Ok(json!({ "brief": brief }))
        }
        "push_personal_brief" => {
            let target = req_str(params, "target")?;
            let dry_run = params.get("dry_run").and_then(|v| v.as_bool()).unwrap_or(false);
            let brief = crate::memory::generate_personal_brief(&store)?;
            let settings = store.load_settings()?;
            let (url, label) = match target.as_str() {
                "feishu" => (settings.feishu_webhook_url, "飞书群机器人"),
                "wecom" => (settings.wecom_webhook_url, "企业微信群机器人"),
                "dingtalk" => (settings.dingtalk_webhook_url, "钉钉机器人"),
                other => {
                    return Err(WeSlackError::InvalidInput(format!(
                        "暂不支持将该简报推送至: {}",
                        other
                    )))
                }
            };
            let payload = build_im_brief_payload(&target, &brief.headline, &brief.markdown_digest);
            if dry_run || url.trim().is_empty() {
                return Ok(json!({
                    "brief": brief,
                    "receipt": {
                        "target": label,
                        "status_code": 200,
                        "delivered_at": chrono::Utc::now().to_rfc3339(),
                        "mapped_payload": payload,
                        "mode": "template_preview"
                    }
                }));
            }
            let receipt = deliver_webhook_json(label, &url, payload)?;
            Ok(json!({ "brief": brief, "receipt": receipt }))
        }
        "export_todo_ics" => {
            let todo_id = req_str(params, "todo_id")?;
            let open_in_finder = params
                .get("open_in_finder")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let todo = store.get_todo(&todo_id)?;
            let now_ts = chrono::Utc::now().timestamp();
            let parsed_ts = todo
                .due_hint
                .as_deref()
                .and_then(|h| crate::temporal::parse_temporal_expression(h, now_ts))
                .map(|span| span.due_at_ts)
                .unwrap_or(now_ts + 3600);
            let cal_dir = db_path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."))
                .join("calendar");
            let desc = format!(
                "来源群聊：{}\n责任人：{}\n原话摘录：{}",
                todo.session_title, todo.owner_name, todo.source_excerpt
            );
            let exported = crate::handoff::export_calendar_ics(
                &cal_dir,
                &todo.todo_id,
                &todo.title,
                &desc,
                parsed_ts,
                open_in_finder,
            )?;
            Ok(json!({ "calendar": exported }))
        }
        "extract_image_text" => {
            let message_id = req_str(params, "message_id")?;
            let explicit_path = params
                .get("image_path")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(Path::new);
            let (record, message) =
                crate::wechat_ocr::extract_message_image_ocr(&store, &message_id, explicit_path)?;
            Ok(json!({
                "record": record,
                "message": message
            }))
        }
        "sync_wechat_favorites" => {
            let limit = params.get("limit").and_then(|v| v.as_u64()).unwrap_or(30) as usize;
            let query = params
                .get("query")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty());
            let settings = store.load_settings()?;
            let vault = build_vault_adapter(&settings);
            let favorites = vault.fetch_favorites(limit, query)?;
            let now_ts = chrono::Utc::now().timestamp();
            let mut imported = 0usize;
            for fav in &favorites {
                let title_preview: String = fav.summary.chars().take(36).collect();
                let asset = MaterialAsset {
                    asset_id: format!("fav-{}", fav.fav_id),
                    title: if title_preview.is_empty() {
                        format!("微信收藏 · {}", fav.fav_type)
                    } else {
                        title_preview
                    },
                    kind: if fav.summary.contains("http://") || fav.summary.contains("https://") {
                        MaterialKind::Link
                    } else {
                        MaterialKind::Snippet
                    },
                    file_path: String::new(),
                    content_or_url: fav.summary.clone(),
                    tags: format!("微信收藏,{}", fav.fav_type),
                    use_count: 0,
                    last_used_ts: 0,
                    updated_at: now_ts,
                };
                store.upsert_material(&asset)?;
                imported += 1;
            }
            Ok(json!({
                "imported": imported,
                "materials": store.list_materials("", 80)?
            }))
        }
        "sync_contact_moments" => {
            let sid = req_str(params, "session_id")?;
            let limit = params.get("limit").and_then(|v| v.as_u64()).unwrap_or(8) as usize;
            let session = store
                .get_session(&sid)?
                .ok_or_else(|| WeSlackError::SessionNotWhitelisted(sid.clone()))?;
            if !session.whitelisted || session.blacklisted {
                return Err(WeSlackError::SessionNotWhitelisted(sid));
            }
            if session.circle == CircleTier::FamilyInner {
                return Err(WeSlackError::InvalidInput(
                    "「家人与至亲」圈层受本机隐私硬锁保护，禁止同步朋友圈至业务人脉动态".to_string(),
                ));
            }
            let settings = store.load_settings()?;
            let vault = build_vault_adapter(&settings);
            let moments = vault.fetch_contact_moments(&session.session_id, &session.title, session.circle, limit)?;
            for m in &moments {
                store.upsert_contact_moment(m)?;
            }
            let memories_raw = store.list_memory_profiles(None, "", true, 80)?;
            let memories: Vec<Value> =
                crate::memory::enrich_memory_profiles_batch(&store, &memories_raw);
            Ok(json!({
                "synced": moments.len(),
                "moments": moments,
                "memories": memories
            }))
        }
        "local_runtime_status" => {
            let settings = store.load_settings()?;
            let cfg = load_provider_config(Some(&settings));
            Ok(crate::local_runtime::probe_local_inference_runtime(&cfg))
        }
        "local_runtime_control" => {
            let settings = store.load_settings()?;
            let cfg = load_provider_config(Some(&settings));
            let action = req_str(params, "action")?;
            let model_path = params.get("model_path").and_then(|v| v.as_str());
            let port = params.get("port").and_then(|v| v.as_u64()).unwrap_or(8080) as u16;
            crate::local_runtime::control_local_llama_server(&action, model_path, port, &cfg)
        }
        "hardware_pod_status" => Ok(crate::hardware_pod::hardware_pod_status(db_path)),
        "hardware_pod_rehearse" => {
            let sid = req_str(params, "session_id")?;
            let reply_text = params.get("reply_text").and_then(|v| v.as_str());
            let file_path = params.get("file_path").and_then(|v| v.as_str());
            let stage_clipboard = params
                .get("stage_clipboard")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let activate_wechat = params
                .get("activate_wechat")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let dispatch_usb = params
                .get("dispatch_usb")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let receipt = crate::hardware_pod::rehearse_or_dispatch_pod(
                db_path,
                &store,
                &sid,
                reply_text,
                file_path,
                stage_clipboard,
                activate_wechat,
                dispatch_usb,
            )?;
            Ok(json!({
                "receipt": receipt,
                "pod_status": crate::hardware_pod::hardware_pod_status(db_path)
            }))
        }
        "sanitize_personal_agent" => {
            let now_ts = chrono::Utc::now().timestamp();
            let report = crate::personal_brain::sanitize_personal_agent_database(&mut store, now_ts)?;
            crate::personal_brain::invalidate_owner_voice_cache();
            let memories_raw = store.list_memory_profiles(None, "", true, 80)?;
            let memories: Vec<Value> =
                crate::memory::enrich_memory_profiles_batch(&store, &memories_raw);
            Ok(json!({
                "report": report,
                "sessions": store.list_sessions()?,
                "channels": store.list_virtual_channels()?,
                "proactive_items": store.list_proactive_items(None, false, 60)?,
                "agent_tasks": store.list_agent_tasks(30)?,
                "memory_profiles": memories,
                "owner_voice_profile": crate::personal_brain::learn_owner_voice_profile(&store),
                "daemon_status": read_daemon_status(db_path, &store)
            }))
        }
        "filehelper_poll" => {
            let now_ts = chrono::Utc::now().timestamp();
            let force_latest = params
                .get("force_latest")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let allow_live = params
                .get("allow_live_model")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let receipts = crate::personal_brain::process_filehelper_remote_commands(
                db_path,
                now_ts,
                allow_live,
                force_latest,
            )?;
            let chief_id = crate::models::CHIEF_OF_STAFF_CHAT_ID;
            Ok(json!({
                "receipts": receipts,
                "chief_chat_id": chief_id,
                "chief_turns": store.list_agent_turns(chief_id, 60).unwrap_or_default(),
                "proactive_items": store.list_proactive_items(None, false, 60)?
            }))
        }
        "commitments_list" => {
            let scope_kind = params
                .get("scope_kind")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty());
            let scope_id = params
                .get("scope_id")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty());
            let status = params
                .get("status")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty());
            let include_family = params
                .get("include_family")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let commitments = crate::ops_engine::list_commitments(
                store.raw_conn(),
                scope_kind,
                scope_id,
                status,
                include_family,
            )?;
            Ok(json!({ "commitments": commitments }))
        }
        "commitment_upsert" => {
            let input: crate::ops_engine::CommitmentUpsertInput =
                serde_json::from_value(params.clone())
                    .map_err(|e| WeSlackError::InvalidInput(format!("约定参数无效: {e}")))?;
            let now_ts = chrono::Utc::now().timestamp();
            let res = crate::ops_engine::upsert_commitment(store.raw_conn(), &input, now_ts)?;
            let _ = store.bump_proactive_rev();
            Ok(serde_json::to_value(res).unwrap_or_default())
        }
        "commitment_close" => {
            let commitment_id = req_str(params, "commitment_id")?;
            let status = params
                .get("status")
                .and_then(|v| v.as_str())
                .unwrap_or("fulfilled");
            let close_reason = params
                .get("close_reason")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let now_ts = chrono::Utc::now().timestamp();
            let commitment = crate::ops_engine::close_commitment(
                store.raw_conn(),
                &commitment_id,
                status,
                close_reason,
                now_ts,
            )?;
            let _ = store.bump_proactive_rev();
            Ok(json!({ "commitment": commitment }))
        }
        "session_agent_pause" => {
            let sid = req_str(params, "session_id")?;
            let now_ts = chrono::Utc::now().timestamp();
            let paused_until_ts = params
                .get("paused_until_ts")
                .and_then(|v| v.as_i64())
                .unwrap_or_else(|| {
                    let hours = params
                        .get("hours")
                        .and_then(|v| v.as_i64())
                        .unwrap_or(6)
                        .clamp(1, 24 * 30);
                    now_ts.saturating_add(hours.saturating_mul(3600))
                });
            let reason = params
                .get("reason")
                .and_then(|v| v.as_str())
                .unwrap_or("manual_pause");
            store.set_session_agent_pause(&sid, paused_until_ts, reason)?;
            let is_family = store
                .get_session(&sid)?
                .map(|s| s.circle == CircleTier::FamilyInner)
                .unwrap_or(false);
            let _ = crate::ops_engine::append_audit_event(
                store.raw_conn(),
                now_ts,
                "owner",
                "session_agent_pause",
                "session",
                &sid,
                "{}",
                &json!({ "paused_until_ts": paused_until_ts, "reason": reason }).to_string(),
                "{}",
                is_family,
            );
            Ok(json!({
                "session": store.get_session(&sid)?,
                "paused_until_ts": paused_until_ts,
                "reason": reason
            }))
        }
        "session_agent_resume" => {
            let sid = req_str(params, "session_id")?;
            let now_ts = chrono::Utc::now().timestamp();
            let latest_owner_ts = store.latest_non_ack_owner_reply_ts(&sid).unwrap_or(0);
            if latest_owner_ts > 0 {
                let _ = store.engine_set(
                    &format!("owner_takeover_seen_ts:{sid}"),
                    &latest_owner_ts.to_string(),
                );
            }
            store.set_session_agent_pause(&sid, 0, "")?;
            let is_family = store
                .get_session(&sid)?
                .map(|s| s.circle == CircleTier::FamilyInner)
                .unwrap_or(false);
            let _ = crate::ops_engine::append_audit_event(
                store.raw_conn(),
                now_ts,
                "owner",
                "session_agent_resume",
                "session",
                &sid,
                "{}",
                &json!({ "paused_until_ts": 0 }).to_string(),
                "{}",
                is_family,
            );
            Ok(json!({
                "session": store.get_session(&sid)?
            }))
        }
        "followup_draft_generate" => {
            let sid = req_str(params, "session_id")?;
            let save = params.get("save").and_then(|v| v.as_bool()).unwrap_or(false);
            let user_hint = params
                .get("user_hint")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let window_limit = params
                .get("window_limit")
                .and_then(|v| v.as_u64())
                .map(|n| n as usize);
            let now_ts = chrono::Utc::now().timestamp();
            // 严格只读（红线 #1）：绝不写入 messages 或外发微信；同时返回向后兼容的 draft 与双策略回复包
            let bundle = crate::ops_engine::generate_dual_strategy_replies(
                &store,
                &sid,
                user_hint,
                window_limit,
                save,
                false,
                now_ts,
            )?;
            let draft = bundle.suggested_reply.clone().unwrap_or_default();
            Ok(json!({
                "session_id": sid,
                "draft": draft,
                "sources": bundle.sources,
                "source_kind": bundle.source_kind,
                "bundle": bundle
            }))
        }
        "generate_dual_strategy_replies" => {
            let sid = req_str(params, "session_id")?;
            let save = params.get("save").and_then(|v| v.as_bool()).unwrap_or(false);
            let use_llm = params
                .get("use_llm")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let user_hint = params
                .get("user_hint")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let window_limit = params
                .get("window_limit")
                .and_then(|v| v.as_u64())
                .map(|n| n as usize);
            let now_ts = chrono::Utc::now().timestamp();
            let bundle = crate::ops_engine::generate_dual_strategy_replies(
                &store,
                &sid,
                user_hint,
                window_limit,
                save,
                use_llm,
                now_ts,
            )?;
            Ok(json!({
                "session_id": sid,
                "bundle": bundle
            }))
        }
        "session_sales_audit" => {
            let sid = req_str(params, "session_id")?;
            let window_limit = params
                .get("window_limit")
                .and_then(|v| v.as_u64())
                .map(|n| n as usize)
                .unwrap_or(crate::sales_audit::DEFAULT_SALES_AUDIT_WINDOW);
            let transcript = crate::ops_engine::build_numbered_session_transcript(
                &store,
                &sid,
                window_limit,
            )?;
            let report = crate::sales_audit::audit_session_transcript(&sid, &transcript);
            Ok(json!({
                "report": report,
                "transcript": transcript
            }))
        }
        "session_draft_get" => {
            let sid = req_str(params, "session_id")?;
            let draft = crate::ops_engine::get_session_draft(store.raw_conn(), &sid)?;
            Ok(json!({ "draft": draft }))
        }
        "session_draft_save" => {
            let sid = req_str(params, "session_id")?;
            let draft_text = params
                .get("draft_text")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let source_kind = params
                .get("source_kind")
                .and_then(|v| v.as_str())
                .unwrap_or("manual");
            let now_ts = chrono::Utc::now().timestamp();
            let baseline = find_reply_baseline_for_session(&store, &sid);
            let draft = crate::ops_engine::save_session_draft(
                store.raw_conn(),
                &sid,
                draft_text,
                source_kind,
                now_ts,
            )?;
            let trimmed_new = draft_text.trim();
            if source_kind == "manual" && !trimmed_new.is_empty() {
                if let Some(orig) = baseline.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    if orig != trimmed_new {
                        let circle = store
                            .get_session(&sid)
                            .ok()
                            .flatten()
                            .map(|s| s.circle)
                            .unwrap_or(CircleTier::CustomerDelivery);
                        let _ = crate::ops_engine::record_feedback_event(
                            store.raw_conn(),
                            "draft_edit",
                            "session_draft",
                            &sid,
                            &sid,
                            "",
                            circle.as_str(),
                            "",
                            "",
                            orig,
                            trimmed_new,
                            now_ts,
                        );
                    }
                }
            }
            Ok(json!({ "draft": draft }))
        }
        "session_draft_clear" => {
            let sid = req_str(params, "session_id")?;
            crate::ops_engine::clear_session_draft(store.raw_conn(), &sid)?;
            Ok(json!({ "cleared": true, "session_id": sid }))
        }
        "agenda_availability" => {
            let date_str = req_str(params, "date")?;
            let duration_minutes = params
                .get("duration_minutes")
                .and_then(|v| v.as_i64())
                .unwrap_or(30)
                .clamp(5, 480);
            let work_start = params
                .get("work_start")
                .and_then(|v| v.as_str())
                .unwrap_or("09:00");
            let work_end = params
                .get("work_end")
                .and_then(|v| v.as_str())
                .unwrap_or("18:00");
            let tz_offset_secs = params
                .get("tz_offset_secs")
                .and_then(|v| v.as_i64())
                .map(|n| n as i32);
            let slots = crate::ops_engine::query_agenda_availability(
                store.raw_conn(),
                &date_str,
                duration_minutes,
                work_start,
                work_end,
                tz_offset_secs,
            )?;
            Ok(json!({ "date": date_str, "slots": slots }))
        }
        "agenda_conflicts_check" => {
            let start_ts = params
                .get("start_ts")
                .and_then(|v| v.as_i64())
                .ok_or_else(|| WeSlackError::InvalidInput("缺少必填参数 `start_ts`".into()))?;
            let duration_minutes = params
                .get("duration_minutes")
                .and_then(|v| v.as_i64())
                .unwrap_or(30)
                .clamp(5, 480);
            let conflicts = crate::ops_engine::query_agenda_conflicts(
                store.raw_conn(),
                start_ts,
                duration_minutes,
            )?;
            Ok(json!({
                "start_ts": start_ts,
                "duration_minutes": duration_minutes,
                "conflicts": conflicts
            }))
        }
        "unified_counters" => {
            let include_family = params
                .get("include_family")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let now_ts = chrono::Utc::now().timestamp();
            let counters = crate::ops_engine::compute_unified_counters(
                store.raw_conn(),
                now_ts,
                include_family,
            )?;
            Ok(serde_json::to_value(counters).unwrap_or_default())
        }
        "audit_events_list" => {
            let entity_type = params
                .get("entity_type")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty());
            let entity_id = params
                .get("entity_id")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty());
            let limit = params
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(50)
                .clamp(1, 500) as usize;
            let events = crate::ops_engine::list_audit_events(
                store.raw_conn(),
                entity_type,
                entity_id,
                limit,
            )?;
            Ok(json!({ "events": events }))
        }
        "audit_verify" => {
            let report = crate::ops_engine::verify_audit_chain(store.raw_conn())?;
            Ok(serde_json::to_value(report).unwrap_or_default())
        }
        "entity_lineage" => {
            let entity_type = req_str(params, "entity_type")?;
            let entity_id = req_str(params, "entity_id")?;
            let links = crate::ops_engine::get_entity_lineage(
                store.raw_conn(),
                &entity_type,
                &entity_id,
            )?;
            Ok(json!({ "links": links }))
        }
        "snapshot_create" => {
            let kind = params
                .get("kind")
                .and_then(|v| v.as_str())
                .unwrap_or("manual");
            let info =
                crate::ops_engine::create_atomic_snapshot(store.raw_conn(), db_path, kind)?;
            let _ = crate::ops_engine::append_audit_event(
                store.raw_conn(),
                chrono::Utc::now().timestamp(),
                "owner",
                "snapshot_create",
                "snapshot",
                &info.filename,
                "{}",
                &serde_json::to_string(&info).unwrap_or_else(|_| "{}".to_string()),
                "{}",
                false,
            );
            Ok(serde_json::to_value(info).unwrap_or_default())
        }
        "get_entity_journey" => {
            let memory_id = params
                .get("memory_id")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty());
            let session_id = params
                .get("session_id")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty());
            let query = params
                .get("query")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty());
            let include_family = params
                .get("include_family")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let report = crate::intel_reasoner::build_entity_journey(
                store.raw_conn(),
                memory_id,
                session_id,
                query,
                include_family,
            )?;
            Ok(serde_json::to_value(report).unwrap_or_default())
        }
        "get_graph_neighbors" => {
            let node_id = params
                .get("node_id")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty());
            let query = params
                .get("query")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty());
            let kinds: Vec<String> = params
                .get("kinds")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let hops = params
                .get("hops")
                .and_then(|v| v.as_u64())
                .unwrap_or(1)
                .clamp(1, 2) as u8;
            let include_family = params
                .get("include_family")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let allow_one_to_one = params
                .get("allow_one_to_one")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let limit = params
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(40)
                .clamp(1, 200) as usize;
            let resync = params
                .get("resync")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let node_count: i64 = store
                .raw_conn()
                .query_row("SELECT COUNT(*) FROM kg_nodes", [], |r| r.get(0))
                .unwrap_or(0);
            if resync || node_count == 0 {
                let _ = crate::intel_graph::sync_knowledge_graph(
                    store.raw_conn(),
                    chrono::Utc::now().timestamp(),
                );
            }
            let res = crate::intel_graph::graph_neighbors(
                store.raw_conn(),
                node_id,
                query,
                &kinds,
                hops,
                include_family,
                allow_one_to_one,
                limit,
            )?;
            Ok(serde_json::to_value(res).unwrap_or_default())
        }
        "chief_investigate" => {
            let query = req_str(params, "query")?;
            let max_rounds = params
                .get("max_rounds")
                .and_then(|v| v.as_u64())
                .map(|n| n.clamp(1, 3) as u8);
            let include_family = params
                .get("include_family")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let focus: Option<crate::session_focus::ConversationFocus> = params
                .get("focus")
                .and_then(|v| serde_json::from_value(v.clone()).ok());
            let report = crate::intel_reasoner::investigate_query(
                &store,
                store.raw_conn(),
                &query,
                focus.as_ref(),
                max_rounds,
                include_family,
            )?;
            Ok(serde_json::to_value(report).unwrap_or_default())
        }
        "get_ai_usage_summary" => {
            let days = params
                .get("days")
                .and_then(|v| v.as_i64())
                .unwrap_or(30)
                .clamp(1, 365);
            let now_ts = chrono::Utc::now().timestamp();
            crate::ai_metering::get_ai_usage_summary(store.raw_conn(), days, now_ts)
        }
        "save_ai_budget" => {
            let scope_type = req_str(params, "scope_type")?;
            let limit_micro = params
                .get("limit_micro")
                .and_then(|v| v.as_i64())
                .ok_or_else(|| WeSlackError::InvalidInput("缺少必填参数 `limit_micro`".into()))?;
            let currency = params
                .get("currency")
                .and_then(|v| v.as_str())
                .unwrap_or("USD");
            let period = params
                .get("period")
                .and_then(|v| v.as_str())
                .unwrap_or("monthly");
            let enforce_block = params
                .get("enforce_block")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let now_ts = chrono::Utc::now().timestamp();
            crate::ai_metering::save_ai_budget(
                store.raw_conn(),
                &scope_type,
                limit_micro,
                currency,
                period,
                enforce_block,
                now_ts,
            )?;
            let summary =
                crate::ai_metering::get_ai_usage_summary(store.raw_conn(), 30, now_ts)?;
            Ok(json!({ "saved": true, "summary": summary }))
        }
        "commitments_radar" => {
            let include_fulfilled_today = params
                .get("include_fulfilled_today")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let include_family = params
                .get("include_family")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let now_ts = chrono::Utc::now().timestamp();
            crate::ops_engine::get_commitments_radar(
                &store,
                include_fulfilled_today,
                include_family,
                now_ts,
            )
        }
        "get_daily_rhythm_brief" => {
            let mode = params
                .get("mode")
                .and_then(|v| v.as_str())
                .unwrap_or("auto");
            let include_family_local = params
                .get("include_family_local")
                .or_else(|| params.get("include_family"))
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let force_refresh = params
                .get("force_refresh")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let now_ts = chrono::Utc::now().timestamp();
            let brief = crate::memory::build_daily_rhythm_brief(
                &store,
                mode,
                now_ts,
                include_family_local,
                force_refresh,
            )?;
            Ok(serde_json::to_value(brief).unwrap_or_default())
        }
        "get_contact_dossier" => {
            let session_id = params
                .get("session_id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let memory_id = params
                .get("memory_id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let query = params
                .get("query")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let include_family = params
                .get("include_family")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let now_ts = chrono::Utc::now().timestamp();
            crate::ops_engine::build_contact_dossier_data(
                &store,
                session_id,
                memory_id,
                query,
                include_family,
                now_ts,
            )
        }
        "learned_rules_list" => {
            let mut val = crate::ops_engine::list_learned_rules(store.raw_conn())?;
            let session_titles: std::collections::HashMap<String, String> = store
                .list_sessions()
                .unwrap_or_default()
                .into_iter()
                .map(|s| (s.session_id, s.title))
                .collect();
            if let Some(rules) = val.get_mut("rules").and_then(|v| v.as_array_mut()) {
                for rule in rules {
                    if let Some(obj) = rule.as_object_mut() {
                        let summary = obj
                            .get("human_summary")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        let sid = obj
                            .get("session_id")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        let rkind = obj
                            .get("rule_kind")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        let trig = obj
                            .get("trigger_count")
                            .and_then(|v| v.as_i64())
                            .unwrap_or(0);
                        let enabled = obj
                            .get("enabled")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(true);
                        let stitle = session_titles
                            .get(&sid)
                            .cloned()
                            .unwrap_or_else(|| sid.clone());
                        obj.insert("description".to_string(), json!(summary));
                        obj.insert("reason".to_string(), json!(summary));
                        obj.insert("session_title".to_string(), json!(stitle));
                        obj.insert("scope_id".to_string(), json!(sid));
                        obj.insert("rule_type".to_string(), json!(rkind));
                        obj.insert("dismiss_count".to_string(), json!(trig));
                        obj.insert("active".to_string(), json!(enabled));
                    }
                }
            }
            Ok(val)
        }
        "reset_learned_rule" => {
            let rule_id = req_str(params, "rule_id")?;
            let now_ts = chrono::Utc::now().timestamp();
            let reset = crate::ops_engine::reset_learned_rule(store.raw_conn(), &rule_id, now_ts)?;
            Ok(json!({
                "ok": true,
                "reset": reset,
                "rule_id": rule_id
            }))
        }
        "resolve_fact_conflict" => {
            let memory_id = req_str(params, "memory_id")?;
            let fact_id = params
                .get("fact_id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let winning_claim = req_str(params, "winning_claim")?;
            let now_ts = chrono::Utc::now().timestamp();
            crate::memory::resolve_fact_conflict(
                &store,
                &memory_id,
                fact_id,
                &winning_claim,
                now_ts,
            )
        }
        "get_living_brain" => {
            let snapshot = crate::living_brain::get_living_brain_snapshot(&store)?;
            serde_json::to_value(snapshot)
                .map_err(|e| WeSlackError::StorageIo(format!("活体大脑快照序列化失败：{e}")))
        }
        "save_living_brain_file" => {
            let key = req_str(params, "key")?;
            let content = params
                .get("content")
                .and_then(|v| v.as_str())
                .ok_or_else(|| WeSlackError::InvalidInput("缺少必填参数 `content`".to_string()))?;
            let reason = params
                .get("reason")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("主理人手动编辑");
            let now_ts = chrono::Utc::now().timestamp();
            let receipt = crate::living_brain::save_living_brain_file(
                &store, &key, content, "owner", reason, now_ts,
            )?;
            serde_json::to_value(receipt)
                .map_err(|e| WeSlackError::StorageIo(format!("大脑变更回执序列化失败：{e}")))
        }
        "undo_brain_revision" => {
            let revision_id = req_str(params, "revision_id")?;
            let now_ts = chrono::Utc::now().timestamp();
            let (restored_key, summary) =
                crate::living_brain::undo_brain_revision(&store, &revision_id, now_ts)?;
            Ok(json!({
                "ok": true,
                "restored_key": restored_key,
                "summary": summary
            }))
        }
        "run_sleep_time_compute" => {
            let force = params
                .get("force")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let now_ts = chrono::Utc::now().timestamp();
            let report = crate::living_brain::run_sleep_time_compute(&store, force, now_ts)?;
            serde_json::to_value(report)
                .map_err(|e| WeSlackError::StorageIo(format!("闲时整理报告序列化失败：{e}")))
        }
        "get_daily_pulse" => {
            let force_refresh = params
                .get("force_refresh")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let now_ts = chrono::Utc::now().timestamp();
            let report =
                crate::personal_brain::build_daily_pulse(&store, force_refresh, now_ts)?;
            serde_json::to_value(report)
                .map_err(|e| WeSlackError::StorageIo(format!("每日精选 Pulse 序列化失败：{e}")))
        }
        "get_daily_token_meter" => {
            let now_ts = chrono::Utc::now().timestamp();
            let status = crate::ai_metering::get_daily_token_status(store.raw_conn(), now_ts)?;
            serde_json::to_value(status)
                .map_err(|e| WeSlackError::StorageIo(format!("每日 Token 计量序列化失败：{e}")))
        }
        "save_daily_token_limit" => {
            let raw_limit = params.get("daily_token_limit").and_then(|v| v.as_u64());
            let normalized = raw_limit.filter(|&v| v > 0);
            let now_ts = chrono::Utc::now().timestamp();
            crate::ai_metering::set_daily_token_limit(store.raw_conn(), normalized, now_ts)?;
            let mut settings = store.load_settings()?;
            settings.daily_token_limit = normalized;
            let _ = store.save_settings(&settings);
            let status = crate::ai_metering::get_daily_token_status(store.raw_conn(), now_ts)?;
            Ok(json!({
                "saved": true,
                "daily_token_meter": status
            }))
        }
        "clear_agent_chat_turns" => {
            let chat_id = params
                .get("chat_id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(crate::models::CHIEF_OF_STAFF_CHAT_ID);
            let cleared = store.clear_agent_chat_turns(chat_id)?;
            Ok(json!({
                "cleared": cleared,
                "chat_id": chat_id
            }))
        }
        "personal_agent_turn" => {
            let message = params
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let quick_action = params
                .get("quick_action")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if message.trim().is_empty() && quick_action.is_none() {
                return Err(WeSlackError::InvalidInput("缺少必填参数 `message`".into()));
            }
            let chat_id = params
                .get("chat_id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let session_id = params
                .get("session_id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let now_ts = chrono::Utc::now().timestamp();
            let result = crate::personal_agent_loop::execute_personal_agent_turn_with_options(
                &store,
                message,
                chat_id,
                session_id,
                quick_action,
                "owner",
                now_ts,
            )?;
            serde_json::to_value(result)
                .map_err(|e| WeSlackError::StorageIo(format!("分身对话结果序列化失败：{e}")))
        }
        "watchers_list" => {
            let now_ts = chrono::Utc::now().timestamp();
            let _ = crate::living_brain::ensure_living_brain_bootstrapped(&store, now_ts);
            let watchers = crate::living_brain::list_watchers(store.raw_conn())?;
            Ok(json!({ "watchers": watchers }))
        }
        "watcher_upsert" => {
            let input: crate::models::WatcherUpsertInput =
                serde_json::from_value(params.clone()).map_err(|err| {
                    WeSlackError::InvalidInput(format!("守望者参数格式无效：{err}"))
                })?;
            let now_ts = chrono::Utc::now().timestamp();
            let (watcher, revision_id) =
                crate::living_brain::upsert_watcher(&store, input, "owner", now_ts)?;
            Ok(json!({
                "ok": true,
                "watcher": watcher,
                "revision_id": revision_id
            }))
        }
        "watcher_delete" => {
            let watcher_id = req_str(params, "watcher_id")?;
            let now_ts = chrono::Utc::now().timestamp();
            let ok = crate::living_brain::delete_watcher(&store, &watcher_id, now_ts)?;
            Ok(json!({ "ok": ok }))
        }
        "export_watermarked_deliverable" => {
            let req: crate::sales_deliverables::WatermarkDeliverableRequest =
                serde_json::from_value(params.clone()).map_err(|err| {
                    WeSlackError::InvalidInput(format!("加水印参数格式无效：{err}"))
                })?;
            let receipt = crate::sales_deliverables::export_watermarked_deliverable(&store, req)?;
            serde_json::to_value(receipt)
                .map_err(|e| WeSlackError::StorageIo(format!("水印回执序列化失败：{e}")))
        }
        "export_formula_quote_xlsx" => {
            let req: crate::sales_deliverables::FormulaQuoteExportRequest =
                serde_json::from_value(params.clone()).map_err(|err| {
                    WeSlackError::InvalidInput(format!("公式报价单参数格式无效：{err}"))
                })?;
            let receipt = crate::sales_deliverables::export_formula_quote_xlsx(&store, req)?;
            serde_json::to_value(receipt)
                .map_err(|e| WeSlackError::StorageIo(format!("报价单回执序列化失败：{e}")))
        }
        "open_export_path" => {
            let raw_path = req_str(params, "path")?;
            let open_file = params
                .get("open_file")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            crate::sales_deliverables::open_export_path(&store, &raw_path, open_file)
        }
        other => Err(WeSlackError::InvalidInput(format!("未知 RPC 方法: {}", other))),
    }
}

fn extract_sender_hint_from_excerpt(text: &str) -> String {
    let first_line = text.lines().next().unwrap_or("").trim();
    if let Some((speaker, _)) = first_line
        .split_once('：')
        .or_else(|| first_line.split_once(": "))
    {
        let clean = speaker
            .trim()
            .trim_start_matches(|c: char| {
                c == '[' || c.is_ascii_digit() || c == ':' || c == ']' || c == ' '
            })
            .trim();
        if !clean.is_empty() && clean.chars().count() <= 32 {
            return clean.to_string();
        }
    }
    String::new()
}

fn find_reply_baseline_for_session(store: &HybridStore, session_id: &str) -> Option<String> {
    if let Ok(Some(prev)) = crate::ops_engine::get_session_draft(store.raw_conn(), session_id) {
        if prev.source_kind != "manual" && !prev.draft_text.trim().is_empty() {
            return Some(prev.draft_text);
        }
    }
    if let Ok(items) = store.list_proactive_items(None, false, 80) {
        if let Some(it) = items
            .into_iter()
            .find(|i| i.session_id == session_id && !i.suggested_reply.trim().is_empty())
        {
            return Some(it.suggested_reply);
        }
    }
    None
}

fn hydrate_entry_quotes(store: &HybridStore, entries: &mut [AnalysisEntry]) {
    for entry in entries.iter_mut() {
        let key = format!("crm_quote:entry:{}", entry.id);
        if let Ok(Some(raw_json)) = store.engine_get(&key) {
            if let Ok(parsed) = serde_json::from_str::<CrmQuoteSummary>(&raw_json) {
                entry.crm_quote = Some(parsed);
            }
        }
    }
}

fn build_vault_adapter(settings: &AppSettings) -> WechatVaultAdapter {
    WechatVaultAdapter::new(
        Some(settings.vault_cli_path.as_str()),
        None,
        Some(settings.windows_snapshot_dir.as_str()).filter(|s| !s.trim().is_empty()),
    )
}

fn req_str(params: &Value, key: &str) -> Result<String> {
    params
        .get(key)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| WeSlackError::InvalidInput(format!("缺少必填参数 `{}`", key)))
}
