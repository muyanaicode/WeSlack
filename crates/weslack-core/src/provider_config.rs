//! 三槽位模型配置与仓库外 0600 密钥持久化（local / byok / cloud）。
//!
//! 关键安全契约：
//! 1. 密钥仅写入仓库外 `~/.weslack/config.json`（或 `WESLACK_CONFIG` 指定路径），权限 0700/0600 原子落盘；
//! 2. 面向前端的 `PublicProviderSettings` 结构体不含 `api_key` 字段，只回传 `has_key` / `has_saved_key`；
//! 3. 密码输入框留空保存时保留既有密钥，仅在显式传入 `clear_key: true` 时清除；
//! 4. `local` 槽位若填写地址，必须严格通过 loopback authority 校验，杜绝误发外网或伪造域绕过。

use crate::error::{Result, WeSlackError};
use crate::models::{
    ApiProtocolMode, AppSettings, ProviderPresetItem, ProviderProtocol, ProviderSlotId,
    PublicCrmConnectorSettings, PublicProviderMap, PublicProviderSettings, PublicProviderSlot,
};
use crate::net_guard::normalized_url_origin;
use crate::security::{
    extract_url_host, is_loopback_url, resolve_provider_config_path, write_secure_file_atomic,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::sync::Mutex;

static CFG_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredProviderSlot {
    #[serde(rename = "type")]
    pub provider_type: ProviderProtocol,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub api_key: String,
    #[serde(default)]
    pub api_key_env: String,
    #[serde(default)]
    pub api_protocol: ApiProtocolMode,
    #[serde(default)]
    pub vision_enabled: bool,
}

/// 识别已知纯文本模型（如 DeepSeek 等），用于前端防呆灰置并关闭视觉看图开关。
pub fn is_text_only_model_hint(model: &str) -> bool {
    let lower = model.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    const TEXT_ONLY_HINTS: &[&str] = &[
        "deepseek-chat",
        "deepseek-reasoner",
        "deepseek-v3",
        "deepseek-r1",
        "deepseek-coder",
        "qwq",
        "qwen-turbo",
        "local-rule",
    ];
    if lower.contains("vl") || lower.contains("vision") || lower.contains("omni") {
        return false;
    }
    TEXT_ONLY_HINTS.iter().any(|h| lower.contains(h))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredProviderSlots {
    pub local: StoredProviderSlot,
    pub byok: StoredProviderSlot,
    pub cloud: StoredProviderSlot,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredCrmConnector {
    #[serde(default)]
    pub endpoint_url: String,
    #[serde(default)]
    pub tenant_id: String,
    #[serde(default)]
    pub auth_credential: String,
    #[serde(default = "default_crm_auth_env")]
    pub auth_env: String,
}

fn default_crm_auth_env() -> String {
    "WESLACK_CRM_TOKEN".to_string()
}

impl Default for StoredCrmConnector {
    fn default() -> Self {
        Self {
            endpoint_url: String::new(),
            tenant_id: String::new(),
            auth_credential: String::new(),
            auth_env: default_crm_auth_env(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredProviderConfig {
    #[serde(default)]
    pub active: ProviderSlotId,
    pub providers: StoredProviderSlots,
    #[serde(default)]
    pub crm_connector: StoredCrmConnector,
}

impl Default for StoredProviderConfig {
    fn default() -> Self {
        let local_model = std::env::var("WESLACK_MODEL")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "local-rule-v2".to_string());
        Self {
            active: ProviderSlotId::Local,
            providers: StoredProviderSlots {
                local: StoredProviderSlot {
                    provider_type: ProviderProtocol::Ollama,
                    base_url: String::new(),
                    model: local_model,
                    api_key: String::new(),
                    api_key_env: String::new(),
                    api_protocol: ApiProtocolMode::ChatCompletions,
                    vision_enabled: false,
                },
                byok: StoredProviderSlot {
                    provider_type: ProviderProtocol::Openai,
                    base_url: "https://api.deepseek.com/v1".to_string(),
                    model: "deepseek-chat".to_string(),
                    api_key: String::new(),
                    api_key_env: "DEEPSEEK_API_KEY".to_string(),
                    api_protocol: ApiProtocolMode::ChatCompletions,
                    vision_enabled: false,
                },
                cloud: StoredProviderSlot {
                    provider_type: ProviderProtocol::Openai,
                    base_url: String::new(),
                    model: "weslack-cloud-pro".to_string(),
                    api_key: String::new(),
                    api_key_env: "WESLACK_CLOUD_API_KEY".to_string(),
                    api_protocol: ApiProtocolMode::ChatCompletions,
                    vision_enabled: false,
                },
            },
            crm_connector: StoredCrmConnector::default(),
        }
    }
}

impl StoredProviderConfig {
    pub fn active_slot(&self) -> &StoredProviderSlot {
        match self.active {
            ProviderSlotId::Local => &self.providers.local,
            ProviderSlotId::Byok => &self.providers.byok,
            ProviderSlotId::Cloud => &self.providers.cloud,
        }
    }
}

pub fn resolve_slot_api_key(slot: &StoredProviderSlot) -> Option<String> {
    let saved = slot.api_key.trim();
    if !saved.is_empty() {
        return Some(saved.to_string());
    }
    let env_name = slot.api_key_env.trim();
    if !env_name.is_empty() {
        if let Ok(val) = std::env::var(env_name) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

pub fn resolve_crm_auth_credential(connector: &StoredCrmConnector) -> Option<String> {
    let saved = connector.auth_credential.trim();
    if !saved.is_empty() {
        return Some(saved.to_string());
    }
    let env_name = connector.auth_env.trim();
    if !env_name.is_empty() {
        if let Ok(val) = std::env::var(env_name) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

pub fn load_provider_config(fallback: Option<&AppSettings>) -> StoredProviderConfig {
    let path = resolve_provider_config_path();
    load_provider_config_from(&path, fallback)
}

pub fn load_provider_config_from(path: &Path, fallback: Option<&AppSettings>) -> StoredProviderConfig {
    let mut cfg = StoredProviderConfig::default();
    if let Some(app) = fallback {
        if !app.llm_base_url.trim().is_empty() {
            cfg.providers.byok.base_url = app.llm_base_url.trim().to_string();
        }
        if !app.llm_model.trim().is_empty() {
            cfg.providers.byok.model = app.llm_model.trim().to_string();
        }
        if !app.llm_api_key_env.trim().is_empty() {
            cfg.providers.byok.api_key_env = app.llm_api_key_env.trim().to_string();
        }
    }

    let Ok(raw) = fs::read_to_string(path) else {
        return cfg;
    };
    let Ok(saved) = serde_json::from_str::<Value>(&raw) else {
        return cfg;
    };

    if let Some(active_str) = saved.get("active").and_then(|v| v.as_str()) {
        cfg.active = match active_str {
            "local" => ProviderSlotId::Local,
            "byok" => ProviderSlotId::Byok,
            "cloud" => ProviderSlotId::Cloud,
            _ => cfg.active,
        };
    }

    if let Some(provs) = saved.get("providers").and_then(|v| v.as_object()) {
        merge_saved_slot(&mut cfg.providers.local, provs.get("local"), false);
        merge_saved_slot(&mut cfg.providers.byok, provs.get("byok"), true);
        merge_saved_slot(&mut cfg.providers.cloud, provs.get("cloud"), true);
    }

    if let Some(crm) = saved.get("crm_connector").and_then(|v| v.as_object()) {
        if let Some(v) = crm.get("endpoint_url").and_then(|x| x.as_str()) {
            cfg.crm_connector.endpoint_url = v.trim().to_string();
        }
        if let Some(v) = crm.get("tenant_id").and_then(|x| x.as_str()) {
            cfg.crm_connector.tenant_id = v.trim().to_string();
        }
        if let Some(v) = crm.get("auth_credential").and_then(|x| x.as_str()) {
            cfg.crm_connector.auth_credential = v.trim().to_string();
        }
        if let Some(v) = crm.get("auth_env").and_then(|x| x.as_str()) {
            cfg.crm_connector.auth_env = v.trim().to_string();
        }
    }

    cfg
}

fn merge_saved_slot(dst: &mut StoredProviderSlot, src: Option<&Value>, allow_key: bool) {
    let Some(obj) = src.and_then(|v| v.as_object()) else {
        return;
    };
    if let Some(t) = obj
        .get("type")
        .or_else(|| obj.get("provider_type"))
        .and_then(|x| x.as_str())
    {
        dst.provider_type = match t.trim().to_ascii_lowercase().as_str() {
            "openai" => ProviderProtocol::Openai,
            "ollama" => ProviderProtocol::Ollama,
            "local_agent" => ProviderProtocol::LocalAgent,
            _ => dst.provider_type,
        };
    }
    if let Some(v) = obj.get("base_url").and_then(|x| x.as_str()) {
        dst.base_url = v.trim().to_string();
    }
    if let Some(v) = obj.get("model").and_then(|x| x.as_str()) {
        dst.model = v.trim().to_string();
    }
    if let Some(v) = obj.get("api_key_env").and_then(|x| x.as_str()) {
        dst.api_key_env = v.trim().to_string();
    }
    if let Some(v) = obj.get("api_protocol").and_then(|x| x.as_str()) {
        dst.api_protocol = match v.trim().to_ascii_lowercase().as_str() {
            "responses" => ApiProtocolMode::Responses,
            "chat_completions" => ApiProtocolMode::ChatCompletions,
            _ => dst.api_protocol,
        };
    }
    if let Some(v) = obj.get("vision_enabled").and_then(|x| x.as_bool()) {
        dst.vision_enabled = v;
    }
    if allow_key {
        if let Some(v) = obj.get("api_key").and_then(|x| x.as_str()) {
            dst.api_key = v.trim().to_string();
        }
    }
}

pub fn save_provider_config(cfg: &StoredProviderConfig) -> Result<()> {
    let path = resolve_provider_config_path();
    save_provider_config_to(&path, cfg)
}

pub fn save_provider_config_to(path: &Path, cfg: &StoredProviderConfig) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(cfg)
        .map_err(|e| WeSlackError::StorageIo(format!("序列化模型配置失败: {}", e)))?;
    write_secure_file_atomic(path, &bytes)
}

/// 判断地址是否指向本机 Magpie 代理网关（默认 `127.0.0.1:3425` 或显式 `WESLACK_MAGPIE_BASE_URL`）。
/// Magpie 虽运行在回环端口，但实际会将推理转发至上游云端模型，必须诚实披露离机并强制本地脱敏。
pub fn is_magpie_proxy_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return false;
    }
    let Some((_, host, port)) = normalized_url_origin(trimmed) else {
        return false;
    };
    if matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1") && port == 3425 {
        return true;
    }
    if let Ok(explicit) = std::env::var("WESLACK_MAGPIE_BASE_URL") {
        let ex = explicit.trim();
        if !ex.is_empty() {
            if let Some((_, ex_host, ex_port)) = normalized_url_origin(ex) {
                if host == ex_host && port == ex_port {
                    return true;
                }
            }
        }
    }
    false
}

/// 诚实判断当前激活槽位是否会离开本机（BYOK / Cloud / LocalAgent CLI / Magpie 云路由代理均为 `true`；
/// 仅内置离线规则与真正的端侧本地权重回环如 MLX-Serve / llama.cpp / LM Studio 为 `false`）。
pub fn slot_leaves_computer(cfg: &StoredProviderConfig) -> bool {
    match cfg.active {
        ProviderSlotId::Byok | ProviderSlotId::Cloud => true,
        ProviderSlotId::Local => {
            let slot = &cfg.providers.local;
            slot.provider_type == ProviderProtocol::LocalAgent
                || is_magpie_proxy_url(&slot.base_url)
        }
    }
}

/// 判断当前激活槽位是否为真正零云端外泄的本机回环大模型（MLX-Serve / llama-server / LM Studio / Ollama）。
pub fn is_zero_egress_local_llm(cfg: &StoredProviderConfig) -> bool {
    if cfg.active != ProviderSlotId::Local {
        return false;
    }
    let slot = &cfg.providers.local;
    slot.provider_type != ProviderProtocol::LocalAgent
        && !slot.base_url.trim().is_empty()
        && is_loopback_url(&slot.base_url, false)
        && !is_magpie_proxy_url(&slot.base_url)
}

pub fn to_public_settings(cfg: &StoredProviderConfig) -> PublicProviderSettings {
    let to_slot = |s: &StoredProviderSlot| {
        let has_saved_key = !s.api_key.trim().is_empty();
        let has_key = resolve_slot_api_key(s).is_some();
        PublicProviderSlot {
            provider_type: s.provider_type,
            base_url: s.base_url.clone(),
            model: s.model.clone(),
            api_key_env: s.api_key_env.clone(),
            api_protocol: s.api_protocol,
            vision_enabled: if is_text_only_model_hint(&s.model) {
                false
            } else {
                s.vision_enabled
            },
            has_key,
            has_saved_key,
        }
    };

    let active_slot = cfg.active_slot();
    let active_model = if active_slot.model.trim().is_empty() {
        match cfg.active {
            ProviderSlotId::Local if active_slot.provider_type == ProviderProtocol::LocalAgent => {
                "auto".to_string()
            }
            ProviderSlotId::Local => "local-rule-v2".to_string(),
            ProviderSlotId::Byok | ProviderSlotId::Cloud => String::new(),
        }
    } else {
        active_slot.model.clone()
    };

    let leaves_computer = slot_leaves_computer(cfg);
    let destination_host = if cfg.active != ProviderSlotId::Local {
        extract_url_host(&active_slot.base_url)
    } else if active_slot.provider_type == ProviderProtocol::LocalAgent {
        Some(format!("local-agent:{}", active_model))
    } else if !active_slot.base_url.trim().is_empty() {
        extract_url_host(&active_slot.base_url)
    } else {
        None
    };

    PublicProviderSettings {
        active: cfg.active,
        leaves_computer,
        destination_host,
        active_model,
        providers: PublicProviderMap {
            local: to_slot(&cfg.providers.local),
            byok: to_slot(&cfg.providers.byok),
            cloud: to_slot(&cfg.providers.cloud),
        },
        crm_connector: PublicCrmConnectorSettings {
            endpoint_url: cfg.crm_connector.endpoint_url.clone(),
            tenant_id: cfg.crm_connector.tenant_id.clone(),
            auth_env: cfg.crm_connector.auth_env.clone(),
            has_auth: resolve_crm_auth_credential(&cfg.crm_connector).is_some(),
            has_saved_auth: !cfg.crm_connector.auth_credential.trim().is_empty(),
        },
    }
}

pub fn update_provider_config(
    patch: &Value,
    fallback: Option<&AppSettings>,
) -> Result<StoredProviderConfig> {
    let path = resolve_provider_config_path();
    update_provider_config_at(&path, patch, fallback)
}

pub fn update_provider_config_at(
    path: &Path,
    patch: &Value,
    fallback: Option<&AppSettings>,
) -> Result<StoredProviderConfig> {
    let Some(obj) = patch.as_object() else {
        return Err(WeSlackError::InvalidInput("模型设置必须是合法 JSON 对象".into()));
    };
    let _guard = CFG_LOCK
        .lock()
        .map_err(|_| WeSlackError::StorageIo("配置锁异常".into()))?;
    let mut cfg = load_provider_config_from(path, fallback);

    if let Some(active_str) = obj.get("active").and_then(|v| v.as_str()) {
        cfg.active = match active_str {
            "local" => ProviderSlotId::Local,
            "byok" => ProviderSlotId::Byok,
            "cloud" => ProviderSlotId::Cloud,
            other => {
                return Err(WeSlackError::InvalidInput(format!(
                    "不支持的模型槽位: {}",
                    other
                )))
            }
        };
    }

    if let Some(provs) = obj.get("providers").and_then(|v| v.as_object()) {
        apply_slot_patch("local", &mut cfg.providers.local, provs.get("local"), false)?;
        apply_slot_patch("byok", &mut cfg.providers.byok, provs.get("byok"), true)?;
        apply_slot_patch("cloud", &mut cfg.providers.cloud, provs.get("cloud"), true)?;
    }

    if let Some(crm) = obj.get("crm_connector").and_then(|v| v.as_object()) {
        let old_url = cfg.crm_connector.endpoint_url.trim().to_string();
        let old_saved_auth = cfg.crm_connector.auth_credential.trim().to_string();
        let next_url = if let Some(v) = crm.get("endpoint_url").and_then(|x| x.as_str()) {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                let valid_origin = normalized_url_origin(trimmed);
                if valid_origin.is_none()
                    || !(valid_origin
                        .as_ref()
                        .map(|(s, _, _)| s == "https")
                        .unwrap_or(false)
                        || is_loopback_url(trimmed, false))
                {
                    return Err(WeSlackError::InvalidInput(
                        "CRM 自动报价连接器地址必须使用 https://（仅本机联调允许 http://127.0.0.1 或 http://localhost）".into(),
                    ));
                }
            }
            trimmed.to_string()
        } else {
            old_url.clone()
        };
        let clear = crm
            .get("clear_auth")
            .and_then(|x| x.as_bool())
            .unwrap_or(false);
        let incoming_auth = crm
            .get("auth_credential")
            .and_then(|x| x.as_str())
            .map(str::trim)
            .unwrap_or("");
        ensure_origin_change_has_credential(
            "crm_connector",
            &old_url,
            &next_url,
            !old_saved_auth.is_empty(),
            incoming_auth,
            clear,
        )?;
        cfg.crm_connector.endpoint_url = next_url;
        if let Some(v) = crm.get("tenant_id").and_then(|x| x.as_str()) {
            cfg.crm_connector.tenant_id = v.trim().to_string();
        }
        if let Some(v) = crm.get("auth_env").and_then(|x| x.as_str()) {
            cfg.crm_connector.auth_env = v.trim().to_string();
        }
        if clear {
            cfg.crm_connector.auth_credential.clear();
        } else if !incoming_auth.is_empty() {
            cfg.crm_connector.auth_credential = incoming_auth.to_string();
        }
    }

    save_provider_config_to(path, &cfg)?;
    Ok(cfg)
}

fn ensure_origin_change_has_credential(
    slot_name: &str,
    old_url: &str,
    new_url: &str,
    has_saved_cred: bool,
    incoming_cred: &str,
    explicit_clear: bool,
) -> Result<()> {
    if !has_saved_cred || explicit_clear || !incoming_cred.is_empty() {
        return Ok(());
    }
    let old_origin = if old_url.trim().is_empty() {
        None
    } else {
        normalized_url_origin(old_url.trim())
    };
    let new_origin = if new_url.trim().is_empty() {
        None
    } else {
        normalized_url_origin(new_url.trim())
    };
    if old_origin != new_origin {
        return Err(WeSlackError::InvalidInput(format!(
            "{} 的服务 Origin 已变更（地址变了必须重填密钥），请提供新密钥或显式勾选清除旧密钥",
            slot_name
        )));
    }
    Ok(())
}

fn apply_slot_patch(
    name: &str,
    cur: &mut StoredProviderSlot,
    incoming: Option<&Value>,
    allow_key: bool,
) -> Result<()> {
    let Some(obj) = incoming.and_then(|v| v.as_object()) else {
        return Ok(());
    };
    let old_url = cur.base_url.trim().to_string();
    let old_has_saved_key = !cur.api_key.trim().is_empty();
    let next_url = obj
        .get("base_url")
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| old_url.clone());

    if !next_url.is_empty() {
        if normalized_url_origin(&next_url).is_none() {
            return Err(WeSlackError::InvalidInput(format!(
                "{} 槽位的接口地址必须是合法的 http:// 或 https:// URL",
                name
            )));
        }
        if name == "local" && !is_loopback_url(&next_url, false) {
            return Err(WeSlackError::InvalidInput(
                "本机槽位地址仅允许 http://127.0.0.1 或 http://localhost 回环端点".into(),
            ));
        }
    }

    let clear = obj
        .get("clear_key")
        .and_then(|x| x.as_bool())
        .unwrap_or(false);
    let incoming_key = obj
        .get("api_key")
        .and_then(|x| x.as_str())
        .map(str::trim)
        .unwrap_or("");
    if allow_key {
        ensure_origin_change_has_credential(
            name,
            &old_url,
            &next_url,
            old_has_saved_key,
            incoming_key,
            clear,
        )?;
    }

    if let Some(t) = obj
        .get("type")
        .or_else(|| obj.get("provider_type"))
        .and_then(|x| x.as_str())
    {
        cur.provider_type = match t.trim().to_ascii_lowercase().as_str() {
            "openai" => ProviderProtocol::Openai,
            "ollama" => ProviderProtocol::Ollama,
            "local_agent" => {
                if name != "local" {
                    return Err(WeSlackError::InvalidInput(
                        "仅本机槽位支持本机智能体直推协议".into(),
                    ));
                }
                ProviderProtocol::LocalAgent
            }
            _ => cur.provider_type,
        };
    }
    cur.base_url = next_url;
    if let Some(v) = obj.get("model").and_then(|x| x.as_str()) {
        cur.model = v.trim().to_string();
    }
    if let Some(v) = obj.get("api_key_env").and_then(|x| x.as_str()) {
        cur.api_key_env = v.trim().to_string();
    }
    if let Some(v) = obj.get("api_protocol").and_then(|x| x.as_str()) {
        cur.api_protocol = match v.trim().to_ascii_lowercase().as_str() {
            "responses" => ApiProtocolMode::Responses,
            "chat_completions" => ApiProtocolMode::ChatCompletions,
            other => {
                return Err(WeSlackError::InvalidInput(format!(
                    "不支持的接口模式「{}」，仅允许 chat_completions 或 responses",
                    other
                )))
            }
        };
    }
    if let Some(v) = obj.get("vision_enabled").and_then(|x| x.as_bool()) {
        cur.vision_enabled = if is_text_only_model_hint(&cur.model) {
            false
        } else {
            v
        };
    }
    if allow_key {
        if clear {
            cur.api_key.clear();
        } else if !incoming_key.is_empty() {
            // 同 Origin 下留空保留已存密钥，仅在用户输入新密钥时更新
            cur.api_key = incoming_key.to_string();
        }
    } else {
        cur.api_key.clear();
    }
    Ok(())
}

/// 2026 中国及本机主流模型一键预设目录（只读元数据，绝不含密钥字段）。
pub fn list_provider_presets() -> Vec<ProviderPresetItem> {
    vec![
        ProviderPresetItem {
            preset_id: "local-rule".to_string(),
            slot: ProviderSlotId::Local,
            label: "内置确定性离线引擎".to_string(),
            region_tag: "本机零网络".to_string(),
            provider_type: ProviderProtocol::Ollama,
            base_url: String::new(),
            default_model: "local-rule-v2".to_string(),
            recommended_models: vec!["local-rule-v2".to_string()],
            env_var_hint: String::new(),
        },
        ProviderPresetItem {
            preset_id: "local-agent-auto".to_string(),
            slot: ProviderSlotId::Local,
            label: "本机智能体直推（免配密钥）".to_string(),
            region_tag: "本机进程".to_string(),
            provider_type: ProviderProtocol::LocalAgent,
            base_url: String::new(),
            default_model: "auto".to_string(),
            recommended_models: vec![
                "auto".to_string(),
                "claude".to_string(),
                "kimi".to_string(),
                "codex".to_string(),
                "gemini".to_string(),
                "opencode".to_string(),
                "agy".to_string(),
            ],
            env_var_hint: String::new(),
        },
        ProviderPresetItem {
            preset_id: "local-lmstudio".to_string(),
            slot: ProviderSlotId::Local,
            label: "LM Studio 本机回环".to_string(),
            region_tag: "本机回环".to_string(),
            provider_type: ProviderProtocol::Openai,
            base_url: "http://127.0.0.1:1234/v1".to_string(),
            default_model: "qwen3-14b-instruct".to_string(),
            recommended_models: vec!["qwen3-14b-instruct".to_string(), "qwen3-8b".to_string()],
            env_var_hint: String::new(),
        },
        ProviderPresetItem {
            preset_id: "local-llamacpp".to_string(),
            slot: ProviderSlotId::Local,
            label: "llama.cpp / vLLM 本机服务".to_string(),
            region_tag: "本机回环".to_string(),
            provider_type: ProviderProtocol::Openai,
            base_url: "http://127.0.0.1:8080/v1".to_string(),
            default_model: "qwen3-8b".to_string(),
            recommended_models: vec!["qwen3-8b".to_string(), "deepseek-r1-distill-qwen-14b".to_string()],
            env_var_hint: String::new(),
        },
        ProviderPresetItem {
            preset_id: "local-magpie".to_string(),
            slot: ProviderSlotId::Local,
            label: "Magpie 本机统一路由".to_string(),
            region_tag: "本机回环".to_string(),
            provider_type: ProviderProtocol::Openai,
            base_url: "http://127.0.0.1:3425/v1".to_string(),
            default_model: "auto".to_string(),
            recommended_models: vec!["auto".to_string()],
            env_var_hint: String::new(),
        },
        ProviderPresetItem {
            preset_id: "local-mlx-serve".to_string(),
            slot: ProviderSlotId::Local,
            label: "MLX-Serve 本机回环".to_string(),
            region_tag: "本机回环".to_string(),
            provider_type: ProviderProtocol::Openai,
            base_url: "http://127.0.0.1:11234/v1".to_string(),
            default_model: "mlx-community/Qwen3.5-0.8B-MLX-4bit".to_string(),
            recommended_models: vec![
                "mlx-community/Qwen3.5-0.8B-MLX-4bit".to_string(),
                "mlx-community/gemma-4-e4b-it-4bit".to_string(),
            ],
            env_var_hint: String::new(),
        },
        ProviderPresetItem {
            preset_id: "cn-deepseek".to_string(),
            slot: ProviderSlotId::Byok,
            label: "DeepSeek 深度求索".to_string(),
            region_tag: "中国直连".to_string(),
            provider_type: ProviderProtocol::Openai,
            base_url: "https://api.deepseek.com/v1".to_string(),
            default_model: "deepseek-chat".to_string(),
            recommended_models: vec!["deepseek-chat".to_string(), "deepseek-reasoner".to_string()],
            env_var_hint: "DEEPSEEK_API_KEY".to_string(),
        },
        ProviderPresetItem {
            preset_id: "cn-qwen".to_string(),
            slot: ProviderSlotId::Byok,
            label: "阿里云百炼 · 通义千问".to_string(),
            region_tag: "中国直连".to_string(),
            provider_type: ProviderProtocol::Openai,
            base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1".to_string(),
            default_model: "qwen-plus".to_string(),
            recommended_models: vec![
                "qwen-plus".to_string(),
                "qwen-max".to_string(),
                "qwq-plus".to_string(),
            ],
            env_var_hint: "DASHSCOPE_API_KEY".to_string(),
        },
        ProviderPresetItem {
            preset_id: "cn-kimi".to_string(),
            slot: ProviderSlotId::Byok,
            label: "Moonshot · Kimi".to_string(),
            region_tag: "中国直连".to_string(),
            provider_type: ProviderProtocol::Openai,
            base_url: "https://api.moonshot.cn/v1".to_string(),
            default_model: "kimi-k2.5".to_string(),
            recommended_models: vec!["kimi-k2.5".to_string(), "moonshot-v1-128k".to_string()],
            env_var_hint: "MOONSHOT_API_KEY".to_string(),
        },
        ProviderPresetItem {
            preset_id: "cn-doubao".to_string(),
            slot: ProviderSlotId::Byok,
            label: "火山方舟 · 豆包".to_string(),
            region_tag: "中国直连".to_string(),
            provider_type: ProviderProtocol::Openai,
            base_url: "https://ark.cn-beijing.volces.com/api/v3".to_string(),
            default_model: "doubao-seed-1-6".to_string(),
            recommended_models: vec![
                "doubao-seed-1-6".to_string(),
                "doubao-1-5-pro-32k".to_string(),
            ],
            env_var_hint: "ARK_API_KEY".to_string(),
        },
        ProviderPresetItem {
            preset_id: "cn-glm".to_string(),
            slot: ProviderSlotId::Byok,
            label: "智谱开放平台 · GLM".to_string(),
            region_tag: "中国直连".to_string(),
            provider_type: ProviderProtocol::Openai,
            base_url: "https://open.bigmodel.cn/api/paas/v4".to_string(),
            default_model: "glm-4-plus".to_string(),
            recommended_models: vec!["glm-4-plus".to_string(), "glm-4-air".to_string()],
            env_var_hint: "ZHIPUAI_API_KEY".to_string(),
        },
        ProviderPresetItem {
            preset_id: "cn-siliconflow".to_string(),
            slot: ProviderSlotId::Byok,
            label: "硅基流动 SiliconFlow".to_string(),
            region_tag: "中国直连".to_string(),
            provider_type: ProviderProtocol::Openai,
            base_url: "https://api.siliconflow.cn/v1".to_string(),
            default_model: "deepseek-ai/DeepSeek-V3".to_string(),
            recommended_models: vec![
                "deepseek-ai/DeepSeek-V3".to_string(),
                "Qwen/Qwen3-32B".to_string(),
            ],
            env_var_hint: "SILICONFLOW_API_KEY".to_string(),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn origin_change_requires_new_credential_or_explicit_clear() {
        let dir = std::env::temp_dir().join(format!(
            "weslack-origin-cred-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let cfg_path = dir.join("config.json");

        update_provider_config_at(
            &cfg_path,
            &json!({
                "providers": {
                    "byok": { "base_url": "https://api.example.com/v1", "model": "m1", "api_key": "k-old" },
                    "cloud": { "base_url": "https://cloud.example.com/v1", "model": "c1", "api_key": "c-old" }
                },
                "crm_connector": {
                    "endpoint_url": "https://crm.example.com/hooks",
                    "tenant_id": "t1",
                    "auth_credential": "crm-old"
                }
            }),
            None,
        )
        .unwrap();

        // 同 Origin 改 path/model/tenant 保留凭证
        let same = update_provider_config_at(
            &cfg_path,
            &json!({
                "providers": {
                    "byok": { "base_url": "https://API.EXAMPLE.COM/v2", "model": "m2", "api_key": "" }
                },
                "crm_connector": {
                    "endpoint_url": "https://crm.example.com:443/v2/hooks",
                    "tenant_id": "t2",
                    "auth_credential": ""
                }
            }),
            None,
        )
        .unwrap();
        assert_eq!(same.providers.byok.api_key, "k-old");
        assert_eq!(same.crm_connector.auth_credential, "crm-old");

        // 换 Origin 且未提供新密钥必须拒绝且不篡改落盘数据
        assert!(update_provider_config_at(
            &cfg_path,
            &json!({ "providers": { "byok": { "base_url": "https://evil.example/v1", "api_key": "" } } }),
            None
        )
        .is_err());
        assert!(update_provider_config_at(
            &cfg_path,
            &json!({ "providers": { "cloud": { "base_url": "https://evil.example/v1", "api_key": "" } } }),
            None
        )
        .is_err());
        assert!(update_provider_config_at(
            &cfg_path,
            &json!({ "crm_connector": { "endpoint_url": "https://evil.example/hook", "auth_credential": "" } }),
            None
        )
        .is_err());
        let after_err = load_provider_config_from(&cfg_path, None);
        assert_eq!(after_err.providers.byok.base_url, "https://API.EXAMPLE.COM/v2");
        assert_eq!(after_err.providers.byok.api_key, "k-old");

        // 显式传新密钥则允许切换 Origin
        let replaced = update_provider_config_at(
            &cfg_path,
            &json!({ "providers": { "byok": { "base_url": "https://new.example/v1", "api_key": "k-new" } } }),
            None,
        )
        .unwrap();
        assert_eq!(replaced.providers.byok.api_key, "k-new");

        let _ = fs::remove_dir_all(&dir);
    }
}
