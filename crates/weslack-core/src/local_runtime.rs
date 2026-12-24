//! 本机无云端推理运行时：
//! 1. 直接复用本机已安装的智能体 CLI（claude / kimi / codex / gemini / opencode / agy / qwen）完成结构化 JSON 推理；
//! 2. 探测并管理 Apple Silicon 原生 `llama-server`（Metal 100% 端侧离线回环，严守零 Ollama 红线）。

use crate::agent_tasks::agent_executors;
use crate::error::{Result, WeSlackError};
use crate::provider_config::StoredProviderConfig;
use crate::security::{ensure_secure_data_dir, write_secure_file_atomic};
use serde_json::{json, Value};
use std::fs;
use std::io::Read;
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

const RUNTIME_CACHE_TTL: Duration = Duration::from_secs(30);

fn runtime_cache() -> &'static Mutex<Option<(String, Instant, Value)>> {
    static CACHE: OnceLock<Mutex<Option<(String, Instant, Value)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

pub fn invalidate_local_runtime_cache() {
    if let Ok(mut guard) = runtime_cache().lock() {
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
pub fn call_local_agent_json(
    system_prompt: &str,
    redacted_user_prompt: &str,
    requested_model: &str,
    _max_tokens: u32,
) -> Result<(String, bool, String)> {
    let (agent_id, bin_path) = resolve_local_agent_bin(requested_model)?;
    let combined = format!(
        "{}\n\n请严格只输出一个合法 JSON 对象，不要调用任何文件修改工具，不要输出额外解释。\n\n{}",
        system_prompt.trim(),
        redacted_user_prompt.trim()
    );

    let work_dir = std::env::temp_dir().join("weslack-local-agent-infer");
    let _ = fs::create_dir_all(&work_dir);

    let mut cmd = Command::new(&bin_path);
    cmd.current_dir(&work_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("PATH", enriched_path_env())
        .env_remove("ANTHROPIC_BASE_URL")
        .env_remove("ANTHROPIC_AUTH_TOKEN")
        .env_remove("ANTHROPIC_MODEL");

    if agent_id == "codex" {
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
