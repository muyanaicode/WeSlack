//! 会话 / 频道与本机项目工作区的通用绑定发现（零客户硬编码）。
//!
//! 按优先级合并本地声明：
//! 1. `~/.weslack/workspaces.json`（或 `WESLACK_WORKSPACES_FILE`）
//! 2. `~/Dev/fde-factory/tenants/*.json`（或 `WESLACK_TENANTS_DIR`）
//! 3. `~/clients/registry.json`（或 `WESLACK_CLIENTS_REGISTRY`）
//!
//! 仅暴露脱敏路径与路由元数据，绝不读取或暴露任何凭据。

use crate::models::{ChatSession, VirtualChannel};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkspaceBinding {
    pub key: String,
    pub display_name: String,
    pub workspace_path: PathBuf,
    pub session_ids: Vec<String>,
    #[serde(default)]
    pub primary_domain: Option<String>,
    #[serde(default)]
    pub self_names: Vec<String>,
    #[serde(default)]
    pub internal_names: Vec<String>,
    #[serde(default)]
    pub contract_path: Option<PathBuf>,
    pub source: String,
}

fn expand_tilde(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(trimmed)
}

fn env_or_home(env_key: &str, rel: &str) -> Option<PathBuf> {
    if let Ok(val) = std::env::var(env_key) {
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            return Some(expand_tilde(trimmed));
        }
        return None;
    }
    let home = std::env::var("HOME").ok()?;
    Some(PathBuf::from(home).join(rel))
}

fn push_unique(target: &mut Vec<String>, value: &str) {
    let v = value.trim();
    if !v.is_empty() && !target.iter().any(|x| x == v) {
        target.push(v.to_string());
    }
}

fn parse_tenant_object(key_hint: &str, obj: &Value, source: &str) -> Option<WorkspaceBinding> {
    let key = obj
        .get("key")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(key_hint)
        .to_string();
    let ws_raw = obj
        .get("workspace_path")
        .or_else(|| obj.get("workspace"))
        .or_else(|| obj.get("paths").and_then(|p| p.get("workspace")))
        .and_then(|v| v.as_str())?;
    let workspace_path = expand_tilde(ws_raw);
    if !workspace_path.is_dir() {
        return None;
    }

    let display_name = obj
        .get("display_name")
        .or_else(|| obj.get("brand"))
        .or_else(|| obj.get("name"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&key)
        .to_string();

    let mut session_ids = Vec::new();
    if let Some(arr) = obj.get("session_ids").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(s) = item.as_str() {
                push_unique(&mut session_ids, s);
            }
        }
    }
    if let Some(groups) = obj
        .get("wechat")
        .and_then(|w| w.get("groups"))
        .and_then(|v| v.as_array())
    {
        for g in groups {
            if let Some(cid) = g.get("chat_id").and_then(|v| v.as_str()) {
                push_unique(&mut session_ids, cid);
            }
        }
    }

    let mut self_names = Vec::new();
    if let Some(arr) = obj
        .get("self_names")
        .or_else(|| obj.get("wechat").and_then(|w| w.get("self_names")))
        .and_then(|v| v.as_array())
    {
        for item in arr {
            if let Some(s) = item.as_str() {
                push_unique(&mut self_names, s);
            }
        }
    }

    let mut internal_names = Vec::new();
    if let Some(arr) = obj.get("internal_names").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(s) = item.as_str() {
                push_unique(&mut internal_names, s);
            }
        }
    }
    if let Some(arr) = obj
        .get("wechat")
        .and_then(|w| w.get("internal_contacts"))
        .and_then(|v| v.as_array())
    {
        for item in arr {
            if let Some(name) = item.get("name").and_then(|v| v.as_str()) {
                push_unique(&mut internal_names, name);
            }
        }
    }

    let primary_domain = obj
        .get("primary_domain")
        .or_else(|| obj.get("site").and_then(|s| s.get("production_domain")))
        .or_else(|| obj.get("site").and_then(|s| s.get("preview_url")))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.contains(' '))
        .map(|s| {
            s.trim_start_matches("https://")
                .trim_start_matches("http://")
                .trim_start_matches("www.")
                .split('/')
                .next()
                .unwrap_or(s)
                .to_lowercase()
        });

    let contract_path = obj
        .get("contract_path")
        .or_else(|| obj.get("contract"))
        .and_then(|v| v.as_str())
        .map(expand_tilde)
        .filter(|p| p.is_file());

    Some(WorkspaceBinding {
        key,
        display_name,
        workspace_path,
        session_ids,
        primary_domain,
        self_names,
        internal_names,
        contract_path,
        source: source.to_string(),
    })
}

fn merge_binding(map: &mut BTreeMap<String, WorkspaceBinding>, incoming: WorkspaceBinding) {
    if let Some(existing) = map.get_mut(&incoming.key) {
        for sid in incoming.session_ids {
            push_unique(&mut existing.session_ids, &sid);
        }
        for name in incoming.self_names {
            push_unique(&mut existing.self_names, &name);
        }
        for name in incoming.internal_names {
            push_unique(&mut existing.internal_names, &name);
        }
        if existing.primary_domain.is_none() {
            existing.primary_domain = incoming.primary_domain;
        }
        if existing.contract_path.is_none() {
            existing.contract_path = incoming.contract_path;
        }
    } else {
        map.insert(incoming.key.clone(), incoming);
    }
}

fn load_from_workspaces_file(path: &Path, map: &mut BTreeMap<String, WorkspaceBinding>) {
    let Ok(raw) = fs::read_to_string(path) else {
        return;
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return;
    };
    if let Some(arr) = val
        .as_array()
        .or_else(|| val.get("workspaces").and_then(|v| v.as_array()))
    {
        for (idx, item) in arr.iter().enumerate() {
            let hint = format!("ws-{idx}");
            if let Some(b) = parse_tenant_object(&hint, item, "workspaces_config") {
                merge_binding(map, b);
            }
        }
    }
}

fn load_from_tenants_dir(dir: &Path, map: &mut BTreeMap<String, WorkspaceBinding>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
        .collect();
    files.sort();
    for file in files {
        let stem = file
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("tenant");
        let Ok(raw) = fs::read_to_string(&file) else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        if let Some(b) = parse_tenant_object(stem, &val, "tenants_dir") {
            merge_binding(map, b);
        }
    }
}

fn load_from_clients_registry(path: &Path, map: &mut BTreeMap<String, WorkspaceBinding>) {
    let Ok(raw) = fs::read_to_string(path) else {
        return;
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return;
    };
    let Some(clients) = val.get("clients").and_then(|c| c.as_object()) else {
        return;
    };
    for (key, obj) in clients {
        if let Some(b) = parse_tenant_object(key, obj, "clients_registry") {
            merge_binding(map, b);
        }
    }
}

/// 分层加载全部可用本地工作区绑定（无硬编码，缺省文件自动跳过）。
pub fn load_workspace_bindings() -> Vec<WorkspaceBinding> {
    let mut map: BTreeMap<String, WorkspaceBinding> = BTreeMap::new();
    if let Some(p) = env_or_home("WESLACK_WORKSPACES_FILE", ".weslack/workspaces.json") {
        load_from_workspaces_file(&p, &mut map);
    }
    if let Some(dir) = env_or_home("WESLACK_TENANTS_DIR", "Dev/fde-factory/tenants") {
        load_from_tenants_dir(&dir, &mut map);
    }
    if let Some(reg) = env_or_home("WESLACK_CLIENTS_REGISTRY", "clients/registry.json") {
        load_from_clients_registry(&reg, &mut map);
    }
    map.into_values().collect()
}

/// 按 `session_id` 精确匹配工作区绑定，缺省时按会话标题品牌词辅助匹配。
pub fn find_binding_for_session(session_id: &str, session_title: &str) -> Option<WorkspaceBinding> {
    let bindings = load_workspace_bindings();
    if !session_id.trim().is_empty() {
        if let Some(hit) = bindings
            .iter()
            .find(|b| b.session_ids.iter().any(|s| s == session_id))
        {
            return Some(hit.clone());
        }
    }
    let title_lower = session_title.to_lowercase();
    if !title_lower.is_empty() {
        for b in &bindings {
            for token in b.display_name.split('/').map(str::trim) {
                if token.chars().count() >= 2 && title_lower.contains(&token.to_lowercase()) {
                    return Some(b.clone());
                }
            }
        }
    }
    None
}

/// 按虚拟频道及其关联会话查找工作区绑定。
pub fn find_binding_for_channel(
    channel: &VirtualChannel,
    sessions: &[ChatSession],
) -> Option<WorkspaceBinding> {
    let bindings = load_workspace_bindings();
    for s in sessions
        .iter()
        .filter(|s| s.bound_channel_id.as_deref() == Some(channel.channel_id.as_str()))
    {
        if let Some(hit) = bindings
            .iter()
            .find(|b| b.session_ids.iter().any(|sid| sid == &s.session_id))
        {
            return Some(hit.clone());
        }
    }
    if let Some(dom) = channel.primary_domain.as_deref() {
        let norm = dom.trim().to_lowercase();
        if !norm.is_empty() {
            if let Some(hit) = bindings
                .iter()
                .find(|b| b.primary_domain.as_deref() == Some(norm.as_str()))
            {
                return Some(hit.clone());
            }
        }
    }
    find_binding_for_session("", &channel.display_name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn loads_and_matches_binding_from_tenants_dir() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("weslack-wb-{unique}"));
        let tenants = root.join("tenants");
        let client_ws = root.join("client-acme");
        fs::create_dir_all(&tenants).expect("tenants");
        fs::create_dir_all(&client_ws).expect("ws");

        let json_body = serde_json::json!({
            "key": "acme",
            "brand": "艾克米光电 / ACME",
            "paths": { "workspace": client_ws.to_string_lossy() },
            "wechat": {
                "groups": [{ "chat_id": "88888@chatroom", "name": "ACME交付VIP" }],
                "self_names": ["沐言AI"],
                "internal_contacts": [{ "name": "渠道伙伴A" }]
            }
        });
        fs::write(
            tenants.join("acme.json"),
            serde_json::to_string_pretty(&json_body).expect("json"),
        )
        .expect("write tenant");

        std::env::set_var("WESLACK_WORKSPACES_FILE", root.join("missing.json"));
        std::env::set_var("WESLACK_TENANTS_DIR", &tenants);
        std::env::set_var("WESLACK_CLIENTS_REGISTRY", root.join("missing-reg.json"));

        let hit = find_binding_for_session("88888@chatroom", "ACME交付VIP")
            .expect("match by chat_id");
        assert_eq!(hit.key, "acme");
        assert_eq!(hit.workspace_path, client_ws);
        assert_eq!(hit.self_names, vec!["沐言AI".to_string()]);
        assert_eq!(hit.internal_names, vec!["渠道伙伴A".to_string()]);

        std::env::remove_var("WESLACK_WORKSPACES_FILE");
        std::env::remove_var("WESLACK_TENANTS_DIR");
        std::env::remove_var("WESLACK_CLIENTS_REGISTRY");
        let _ = fs::remove_dir_all(&root);
    }
}
