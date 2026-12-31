//! 本机无云端推理运行时：
//! 1. 直接复用本机已安装的智能体 CLI（claude / kimi / codex / gemini / opencode / agy / qwen）完成结构化 JSON 推理；
//! 2. 探测并管理 Apple Silicon 原生 `llama-server`（Metal 100% 端侧离线回环，严守零 Ollama 红线）。

use crate::agent_tasks::agent_executors;
use crate::error::{Result, WeSlackError};
use crate::models::{ProviderProtocol, ProviderSlotId};
use crate::provider_config::{
    is_zero_egress_local_llm, slot_leaves_computer, StoredProviderConfig, StoredProviderSlot,
    StoredProviderSlots,
};
use crate::security::{
    ensure_secure_data_dir, is_loopback_url, redact_sensitive_for_llm, write_secure_file_atomic,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

const RUNTIME_CACHE_TTL: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TieredPrivacyScope {
    /// FamilyInner 或严格本机离线场景：仅允许 Tier 1 零云端外泄本机权重（MLX-Serve / llama-server / LM Studio）。
    LocalZeroEgressOnly,
    /// 标准非家人业务/个人场景：优先本机零外泄，若用户显式配置云端/BYOK/Magpie/LocalAgent 且在预算内可走 Tier 2。
    StandardAllowConfiguredCloud,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TieredJsonResult {
    pub value: Value,
    pub raw_text: String,
    pub engine_source: String,
    pub tier: u8,
    pub leaves_computer: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalLoopbackEndpoint {
    pub id: String,
    pub label: String,
    pub base_url: String,
    pub port: u16,
    pub alive: bool,
    pub models: Vec<String>,
    pub default_model: Option<String>,
    pub zero_cloud_egress: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalRuntimesSnapshot {
    pub mlx_serve_installed: bool,
    pub mlx_serve_bin: Option<String>,
    pub endpoints: Vec<LocalLoopbackEndpoint>,
    pub preferred_zero_egress: Option<LocalLoopbackEndpoint>,
}

fn runtime_cache() -> &'static Mutex<Option<(String, Instant, Value)>> {
    static CACHE: OnceLock<Mutex<Option<(String, Instant, Value)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

fn loopback_runtimes_cache() -> &'static Mutex<Option<(String, Instant, LocalRuntimesSnapshot)>> {
    static CACHE: OnceLock<Mutex<Option<(String, Instant, LocalRuntimesSnapshot)>>> =
        OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

pub fn invalidate_local_runtime_cache() {
    if let Ok(mut guard) = runtime_cache().lock() {
        *guard = None;
    }
    if let Ok(mut guard) = loopback_runtimes_cache().lock() {
        *guard = None;
    }
}

const AUTO_AGENT_ORDER: &[&str] = &["claude", "kimi", "codex", "gemini", "opencode", "agy", "qwen"];
const DEFAULT_LOCAL_AGENT_TIMEOUT_SECS: u64 = 45;
const RECOMMENDED_LLAMA_CLI: &str =
    "llama-server -hf Qwen/Qwen2.5-7B-Instruct-GGUF:Q4_K_M --host 127.0.0.1 --port 8080 -ngl 99 -c 8192";

fn home_dir() -> PathBuf {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home)
}

fn enriched_path_env() -> String {
    let current = std::env::var("PATH").unwrap_or_default();
    let home = std::env::var("HOME").unwrap_or_default();
    let mut extras = Vec::new();
    if !home.is_empty() {
        extras.push(format!("{home}/.local/bin"));
        extras.push(format!("{home}/.kimi-code/bin"));
        extras.push(format!("{home}/.opencode/bin"));
        extras.push(format!("{home}/.claude/local"));
    }
    extras.push("/opt/homebrew/bin".to_string());
    extras.push("/usr/local/bin".to_string());
    let mut parts = Vec::new();
    for p in extras {
        if !current.split(':').any(|seg| seg == p) {
            parts.push(p);
        }
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts.join(":")
}

fn override_agent_bin(id: &str) -> Option<PathBuf> {
    let key = format!("WESLACK_AGENT_{}_BIN", id.to_uppercase().replace('-', "_"));
    std::env::var(key)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_file())
}

fn find_agent_binary(id: &str) -> Option<PathBuf> {
    if let Some(custom) = override_agent_bin(id) {
        return Some(custom);
    }
    let home = home_dir();
    let candidates: Vec<PathBuf> = match id {
        "kimi" => vec![
            home.join(".kimi-code/bin/kimi"),
            home.join(".local/bin/kimi"),
            PathBuf::from("/opt/homebrew/bin/kimi"),
        ],
        "opencode" => vec![
            home.join(".opencode/bin/opencode"),
            home.join(".local/bin/opencode"),
            PathBuf::from("/opt/homebrew/bin/opencode"),
        ],
        "claude" => vec![
            home.join(".local/bin/claude"),
            home.join(".claude/local/claude"),
            PathBuf::from("/opt/homebrew/bin/claude"),
        ],
        "agy" | "qwen" | "codex" | "gemini" => vec![
            home.join(format!(".local/bin/{id}")),
            PathBuf::from(format!("/opt/homebrew/bin/{id}")),
            PathBuf::from(format!("/usr/local/bin/{id}")),
        ],
        _ => Vec::new(),
    };
    candidates.into_iter().find(|p| p.is_file())
}

/// 解析要调用的本机智能体执行器（支持 `"auto"` 自动选择首个已安装的本机执行器）。
pub fn resolve_local_agent_bin(requested: &str) -> Result<(String, PathBuf)> {
    let norm = requested.trim().to_ascii_lowercase();
    if norm.is_empty() || norm == "auto" || norm == "local-rule-v2" {
        for id in AUTO_AGENT_ORDER {
            if let Some(path) = find_agent_binary(id) {
                return Ok(((*id).to_string(), path));
            }
        }
        return Err(WeSlackError::LlmEndpointUnreachable(
            "本机未检测到已安装的智能体执行器（claude / kimi / codex / gemini / opencode / agy）".into(),
        ));
    }

    if !AUTO_AGENT_ORDER.contains(&norm.as_str()) {
        return Err(WeSlackError::InvalidInput(format!(
            "不支持的本机智能体执行器 `{}`（可选：auto / claude / kimi / codex / gemini / opencode / agy）",
            requested
        )));
    }
    let path = find_agent_binary(&norm).ok_or_else(|| {
        WeSlackError::LlmEndpointUnreachable(format!(
            "本机未安装 `{}`，请在「设置 → 推理模型」切换为 auto 或其他已装执行器",
            norm
        ))
    })?;
    Ok((norm, path))
}

/// 通过本机已安装智能体 CLI 执行无交互结构化 JSON 推理（隔离空目录，绝不读写工作区文件）。
/// 安全加固：
/// - 出站前始终再做一次 `redact_sensitive_for_llm` 兜底脱敏；
/// - 真实 `claude` / `codex` 二进制经 stdin 管道传入提示词（不进 argv、避免 `ARG_MAX` 与进程表泄露）并禁用内置工具；
/// - 显式覆盖替身（`WESLACK_AGENT_<ID>_BIN`）保持既有 `-p <prompt>` 参数契约以兼容自动化测试。
pub fn call_local_agent_json(
    system_prompt: &str,
    redacted_user_prompt: &str,
    requested_model: &str,
    _max_tokens: u32,
) -> Result<(String, bool, String)> {
    let (agent_id, bin_path) = resolve_local_agent_bin(requested_model)?;
    let safe_user = redact_sensitive_for_llm(redacted_user_prompt);
    let combined = format!(
        "{}\n\n请严格只输出一个合法 JSON 对象，不要调用任何文件修改工具，不要输出额外解释。\n\n{}",
        system_prompt.trim(),
        safe_user.trim()
    );

    let work_dir = std::env::temp_dir().join("weslack-local-agent-infer");
    let _ = fs::create_dir_all(&work_dir);

    let is_override = override_agent_bin(&agent_id).is_some();
    let use_stdin_pipe = !is_override && matches!(agent_id.as_str(), "claude" | "codex");

    let mut cmd = Command::new(&bin_path);
    cmd.current_dir(&work_dir)
        .stdin(if use_stdin_pipe {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("PATH", enriched_path_env())
        .env_remove("ANTHROPIC_BASE_URL")
        .env_remove("ANTHROPIC_AUTH_TOKEN")
        .env_remove("ANTHROPIC_MODEL");

    if use_stdin_pipe && agent_id == "claude" {
        cmd.args(["-p", "--tools", ""]);
    } else if use_stdin_pipe && agent_id == "codex" {
        cmd.args(["exec", "-"]);
    } else if agent_id == "codex" {
        cmd.args(["exec", &combined]);
    } else {
        cmd.args(["-p", &combined]);
    }

    let mut child = cmd.spawn().map_err(|e| {
        WeSlackError::LlmEndpointUnreachable(format!(
            "启动本机智能体 `{}`（{}）失败: {}",
            agent_id,
            bin_path.display(),
            e
        ))
    })?;

    if use_stdin_pipe {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(combined.as_bytes());
            let _ = stdin.flush();
        }
    }

    let timeout_secs = std::env::var("WESLACK_LOCAL_AGENT_TIMEOUT_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_LOCAL_AGENT_TIMEOUT_SECS)
        .clamp(3, 180);
    let deadline = Instant::now() + Duration::from_secs(timeout_secs);

    let exit_status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(WeSlackError::LlmEndpointUnreachable(format!(
                        "本机智能体 `{}` 推理超时（>{} 秒）",
                        agent_id, timeout_secs
                    )));
                }
                thread::sleep(Duration::from_millis(40));
            }
            Err(e) => {
                let _ = child.kill();
                return Err(WeSlackError::LlmEndpointUnreachable(format!(
                    "等待本机智能体 `{}` 退出失败: {}",
                    agent_id, e
                )));
            }
        }
    };

    let mut stdout_buf = String::new();
    if let Some(mut out) = child.stdout.take() {
        let _ = out.read_to_string(&mut stdout_buf);
    }
    let mut stderr_buf = String::new();
    if let Some(mut err) = child.stderr.take() {
        let _ = err.read_to_string(&mut stderr_buf);
    }

    let trimmed = stdout_buf.trim().to_string();
    if !exit_status.success() || trimmed.is_empty() {
        let detail: String = stderr_buf.trim().chars().take(240).collect();
        return Err(WeSlackError::LlmEndpointUnreachable(format!(
            "本机智能体 `{}` 返回非零状态或空输出（{}）",
            agent_id,
            if detail.is_empty() {
                "请确认该 CLI 已完成本机登录"
            } else {
                &detail
            }
        )));
    }

    Ok((trimmed, false, format!("local_agent:{agent_id}")))
}

pub fn resolve_mlx_serve_bin() -> Option<PathBuf> {
    if let Ok(custom) = std::env::var("WESLACK_MLX_SERVE_BIN") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    let home = home_dir();
    for candidate in [
        home.join(".local/bin/mlx-serve"),
        PathBuf::from("/opt/homebrew/bin/mlx-serve"),
        PathBuf::from("/usr/local/bin/mlx-serve"),
    ] {
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn parse_loopback_port(base_url: &str, fallback_port: u16) -> Option<u16> {
    if !is_loopback_url(base_url, false) {
        return None;
    }
    crate::net_guard::normalized_url_origin(base_url)
        .map(|(_, _, p)| p)
        .or(Some(fallback_port))
}

fn probe_openai_loopback_models(base_url: &str, port: u16) -> (bool, Vec<String>) {
    let addr: SocketAddr = ([127, 0, 0, 1], port).into();
    if TcpStream::connect_timeout(&addr, Duration::from_millis(80)).is_err() {
        return (false, Vec::new());
    }
    let models_url = format!("{}/models", base_url.trim_end_matches('/'));
    let Ok(resp) = crate::net_guard::safe_get_text(&models_url, &[], 1, 256 * 1024, true) else {
        return (true, Vec::new());
    };
    if !(200..300).contains(&resp.status) {
        return (true, Vec::new());
    }
    let Ok(val) = serde_json::from_str::<Value>(&resp.body) else {
        return (true, Vec::new());
    };
    let models: Vec<String> = val
        .get("data")
        .and_then(|d| d.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.get("id").and_then(|v| v.as_str()).map(str::trim))
                .filter(|s| !s.is_empty())
                .take(12)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    (true, models)
}

/// 从本机模型名中估算参数量（十亿参数 B），用于避免 0.8B 迷你模型压过 7B/8B/14B 主力模型。
/// 严格区分 `4bit`/`8bit` 量化标记，支持 `0.8B`、`e4b`、`7B`、`8B`、`14B`、`32B`、`1.5B` 等常见命名。
pub fn estimate_model_param_billions(model_id: &str) -> Option<f32> {
    let lower = model_id.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    let bytes = lower.as_bytes();
    let len = bytes.len();
    let mut best: Option<f32> = None;
    let mut i = 0usize;
    while i < len {
        let is_start = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        let digit_start = if is_start && bytes[i].is_ascii_digit() {
            Some(i)
        } else if is_start
            && bytes[i] == b'e'
            && i + 1 < len
            && bytes[i + 1].is_ascii_digit()
        {
            Some(i + 1)
        } else {
            None
        };
        if let Some(ds) = digit_start {
            let mut j = ds;
            let mut saw_dot = false;
            while j < len {
                if bytes[j].is_ascii_digit() {
                    j += 1;
                } else if bytes[j] == b'.' && !saw_dot && j + 1 < len && bytes[j + 1].is_ascii_digit() {
                    saw_dot = true;
                    j += 1;
                } else {
                    break;
                }
            }
            if j < len && bytes[j] == b'b' {
                let end_ok = j + 1 == len || !bytes[j + 1].is_ascii_alphanumeric();
                if end_ok {
                    if let Ok(val) = lower[ds..j].parse::<f32>() {
                        if (0.1..=500.0).contains(&val) {
                            best = Some(match best {
                                Some(prev) => prev.max(val),
                                None => val,
                            });
                        }
                    }
                }
            }
            i = j.max(i + 1);
        } else {
            i += 1;
        }
    }
    best
}

fn model_capability_score(endpoint_id: &str, model_id: &str) -> i32 {
    match estimate_model_param_billions(model_id) {
        Some(b) if b >= 4.0 => 1000 + (b.min(32.0) * 10.0) as i32,
        Some(b) if b >= 3.0 => 600 + (b * 10.0) as i32,
        Some(b) => 100 + (b * 10.0) as i32,
        None => {
            if endpoint_id == "llama-server" || endpoint_id == "lm-studio" {
                900
            } else {
                500
            }
        }
    }
}

fn endpoint_tiebreak_priority(endpoint_id: &str) -> i32 {
    match endpoint_id {
        "mlx-serve" => 3,
        "llama-server" => 2,
        "lm-studio" => 1,
        _ => 0,
    }
}

/// 30s TTL 缓存探测真正零云端外泄的本机回环推理引擎（MLX-Serve :11234 / llama-server :8080 / LM Studio :1234）。
/// 优先选择 >=4B 的主力本地模型（避免 0.8B 玩具模型抢占 8B/14B 本地服务），绝不包含 Magpie 云路由代理，绝不阻塞热路径 RPC。
pub fn probe_local_inference_runtimes_cached() -> LocalRuntimesSnapshot {
    let mlx_url = std::env::var("WESLACK_MLX_SERVE_URL")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "http://127.0.0.1:11234/v1".to_string());
    let llama_url = std::env::var("WESLACK_LLAMA_SERVER_URL")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "http://127.0.0.1:8080/v1".to_string());
    let lms_url = std::env::var("WESLACK_LMSTUDIO_URL")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "http://127.0.0.1:1234/v1".to_string());
    let skip_probe = std::env::var("WESLACK_LOCAL_RUNTIME_SKIP_PROBE")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let cache_key = format!(
        "{mlx_url}|{llama_url}|{lms_url}|{skip_probe}|{}",
        std::env::var("WESLACK_MLX_SERVE_BIN").unwrap_or_default()
    );
    if let Ok(guard) = loopback_runtimes_cache().lock() {
        if let Some((key, ts, snap)) = guard.as_ref() {
            if key == &cache_key && ts.elapsed() < RUNTIME_CACHE_TTL {
                return snap.clone();
            }
        }
    }

    let mlx_bin = resolve_mlx_serve_bin();
    let specs: [(&str, &str, &str, u16); 3] = [
        ("mlx-serve", "MLX-Serve (Apple Silicon)", &mlx_url, 11234),
        ("llama-server", "llama.cpp (Metal)", &llama_url, 8080),
        ("lm-studio", "LM Studio", &lms_url, 1234),
    ];
    let mut endpoints = Vec::with_capacity(specs.len());
    for (id, label, url, default_port) in specs {
        let port = parse_loopback_port(url, default_port).unwrap_or(default_port);
        let valid_loopback =
            is_loopback_url(url, false) && !crate::provider_config::is_magpie_proxy_url(url);
        let (alive, models) = if !skip_probe && valid_loopback {
            probe_openai_loopback_models(url, port)
        } else {
            (false, Vec::new())
        };
        let default_model = models
            .iter()
            .max_by_key(|m| model_capability_score(id, m))
            .cloned();
        endpoints.push(LocalLoopbackEndpoint {
            id: id.to_string(),
            label: label.to_string(),
            base_url: url.to_string(),
            port,
            alive,
            models,
            default_model,
            zero_cloud_egress: true,
        });
    }
    let preferred_zero_egress = endpoints
        .iter()
        .filter(|e| e.alive)
        .filter_map(|e| {
            let model = e.default_model.as_deref()?;
            Some((
                (
                    model_capability_score(&e.id, model),
                    endpoint_tiebreak_priority(&e.id),
                ),
                e.clone(),
            ))
        })
        .max_by_key(|(rank, _)| *rank)
        .map(|(_, ep)| ep);
    let snapshot = LocalRuntimesSnapshot {
        mlx_serve_installed: mlx_bin.is_some(),
        mlx_serve_bin: mlx_bin.map(|p| p.to_string_lossy().to_string()),
        endpoints,
        preferred_zero_egress,
    };
    if let Ok(mut guard) = loopback_runtimes_cache().lock() {
        *guard = Some((cache_key, Instant::now(), snapshot.clone()));
    }
    snapshot
}

fn synthetic_loopback_cfg(base_url: &str, model: &str) -> StoredProviderConfig {
    let mut cfg = StoredProviderConfig::default();
    cfg.active = ProviderSlotId::Local;
    cfg.providers = StoredProviderSlots {
        local: StoredProviderSlot {
            provider_type: ProviderProtocol::Openai,
            base_url: base_url.to_string(),
            model: model.to_string(),
            api_key: String::new(),
            api_key_env: String::new(),
            api_protocol: crate::models::ApiProtocolMode::ChatCompletions,
            vision_enabled: false,
        },
        byok: cfg.providers.byok,
        cloud: cfg.providers.cloud,
    };
    cfg
}

fn record_tiered_usage(
    conn: Option<&rusqlite::Connection>,
    execution_tag: &str,
    provider: &str,
    model: &str,
    billing_mode: &str,
    usage: &crate::deep_analysis::LlmUsageCapture,
    system_prompt: &str,
    user_prompt: &str,
    output_text: &str,
) {
    let Some(c) = conn else {
        return;
    };
    let in_tok = if usage.input_tokens > 0 {
        usage.input_tokens
    } else {
        ((system_prompt.chars().count() + user_prompt.chars().count()) / 3).max(1) as i64
    };
    let out_tok = if usage.output_tokens > 0 {
        usage.output_tokens
    } else {
        (output_text.chars().count() / 3).max(1) as i64
    };
    let now_ts = chrono::Utc::now().timestamp();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    let _ = crate::ai_metering::record_ai_usage(
        c,
        &crate::ai_metering::AiUsageInput {
            execution_id: format!("tiered-{execution_tag}-{now_ts}-{nanos}"),
            provider: provider.to_string(),
            model: model.to_string(),
            billing_mode: billing_mode.to_string(),
            currency: "USD".to_string(),
            input_tokens: in_tok,
            output_tokens: out_tok,
            cache_read_tokens: usage.cache_read_tokens,
            cache_write_tokens: usage.cache_write_tokens,
            reasoning_tokens: usage.reasoning_tokens,
            explicit_cost_micro: if billing_mode == "local_free" {
                Some(0)
            } else {
                usage.provider_cost_micro
            },
            rounds_count: 1,
            context_breakdown: json!({
                "system_chars": system_prompt.chars().count() as i64,
                "user_chars": user_prompt.chars().count() as i64
            }),
            session_scope_hash: execution_tag.to_string(),
            created_at_ts: now_ts,
        },
    );
}

fn try_auto_zero_egress_local(
    conn: Option<&rusqlite::Connection>,
    execution_tag: &str,
    system_prompt: &str,
    user_prompt: &str,
    max_tokens: u32,
) -> Option<TieredJsonResult> {
    if std::env::var("WESLACK_DISABLE_AUTO_LOCAL_LLM")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
    {
        return None;
    }
    let snap = probe_local_inference_runtimes_cached();
    let ep = snap.preferred_zero_egress?;
    let model = ep.default_model?;
    let local_cfg = synthetic_loopback_cfg(&ep.base_url, &model);
    let (content, _trunc, _src, usage) = crate::deep_analysis::call_configured_chat_json_with_usage(
        system_prompt,
        user_prompt,
        &local_cfg,
        max_tokens,
    )
    .ok()??;
    let parsed = crate::deep_analysis::parse_model_json_value(&content).ok()?;
    record_tiered_usage(
        conn,
        execution_tag,
        &ep.id,
        &model,
        "local_free",
        &usage,
        system_prompt,
        user_prompt,
        &content,
    );
    Some(TieredJsonResult {
        value: parsed,
        raw_text: content,
        engine_source: format!("{}:{}", ep.id, model),
        tier: 1,
        leaves_computer: false,
    })
}

/// 统一三层零泄露推理路由（Tier 0 确定性 -> Tier 1 本机零外泄 MLX-Serve/llama-server -> Tier 2 显式配置的云端/BYOK/Magpie/LocalAgent）。
///
/// 硬不变量：
/// 1. `WESLACK_BRAIN_MODE=deterministic` 立即返回 `None`（纯确定性降级）；
/// 2. 绝不因 `127.0.0.1:3425`（Magpie）端口开放就静默劫持用户的离线/本机权重槽位；
/// 3. `LocalZeroEgressOnly`（含 `FamilyInner`）物理阻断一切 Tier 2 出站，仅允许 Tier 1 零外泄本机权重；
/// 4. Tier 2 调用前强制校验 `ai_metering::check_budget_allowed` + `redact_sensitive_for_llm` 并写入用量台账。
pub fn call_tiered_json(
    conn: Option<&rusqlite::Connection>,
    cfg: &StoredProviderConfig,
    privacy: TieredPrivacyScope,
    execution_tag: &str,
    system_prompt: &str,
    user_prompt: &str,
    max_tokens: u32,
) -> Option<TieredJsonResult> {
    if std::env::var("WESLACK_BRAIN_MODE")
        .map(|v| v.eq_ignore_ascii_case("deterministic"))
        .unwrap_or(false)
    {
        return None;
    }

    // 1. 用户显式配置了零外泄本机权重回环（如 local-mlx-serve / local-llamacpp / local-lmstudio）
    if is_zero_egress_local_llm(cfg) {
        if let Ok(Some((content, _trunc, src, usage))) =
            crate::deep_analysis::call_configured_chat_json_with_usage(
                system_prompt,
                user_prompt,
                cfg,
                max_tokens,
            )
        {
            if let Ok(parsed) = crate::deep_analysis::parse_model_json_value(&content) {
                record_tiered_usage(
                    conn,
                    execution_tag,
                    "local_loopback",
                    cfg.providers.local.model.trim(),
                    "local_free",
                    &usage,
                    system_prompt,
                    user_prompt,
                    &content,
                );
                return Some(TieredJsonResult {
                    value: parsed,
                    raw_text: content,
                    engine_source: src,
                    tier: 1,
                    leaves_computer: false,
                });
            }
        }
        return None;
    }

    // 2. 用户处于默认离线槽位（local + 空 base_url + 非 LocalAgent）：仅可自动借力已启动的零外泄本机权重，绝不碰云/Magpie
    if !slot_leaves_computer(cfg) {
        return try_auto_zero_egress_local(conn, execution_tag, system_prompt, user_prompt, max_tokens);
    }

    // 3. 当前激活槽位会离开本机（BYOK / Cloud / Magpie / LocalAgent）
    if privacy == TieredPrivacyScope::LocalZeroEgressOnly {
        // FamilyInner 硬隐私锁：绝不走 Tier 2，仅可尝试本机零外泄权重
        return try_auto_zero_egress_local(conn, execution_tag, system_prompt, user_prompt, max_tokens);
    }

    // 预算门控：超预算时优雅回落至本机零外泄权重或 Tier 0
    if let Some(c) = conn {
        if !crate::ai_metering::check_budget_allowed(c, 0.01).unwrap_or(true) {
            return try_auto_zero_egress_local(
                conn,
                execution_tag,
                system_prompt,
                user_prompt,
                max_tokens,
            );
        }
    }

    let safe_user = redact_sensitive_for_llm(user_prompt);
    let (content, _trunc, src, usage) =
        crate::deep_analysis::call_configured_chat_json_with_usage(
            system_prompt,
            &safe_user,
            cfg,
            max_tokens,
        )
        .ok()??;
    let parsed = crate::deep_analysis::parse_model_json_value(&content).ok()?;
    let active = cfg.active_slot();
    let (provider_label, billing_mode) = if cfg.active == ProviderSlotId::Local
        && active.provider_type == ProviderProtocol::LocalAgent
    {
        ("local_agent", "local_agent")
    } else if crate::provider_config::is_magpie_proxy_url(&active.base_url) {
        ("magpie", "api_key")
    } else {
        ("openai", "api_key")
    };
    record_tiered_usage(
        conn,
        execution_tag,
        provider_label,
        active.model.trim(),
        billing_mode,
        &usage,
        system_prompt,
        &safe_user,
        &content,
    );
    Some(TieredJsonResult {
        value: parsed,
        raw_text: content,
        engine_source: src,
        tier: 2,
        leaves_computer: true,
    })
}

pub fn resolve_llama_server_bin() -> Option<PathBuf> {
    if let Ok(custom) = std::env::var("WESLACK_LLAMA_SERVER_BIN") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    for candidate in ["/opt/homebrew/bin/llama-server", "/usr/local/bin/llama-server"] {
        let p = PathBuf::from(candidate);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

pub fn resolve_models_dir() -> PathBuf {
    if let Ok(custom) = std::env::var("WESLACK_MODELS_DIR") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    home_dir().join(".weslack/models")
}

fn llama_state_path() -> PathBuf {
    if let Ok(custom) = std::env::var("WESLACK_LLAMA_STATE_PATH") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    home_dir().join(".weslack/llama-server.json")
}

fn is_pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn probe_loopback_port(port: u16) -> bool {
    let addr: SocketAddr = ([127, 0, 0, 1], port).into();
    TcpStream::connect_timeout(&addr, Duration::from_millis(180)).is_ok()
}

fn scan_gguf_models(dir: &Path) -> Vec<Value> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return out;
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("gguf"))
                    .unwrap_or(false)
        })
        .collect();
    paths.sort();
    for p in paths.into_iter().take(24) {
        let size_mb = fs::metadata(&p)
            .map(|m| (m.len() as f64 / (1024.0 * 1024.0)).round() as u64)
            .unwrap_or(0);
        let name = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("model.gguf")
            .to_string();
        out.push(json!({
            "name": name,
            "path": p.to_string_lossy(),
            "size_mb": size_mb
        }));
    }
    out
}

fn read_managed_llama_state() -> Option<(u32, u16, String)> {
    let raw = fs::read_to_string(llama_state_path()).ok()?;
    let val: Value = serde_json::from_str(&raw).ok()?;
    let pid = val.get("pid").and_then(|v| v.as_u64())? as u32;
    let port = val.get("port").and_then(|v| v.as_u64()).unwrap_or(8080) as u16;
    let model = val
        .get("model_path")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if is_pid_alive(pid) {
        Some((pid, port, model))
    } else {
        None
    }
}

/// 探测本机无云端推理就绪态：已装 CLI 智能体 + Apple Silicon 原生 `llama-server` 与本地 GGUF 权重（30s TTL 缓存）。
pub fn probe_local_inference_runtime(cfg: &StoredProviderConfig) -> Value {
    let cache_key = format!(
        "{:?}|{:?}|{}|{}|{}",
        cfg.active,
        cfg.providers.local.provider_type,
        std::env::var("WESLACK_LLAMA_SERVER_BIN").unwrap_or_default(),
        std::env::var("WESLACK_MODELS_DIR").unwrap_or_default(),
        std::env::var("WESLACK_LLAMA_STATE_PATH").unwrap_or_default(),
    );
    if let Ok(guard) = runtime_cache().lock() {
        if let Some((cached_key, ts, cached)) = guard.as_ref() {
            if cached_key == &cache_key && ts.elapsed() < RUNTIME_CACHE_TTL {
                return cached.clone();
            }
        }
    }
    let out = probe_local_inference_runtime_uncached(cfg);
    if let Ok(mut guard) = runtime_cache().lock() {
        *guard = Some((cache_key, Instant::now(), out.clone()));
    }
    out
}

fn probe_local_inference_runtime_uncached(cfg: &StoredProviderConfig) -> Value {
    let llama_bin = resolve_llama_server_bin();
    let models_dir = resolve_models_dir();
    let gguf_models = scan_gguf_models(&models_dir);
    let managed = read_managed_llama_state();
    let managed_port = managed.as_ref().map(|(_, p, _)| *p).unwrap_or(8080);
    let loopback_alive = probe_loopback_port(managed_port);
    let executors: Vec<Value> = agent_executors()
        .into_iter()
        .map(|(id, label, available)| json!({ "id": id, "label": label, "available": available }))
        .collect();
    let ready_agent_count = executors
        .iter()
        .filter(|e| e.get("available").and_then(|v| v.as_bool()).unwrap_or(false))
        .count();

    let runtimes = probe_local_inference_runtimes_cached();
    let mlx_ep = runtimes.endpoints.iter().find(|e| e.id == "mlx-serve");
    json!({
        "platform": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "active_slot": cfg.active,
        "local_protocol": cfg.providers.local.provider_type,
        "llama_server_installed": llama_bin.is_some(),
        "llama_server_bin": llama_bin.map(|p| p.to_string_lossy().to_string()),
        "models_dir": models_dir.to_string_lossy(),
        "gguf_models": gguf_models,
        "managed_running": managed.is_some(),
        "managed_pid": managed.as_ref().map(|(pid, _, _)| *pid),
        "managed_port": managed_port,
        "managed_model": managed.as_ref().map(|(_, _, m)| m.clone()),
        "loopback_alive": loopback_alive,
        "loopback_url": format!("http://127.0.0.1:{managed_port}/v1"),
        "mlx_serve_installed": runtimes.mlx_serve_installed,
        "mlx_serve_bin": runtimes.mlx_serve_bin,
        "mlx_serve_alive": mlx_ep.map(|e| e.alive).unwrap_or(false),
        "mlx_serve_url": mlx_ep.map(|e| e.base_url.clone()).unwrap_or_else(|| "http://127.0.0.1:11234/v1".to_string()),
        "mlx_serve_models": mlx_ep.map(|e| e.models.clone()).unwrap_or_default(),
        "loopback_runtimes": runtimes.endpoints,
        "recommended_cli": RECOMMENDED_LLAMA_CLI,
        "ready_agent_count": ready_agent_count,
        "local_agents": executors
    })
}

/// 启停本机 `llama-server`（严格绑定 `127.0.0.1`，绝不监听外网，绝不使用 Ollama）。
pub fn control_local_llama_server(
    action: &str,
    model_path: Option<&str>,
    port: u16,
    cfg: &StoredProviderConfig,
) -> Result<Value> {
    let bind_port = if port == 0 { 8080 } else { port };
    match action.trim() {
        "start" => {
            if let Some((pid, existing_port, _)) = read_managed_llama_state() {
                return Ok(json!({
                    "ok": true,
                    "message": format!("本机离线模型服务已在运行（PID {}，端口 {}）", pid, existing_port),
                    "runtime": probe_local_inference_runtime(cfg)
                }));
            }
            let bin = resolve_llama_server_bin().ok_or_else(|| {
                WeSlackError::InvalidInput(
                    "未检测到 /opt/homebrew/bin/llama-server，请先安装 llama.cpp 后再启动离线权重服务".into(),
                )
            })?;
            let models_dir = resolve_models_dir();
            let chosen_model = match model_path.map(str::trim).filter(|s| !s.is_empty()) {
                Some(p) => PathBuf::from(p),
                None => scan_gguf_models(&models_dir)
                    .first()
                    .and_then(|v| v.get("path").and_then(|x| x.as_str()))
                    .map(PathBuf::from)
                    .ok_or_else(|| {
                        WeSlackError::InvalidInput(format!(
                            "目录 {} 中未找到 .gguf 模型文件，可先在终端运行一键拉取命令",
                            models_dir.display()
                        ))
                    })?,
            };
            if !chosen_model.is_file()
                || !chosen_model
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("gguf"))
                    .unwrap_or(false)
            {
                return Err(WeSlackError::InvalidInput(format!(
                    "离线模型路径无效（必须为存在的 .gguf 文件）：{}",
                    chosen_model.display()
                )));
            }
            let state_path = llama_state_path();
            if let Some(parent) = state_path.parent() {
                ensure_secure_data_dir(parent)?;
            }
            let log_path = state_path
                .parent()
                .map(|p| p.join("llama-server.log"))
                .unwrap_or_else(|| home_dir().join(".weslack/llama-server.log"));
            let log_file = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&log_path)
                .map_err(|e| WeSlackError::StorageIo(format!("创建离线模型日志失败: {}", e)))?;
            let err_file = log_file
                .try_clone()
                .map_err(|e| WeSlackError::StorageIo(format!("复制日志句柄失败: {}", e)))?;

            let child = Command::new(&bin)
                .args([
                    "--model",
                    &chosen_model.to_string_lossy(),
                    "--host",
                    "127.0.0.1",
                    "--port",
                    &bind_port.to_string(),
                    "-ngl",
                    "99",
                    "-c",
                    "8192",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::from(log_file))
                .stderr(Stdio::from(err_file))
                .spawn()
                .map_err(|e| WeSlackError::StorageIo(format!("启动 llama-server 失败: {}", e)))?;

            let pid = child.id();
            let state_bytes = serde_json::to_vec_pretty(&json!({
                "pid": pid,
                "port": bind_port,
                "model_path": chosen_model.to_string_lossy()
            }))
            .map_err(|e| WeSlackError::StorageIo(format!("序列化离线模型状态失败: {}", e)))?;
            write_secure_file_atomic(&state_path, &state_bytes)?;
            thread::sleep(Duration::from_millis(250));
            invalidate_local_runtime_cache();
            Ok(json!({
                "ok": true,
                "message": format!("已启动本机 Metal 离线推理服务（127.0.0.1:{}，PID {}）", bind_port, pid),
                "runtime": probe_local_inference_runtime(cfg)
            }))
        }
        "stop" => {
            let state_path = llama_state_path();
            if let Some((pid, _, _)) = read_managed_llama_state() {
                let _ = Command::new("kill").arg(pid.to_string()).status();
                thread::sleep(Duration::from_millis(120));
            }
            let _ = fs::remove_file(&state_path);
            invalidate_local_runtime_cache();
            Ok(json!({
                "ok": true,
                "message": "已停止本机托管离线模型服务",
                "runtime": probe_local_inference_runtime(cfg)
            }))
        }
        other => Err(WeSlackError::InvalidInput(format!(
            "不支持的离线运行时动作: {}（仅支持 start / stop）",
            other
        ))),
    }
}

#[cfg(test)]
mod ranking_tests {
    use super::*;

    #[test]
    fn estimate_model_param_billions_parses_common_names_and_ignores_quant_bits() {
        assert_eq!(
            estimate_model_param_billions("mlx-community/Qwen3.5-0.8B-MLX-4bit"),
            Some(0.8)
        );
        assert_eq!(
            estimate_model_param_billions("mlx-community/gemma-4-e4b-it-4bit"),
            Some(4.0)
        );
        assert_eq!(
            estimate_model_param_billions("Qwen3-8B-Q4_K_M.gguf"),
            Some(8.0)
        );
        assert_eq!(
            estimate_model_param_billions("qwen3-14b-instruct"),
            Some(14.0)
        );
        assert_eq!(
            estimate_model_param_billions("Qwen2.5-1.5B-Instruct-4bit"),
            Some(1.5)
        );
        assert_eq!(estimate_model_param_billions("custom-local-4bit"), None);
    }

    #[test]
    fn capable_llama_8b_outranks_tiny_mlx_08b() {
        let tiny_score = model_capability_score("mlx-serve", "mlx-community/Qwen3.5-0.8B-MLX-4bit");
        let llama_8b = model_capability_score("llama-server", "Qwen3-8B-Q4_K_M.gguf");
        let llama_unknown = model_capability_score("llama-server", "local-model");
        let mlx_4b = model_capability_score("mlx-serve", "mlx-community/gemma-4-e4b-it-4bit");
        assert!(llama_8b > tiny_score, "8B must beat 0.8B");
        assert!(llama_unknown > tiny_score, "llama-server default must beat 0.8B");
        assert!(mlx_4b > tiny_score, "4B MLX must beat 0.8B");
        assert!(llama_8b > mlx_4b, "8B must beat 4B");
    }
}
