use crate::error::{Result, WeSlackError};
use crate::models::{AgentChat, AgentContextRef, MessageSpan};
use crate::storage::HybridStore;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

const CONTEXT_MESSAGE_LIMIT: usize = 40;
const CONTEXT_ATTACHMENT_LIMIT: usize = 10;

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}

fn make_id(prefix: &str, seed: &str, now: i64) -> String {
    let mut hasher = Sha256::new();
    hasher.update(seed.as_bytes());
    hasher.update(now.to_string().as_bytes());
    let digest = hasher.finalize();
    format!(
        "{}-{:02x}{:02x}{:02x}{:02x}",
        prefix, digest[0], digest[1], digest[2], digest[3]
    )
}

/// 微信接收文件落在容器目录的按月文件夹里，文件名可能带 (1)/(3) 副本后缀。
fn wechat_file_roots() -> Vec<PathBuf> {
    if let Ok(custom) = std::env::var("WESLACK_WECHAT_FILES_DIR") {
        let p = PathBuf::from(custom);
        if p.is_dir() {
            return vec![p];
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    let base = PathBuf::from(home)
        .join("Library/Containers/com.tencent.xinWeChat/Data/Documents/xwechat_files");
    let mut roots = Vec::new();
    let Ok(entries) = fs::read_dir(&base) else {
        return roots;
    };
    for entry in entries.flatten() {
        let file_dir = entry.path().join("msg/file");
        if file_dir.is_dir() {
            roots.push(file_dir);
        }
    }
    roots
}

fn walk_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 3 || out.len() > 4000 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk_files(&path, depth + 1, out);
        } else {
            out.push(path);
        }
    }
}

/// 把微信消息里的文件名解析成本机真实附件路径（存在才返回）。
pub fn resolve_wechat_attachment(file_name: &str) -> Option<PathBuf> {
    let wanted = file_name.trim();
    if wanted.is_empty() {
        return None;
    }
    let stem = wanted
        .rsplit_once('.')
        .map(|(s, _)| s.to_string())
        .unwrap_or_else(|| wanted.to_string());
    let ext = wanted.rsplit_once('.').map(|(_, e)| e.to_lowercase());
    let mut best: Option<(u64, PathBuf)> = None;
    for root in wechat_file_roots() {
        let mut files = Vec::new();
        walk_files(&root, 0, &mut files);
        for path in files {
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if let Some(want_ext) = ext.as_deref() {
                let matches_ext = name
                    .rsplit_once('.')
                    .map(|(_, e)| e.eq_ignore_ascii_case(want_ext))
                    .unwrap_or(false);
                if !matches_ext {
                    continue;
                }
            }
            let normalized = name
                .rsplit_once('.')
                .map(|(s, _)| s)
                .unwrap_or(name)
                .trim_end_matches(|c: char| c == ')' || c.is_ascii_digit() || c == '（')
                .trim_end();
            if !normalized.starts_with(&stem) && !name.starts_with(&stem) {
                continue;
            }
            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            if best
                .as_ref()
                .map(|(best_ts, _)| mtime > *best_ts)
                .unwrap_or(true)
            {
                best = Some((mtime, path));
            }
        }
    }
    best.map(|(_, p)| p)
}

fn message_file_names(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(inner) = text.strip_prefix("[文件]") {
        let trimmed = inner.trim();
        if !trimmed.is_empty() {
            out.push(trimmed.to_string());
        }
    }
    // 兼容合并转发展开后的 `[附件: xxx.docx]` 标记
    let mut rest = text;
    while let Some(pos) = rest.find("[附件:") {
        let after = &rest[pos + "[附件:".len()..];
        if let Some(end) = after.find(']') {
            let name = after[..end].trim();
            if name.contains('.') && !out.iter().any(|e| e == name) {
                out.push(name.to_string());
            }
            rest = &after[end + 1..];
        } else {
            break;
        }
    }
    for token in text.split_whitespace() {
        if token.contains('.') {
            let lower = token.to_lowercase();
            if [
                ".docx", ".doc", ".pdf", ".xlsx", ".xls", ".pptx", ".csv", ".zip",
            ]
            .iter()
            .any(|ext| lower.ends_with(ext))
            {
                let cleaned = token.trim_matches(|c: char| {
                    c == '['
                        || c == ']'
                        || c == '（'
                        || c == '）'
                        || c == '('
                        || c == ')'
                        || c == ','
                });
                if !cleaned.is_empty() && !out.iter().any(|e| e == cleaned) {
                    out.push(cleaned.to_string());
                }
            }
        }
    }
    out
}

/// 组装一条对话轮次要附带的微信上下文：会话最近原文 + 可落盘附件绝对路径。
pub fn build_context_refs(
    store: &HybridStore,
    session_id: &str,
    span: Option<&MessageSpan>,
) -> Result<Vec<AgentContextRef>> {
    let mut refs = Vec::new();
    let session_title = store
        .list_sessions()?
        .into_iter()
        .find(|s| s.session_id == session_id)
        .map(|s| s.title)
        .unwrap_or_default();
    let messages = if let Some(span) = span {
        span.messages.clone()
    } else if session_id.is_empty() {
        Vec::new()
    } else {
        // 若本机已具备快速离线 ASR，静默补转最近至多 2 条未转写语音，让智能体直接读到语音正文
        if crate::wechat_voice::has_fast_offline_asr() {
            let _ = crate::wechat_voice::transcribe_session_voices(store, Some(session_id), 2);
        }
        store.get_recent_session_messages(session_id, CONTEXT_MESSAGE_LIMIT)?
    };
    let channel_hint = span.map(|s| s.channel_id.as_str()).unwrap_or("");
    if let Ok(memories) =
        crate::memory::recall_memories_for_agent(store, session_id, channel_hint, &session_title, 4)
    {
        for mem in memories {
            let kind_tag = match mem.kind {
                crate::models::MemoryEntityKind::Person => "人物记忆",
                crate::models::MemoryEntityKind::Matter => "事项记忆",
            };
            refs.push(AgentContextRef {
                kind: "memory".to_string(),
                label: format!("{} · {}", kind_tag, mem.title),
                detail: mem.summary.clone(),
                path: mem.workspace_path.clone(),
                message_id: None,
            });
        }
    }
    if !session_id.is_empty() {
        if let Some(binding) =
            crate::workspace_binding::find_binding_for_session(session_id, &session_title)
        {
            refs.push(AgentContextRef {
                kind: "workspace".to_string(),
                label: binding.display_name.clone(),
                detail: format!("已绑定本地工作区：{}", binding.workspace_path.display()),
                path: Some(binding.workspace_path.to_string_lossy().to_string()),
                message_id: None,
            });
        }
        refs.push(AgentContextRef {
            kind: "session".to_string(),
            label: session_title.clone(),
            detail: format!(
                "读取最近 {} 条消息（只读）",
                messages.len().min(CONTEXT_MESSAGE_LIMIT)
            ),
            path: None,
            message_id: None,
        });
    }
    let mut seen_files: Vec<String> = Vec::new();
    for msg in messages.iter().rev() {
        for name in message_file_names(&msg.display_text) {
            if seen_files.len() >= CONTEXT_ATTACHMENT_LIMIT || seen_files.contains(&name) {
                continue;
            }
            seen_files.push(name.clone());
            let resolved = resolve_wechat_attachment(&name);
            refs.push(AgentContextRef {
                kind: "attachment".to_string(),
                label: name,
                detail: match &resolved {
                    Some(path) => format!("本机附件：{}", path.display()),
                    None => "未在本机微信目录找到该文件，需要用户补充".to_string(),
                },
                path: resolved.map(|p| p.to_string_lossy().to_string()),
                message_id: Some(msg.message_id.clone()),
            });
        }
    }
    if !session_id.is_empty() && seen_files.len() < CONTEXT_ATTACHMENT_LIMIT {
        let image_queries: Vec<(String, i64)> = messages
            .iter()
            .filter(|m| m.msg_type.eq_ignore_ascii_case("image"))
            .map(|m| (m.message_id.clone(), m.timestamp))
            .collect();
        if !image_queries.is_empty() {
            let cache_root = store
                .db_path()
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            let decrypted = crate::wechat_media::resolve_session_decrypted_images(
                cache_root,
                session_id,
                &image_queries,
            );
            for msg in messages.iter().rev() {
                if seen_files.len() >= CONTEXT_ATTACHMENT_LIMIT {
                    break;
                }
                if let Some(img_path) = decrypted.get(&msg.message_id) {
                    let ext = img_path
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("jpg");
                    let short_id: String = msg
                        .message_id
                        .rsplit('-')
                        .next()
                        .unwrap_or("img")
                        .chars()
                        .take(12)
                        .collect();
                    let label = format!("微信图片-{short_id}.{ext}");
                    if seen_files.contains(&label) {
                        continue;
                    }
                    seen_files.push(label.clone());
                    refs.push(AgentContextRef {
                        kind: "attachment".to_string(),
                        label,
                        detail: format!("本机已解密图片：{}", img_path.display()),
                        path: Some(img_path.to_string_lossy().to_string()),
                        message_id: Some(msg.message_id.clone()),
                    });
                }
            }
        }
    }
    Ok(refs)
}

pub fn preview_agent_context(
    store: &HybridStore,
    session_id: &str,
    span_id: Option<&str>,
) -> Result<Vec<AgentContextRef>> {
    let span = match span_id.filter(|s| !s.trim().is_empty()) {
        Some(id) => store.get_message_span(id)?,
        None => None,
    };
    build_context_refs(store, session_id, span.as_ref())
}

pub fn create_agent_chat(
    db_path: &Path,
    title: &str,
    session_id: &str,
    channel_id: &str,
    agent_id: &str,
) -> Result<AgentChat> {
    let store = HybridStore::open(db_path)?;
    let now = now_secs();
    let session_title = store
        .list_sessions()?
        .into_iter()
        .find(|s| s.session_id == session_id)
        .map(|s| s.title)
        .unwrap_or_default();
    let resolved_title = if title.trim().is_empty() {
        if session_title.is_empty() {
            "本机智能体对话".to_string()
        } else {
            format!("{session_title} · 智能体")
        }
    } else {
        title.trim().to_string()
    };
    let chat = AgentChat {
        chat_id: make_id("chat", &format!("{session_id}:{resolved_title}"), now),
        title: resolved_title,
        session_id: session_id.to_string(),
        session_title,
        channel_id: channel_id.to_string(),
        agent_id: if agent_id.trim().is_empty() {
            "claude"
        } else {
            agent_id
        }
        .to_string(),
        session_ref: String::new(),
        status: "idle".to_string(),
        last_preview: String::new(),
        turn_count: 0,
        created_ts: now,
        updated_ts: now,
    };
    store.insert_agent_chat(&chat)?;
    Ok(chat)
}

/// 发一轮对话：ACP 常驻会话多轮，流式回传；上下文（含微信附件）由本模块拼装。
pub fn send_agent_chat_message(
    db_path: &Path,
    chat_id: &str,
    text: &str,
    agent_id: Option<&str>,
    span_id: Option<&str>,
) -> Result<crate::models::AgentChatTurn> {
    let store = HybridStore::open(db_path)?;
    let chat = store
        .get_agent_chat(chat_id)?
        .ok_or_else(|| WeSlackError::InvalidInput(format!("对话 {chat_id} 不存在")))?;
    let span = match span_id.filter(|s| !s.trim().is_empty()) {
        Some(id) => store.get_message_span(id)?,
        None => None,
    };
    let refs = build_context_refs(&store, &chat.session_id, span.as_ref())?;
    crate::agent_acp::send_chat_turn(db_path, chat_id, text, agent_id, span_id, &refs)
}
