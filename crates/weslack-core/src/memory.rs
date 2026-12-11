//! 持久「人物 & 事项」长期记忆合成、检索与隐私隔离模块。
//!
//! - 100% 本地确定性合成（零外部模型依赖，支持离线与云端增强）；
//! - 严格保留用户手工编辑的 `manual_notes` 与 `pinned` 状态；
//! - `CircleTier::FamilyInner` 启用本机硬隐私锁：绝不注入非家庭商业智能体上下文，绝不经外部 MCP 泄露。

use crate::error::Result;
use crate::models::{
    ChannelKind, CircleTier, MemoryEntityKind, MemoryProfile, TRIAGE_INBOX_CHANNEL_ID,
};
use crate::security::redact_sensitive_for_llm;
use crate::storage::HybridStore;
use crate::workspace_binding::find_binding_for_session;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};

fn slug_hash(prefix: &str, seed: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(seed.trim().to_lowercase().as_bytes());
    let d = hasher.finalize();
    format!(
        "{}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        prefix, d[0], d[1], d[2], d[3], d[4], d[5]
    )
}

fn push_unique_bounded(target: &mut Vec<String>, item: &str, max_len: usize) {
    let cleaned = item.trim();
    if cleaned.is_empty() || target.len() >= max_len {
        return;
    }
    if !target.iter().any(|existing| existing == cleaned) {
        target.push(cleaned.to_string());
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(max_chars).collect();
    out.push('…');
    out
}

fn is_self_name(name: &str, aliases: &[String]) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed == "我" || trimmed == "self" || trimmed == "群成员" {
        return true;
    }
    aliases.iter().any(|a| !a.trim().is_empty() && a.trim() == trimmed)
}

fn extract_filenames_from_text(text: &str) -> Vec<String> {
    let mut files = Vec::new();
    for ext in [".docx", ".doc", ".pdf", ".xlsx", ".xls", ".pptx", ".csv", ".zip"] {
        for token in text.split_whitespace() {
            let cleaned = token.trim_matches(|c: char| {
                matches!(c, '[' | ']' | '(' | ')' | '（' | '）' | ',' | '，' | '。' | ':' | '：')
            });
            if cleaned.to_ascii_lowercase().ends_with(ext) && !files.iter().any(|f| f == cleaned) {
                files.push(cleaned.to_string());
            }
        }
    }
    files
}

fn looks_like_fact_sentence(text: &str) -> bool {
    let t = text.trim();
    if t.chars().count() < 8 {
        return false;
    }
    let markers = [
        "报价", "单价", "总价", "预算", "定版", "确认", "方案", "合同", "违约", "交期", "截关",
        "腾房", "申报", "报税", "发票", "底价", "USD", "RMB", "¥", "万", "元",
    ];
    markers.iter().any(|m| t.contains(m))
}

/// 从微信会话、联系人名录、虚拟频道、粘贴深析、行动待办与主动提醒中增量合成「人物 & 事项」长期记忆档案。
pub fn synthesize_memories(store: &HybridStore, now_ts: i64) -> Result<usize> {
    let sessions = store.list_sessions()?;
    let contacts = store.list_contacts()?;
    let todos = store.list_todos(None)?;
    let proactive = store.list_proactive_items(None, false, 120)?;
    let entries = store.list_analysis_entries("", 60)?;
    let channels = store.list_virtual_channels()?;
    let tasks = store.list_agent_tasks(40)?;
    let settings = store.load_settings()?;

    let mut written = 0usize;

    // 1. 人物档案合成（Person）
    struct PersonAcc {
        key: String,
        title: String,
        subtitle: String,
        circle: CircleTier,
        key_facts: Vec<String>,
        commitments: Vec<String>,
        preferences: Vec<String>,
        linked_sessions: Vec<String>,
        workspace_path: Option<String>,
        recent_files: Vec<String>,
        source_count: usize,
    }
    let mut people: BTreeMap<String, PersonAcc> = BTreeMap::new();

    // 1a. 已登记联系人名录
    for c in &contacts {
        let name = c.display_name.trim();
        if name.is_empty() || is_self_name(name, &settings.current_user_aliases) {
            continue;
        }
        let key = name.to_lowercase();
        let subtitle = match (&c.role_hint, &c.organization_hint) {
            (Some(r), Some(o)) if !r.is_empty() && !o.is_empty() => format!("{} · {}", r, o),
            (Some(r), _) if !r.is_empty() => r.clone(),
            (_, Some(o)) if !o.is_empty() => o.clone(),
            _ => "联系人".to_string(),
        };
        let acc = people.entry(key.clone()).or_insert_with(|| PersonAcc {
            key,
            title: name.to_string(),
            subtitle: subtitle.clone(),
            circle: CircleTier::NetworkNurture,
            key_facts: Vec::new(),
            commitments: Vec::new(),
            preferences: Vec::new(),
            linked_sessions: Vec::new(),
            workspace_path: None,
            recent_files: Vec::new(),
            source_count: 1,
        });
        if acc.subtitle == "联系人" && subtitle != "联系人" {
            acc.subtitle = subtitle;
        }
        if !c.contact_id.is_empty() {
            push_unique_bounded(&mut acc.linked_sessions, &c.contact_id, 8);
        }
    }

    // 1b. 白名单会话（1:1 对话直接成人物卡，群聊提取关键活跃发言人）
    let mut session_circle_map: BTreeMap<String, CircleTier> = BTreeMap::new();
    for s in &sessions {
        session_circle_map.insert(s.session_id.clone(), s.circle);
        if !s.whitelisted || s.blacklisted {
            continue;
        }
        let msgs = store.get_recent_session_messages(&s.session_id, 60).unwrap_or_default();
        let binding = find_binding_for_session(&s.session_id, &s.title);
        let ws_path = binding.map(|b| b.workspace_path.to_string_lossy().to_string());

        if !s.is_group && !s.title.trim().is_empty() {
            let key = s.title.trim().to_lowercase();
            let acc = people.entry(key.clone()).or_insert_with(|| PersonAcc {
                key,
                title: s.title.trim().to_string(),
                subtitle: s.circle.display_label().to_string(),
                circle: s.circle,
                key_facts: Vec::new(),
                commitments: Vec::new(),
                preferences: Vec::new(),
                linked_sessions: Vec::new(),
                workspace_path: ws_path.clone(),
                recent_files: Vec::new(),
                source_count: 0,
            });
            if s.circle == CircleTier::FamilyInner {
                acc.circle = CircleTier::FamilyInner;
            } else if acc.circle == CircleTier::NetworkNurture {
                acc.circle = s.circle;
            }
            if acc.workspace_path.is_none() {
                acc.workspace_path = ws_path.clone();
            }
            push_unique_bounded(&mut acc.linked_sessions, &s.session_id, 8);
            acc.source_count += msgs.len().max(1);
            for m in msgs.iter().rev() {
                if looks_like_fact_sentence(&m.display_text) {
                    push_unique_bounded(
                        &mut acc.key_facts,
                        &truncate_chars(&m.display_text, 96),
                        8,
                    );
                }
                for f in extract_filenames_from_text(&m.display_text) {
                    push_unique_bounded(&mut acc.recent_files, &f, 8);
                }
            }
        } else {
            // 群聊中的活跃非己方关键发言人
            for m in msgs.iter().rev() {
                if is_self_name(&m.sender_name, &settings.current_user_aliases) {
                    continue;
                }
                let key = m.sender_name.trim().to_lowercase();
                let acc = people.entry(key.clone()).or_insert_with(|| PersonAcc {
                    key,
                    title: m.sender_name.trim().to_string(),
                    subtitle: format!("{} · {}", s.circle.display_label(), truncate_chars(&s.title, 18)),
                    circle: s.circle,
                    key_facts: Vec::new(),
                    commitments: Vec::new(),
                    preferences: Vec::new(),
                    linked_sessions: Vec::new(),
                    workspace_path: ws_path.clone(),
                    recent_files: Vec::new(),
                    source_count: 0,
                });
                if s.circle == CircleTier::FamilyInner {
                    acc.circle = CircleTier::FamilyInner;
                }
                if acc.workspace_path.is_none() {
                    acc.workspace_path = ws_path.clone();
                }
                push_unique_bounded(&mut acc.linked_sessions, &s.session_id, 8);
                acc.source_count += 1;
                if looks_like_fact_sentence(&m.display_text) {
                    push_unique_bounded(
                        &mut acc.key_facts,
                        &truncate_chars(&m.display_text, 96),
                        8,
                    );
                }
                for f in extract_filenames_from_text(&m.display_text) {
                    push_unique_bounded(&mut acc.recent_files, &f, 8);
                }
            }
        }
    }

    // 1c. 从粘贴深析台账补充人物角色与定版事实
    for e in &entries {
        let is_family_entry = sessions.iter().any(|s| {
            s.circle == CircleTier::FamilyInner
                && !s.title.is_empty()
                && (e.chat.contains(&s.title) || s.title.contains(&e.chat))
        });
        for person in &e.deep.people {
            let name = person.name.trim();
            if name.is_empty() || is_self_name(name, &settings.current_user_aliases) {
                continue;
            }
            let key = name.to_lowercase();
            let acc = people.entry(key.clone()).or_insert_with(|| PersonAcc {
                key,
                title: name.to_string(),
                subtitle: if person.role.trim().is_empty() {
                    "深析台账联系人".to_string()
                } else {
                    person.role.trim().to_string()
                },
                circle: if is_family_entry {
                    CircleTier::FamilyInner
                } else {
                    CircleTier::CustomerDelivery
                },
                key_facts: Vec::new(),
                commitments: Vec::new(),
                preferences: Vec::new(),
                linked_sessions: Vec::new(),
                workspace_path: None,
                recent_files: Vec::new(),
                source_count: 1,
            });
            if is_family_entry {
                acc.circle = CircleTier::FamilyInner;
            }
            if !person.role.trim().is_empty() && acc.subtitle == "联系人" {
                acc.subtitle = person.role.trim().to_string();
            }
            for f in &e.deep.facts {
                push_unique_bounded(&mut acc.key_facts, &truncate_chars(f, 96), 8);
            }
        }
    }

    // 1d. 关联未完成行动待办与主动提醒至人物承诺
    for todo in &todos {
        if todo.completed {
            continue;
        }
        let owner_key = todo.owner_name.trim().to_lowercase();
        let line = match &todo.due_hint {
            Some(due) if !due.trim().is_empty() => format!("{}（{}）", todo.title, due.trim()),
            _ => todo.title.clone(),
        };
        if let Some(acc) = people.get_mut(&owner_key) {
            push_unique_bounded(&mut acc.commitments, &truncate_chars(&line, 88), 8);
        } else {
            for acc in people.values_mut() {
                if acc.linked_sessions.iter().any(|sid| sid == &todo.session_id) {
                    push_unique_bounded(&mut acc.commitments, &truncate_chars(&line, 88), 8);
                }
            }
        }
    }
    for pi in &proactive {
        for acc in people.values_mut() {
            if acc.linked_sessions.iter().any(|sid| sid == &pi.session_id) {
                push_unique_bounded(&mut acc.commitments, &truncate_chars(&pi.title, 88), 8);
                if pi.circle == CircleTier::FamilyInner {
                    acc.circle = CircleTier::FamilyInner;
                }
            }
        }
    }

    for acc in people.into_values().take(48) {
        let summary = if !acc.commitments.is_empty() {
            format!(
                "{}（{}），当前有 {} 项待跟进承诺：{}",
                acc.title,
                acc.subtitle,
                acc.commitments.len(),
                truncate_chars(&acc.commitments[0], 64)
            )
        } else if !acc.key_facts.is_empty() {
            format!(
                "{}（{}），最近关键信息：{}",
                acc.title,
                acc.subtitle,
                truncate_chars(&acc.key_facts[0], 68)
            )
        } else {
            format!("{}（{}），已纳入本机长期人物档案。", acc.title, acc.subtitle)
        };
        let profile = MemoryProfile {
            memory_id: slug_hash("mem-person", &acc.key),
            kind: MemoryEntityKind::Person,
            title: acc.title,
            subtitle: acc.subtitle,
            circle: acc.circle,
            summary,
            key_facts: acc.key_facts,
            commitments: acc.commitments,
            preferences: acc.preferences,
            linked_session_ids: acc.linked_sessions,
            linked_channel_id: None,
            workspace_path: acc.workspace_path,
            recent_files: acc.recent_files,
            pinned: false,
            manual_notes: String::new(),
            source_count: acc.source_count.max(1),
            updated_ts: now_ts,
        };
        store.upsert_memory_profile(&profile, true)?;
        written += 1;
    }

    // 2. 事项/项目档案合成（Matter）
    let mut seen_matters: HashSet<String> = HashSet::new();

    // 2a. 从已建档虚拟 #频道合成事项档案
    for ch in &channels {
        if ch.channel_id == TRIAGE_INBOX_CHANNEL_ID || ch.archived {
            continue;
        }
        let spans = store.list_channel_spans(&ch.channel_id, 20).unwrap_or_default();
        let mut linked_sessions = Vec::new();
        let mut key_facts = Vec::new();
        let mut recent_files = Vec::new();
        let mut commitments = Vec::new();
        let mut source_count = 0usize;

        for sp in &spans {
            push_unique_bounded(&mut linked_sessions, &sp.session_id, 10);
            source_count += sp.message_count;
            for f in &sp.extracted_files {
                push_unique_bounded(&mut recent_files, f, 10);
            }
            for m in &sp.messages {
                if looks_like_fact_sentence(&m.display_text) {
                    push_unique_bounded(
                        &mut key_facts,
                        &format!("{}: {}", m.sender_name, truncate_chars(&m.display_text, 84)),
                        8,
                    );
                }
            }
        }
        for todo in &todos {
            if !todo.completed && linked_sessions.iter().any(|sid| sid == &todo.session_id) {
                push_unique_bounded(&mut commitments, &todo.title, 8);
            }
        }
        for task in &tasks {
            if linked_sessions.iter().any(|sid| sid == &task.source_session_id)
                && task.status != "dismissed"
            {
                push_unique_bounded(
                    &mut commitments,
                    &format!("[分身任务·{}] {}", task.status, task.title),
                    8,
                );
            }
        }
        let ws = linked_sessions
            .iter()
            .find_map(|sid| find_binding_for_session(sid, &ch.display_name))
            .map(|b| b.workspace_path.to_string_lossy().to_string());

        let subtitle = match &ch.primary_domain {
            Some(dom) if !dom.is_empty() => format!("{} · {}", ch.circle.display_label(), dom),
            _ => ch.circle.display_label().to_string(),
        };
        let circle = if ch.kind == ChannelKind::FamilyPrivate {
            CircleTier::FamilyInner
        } else {
            ch.circle
        };
        let summary = if !ch.summary_snapshot.trim().is_empty() {
            truncate_chars(&ch.summary_snapshot, 120)
        } else if !key_facts.is_empty() {
            format!("围绕「{}」累计 {} 条记录：{}", ch.display_name, source_count, key_facts[0])
        } else {
            format!("「{}」跨会话事项档案（已汇聚 {} 个话轮）。", ch.display_name, spans.len())
        };
        let mid = slug_hash("mem-matter", &ch.channel_id);
        seen_matters.insert(mid.clone());
        let profile = MemoryProfile {
            memory_id: mid,
            kind: MemoryEntityKind::Matter,
            title: ch.display_name.clone(),
            subtitle,
            circle,
            summary,
            key_facts,
            commitments,
            preferences: Vec::new(),
            linked_session_ids: linked_sessions,
            linked_channel_id: Some(ch.channel_id.clone()),
            workspace_path: ws,
            recent_files,
            pinned: ch.pinned,
            manual_notes: String::new(),
            source_count: source_count.max(1),
            updated_ts: now_ts,
        };
        store.upsert_memory_profile(&profile, true)?;
        written += 1;
    }

    // 2b. 从粘贴深析台账补充独立事项档案
    for e in &entries {
        let title = if e.chat.trim().is_empty() {
            truncate_chars(&e.summary, 28)
        } else {
            e.chat.trim().to_string()
        };
        if title.is_empty() {
            continue;
        }
        let mid = slug_hash("mem-matter-entry", &title);
        if seen_matters.contains(&mid) {
            continue;
        }
        seen_matters.insert(mid.clone());

        let mut facts = Vec::new();
        for f in &e.deep.facts {
            push_unique_bounded(&mut facts, f, 8);
        }
        for d in &e.deep.decisions {
            push_unique_bounded(&mut facts, &format!("定版：{}（{}）", d.decision, d.reason), 8);
        }
        let mut commitments = Vec::new();
        for t in &e.todos {
            push_unique_bounded(&mut commitments, &format!("{}（{}）", t.task, t.due), 8);
        }
        let is_family = sessions.iter().any(|s| {
            s.circle == CircleTier::FamilyInner
                && !s.title.is_empty()
                && (e.chat.contains(&s.title) || s.title.contains(&e.chat))
        });
        let profile = MemoryProfile {
            memory_id: mid,
            kind: MemoryEntityKind::Matter,
            title,
            subtitle: "深析定版事项".to_string(),
            circle: if is_family {
                CircleTier::FamilyInner
            } else {
                CircleTier::CustomerDelivery
            },
            summary: truncate_chars(&e.summary, 140),
            key_facts: facts,
            commitments,
            preferences: e.deep.risks.iter().take(4).cloned().collect(),
            linked_session_ids: Vec::new(),
            linked_channel_id: None,
            workspace_path: None,
            recent_files: Vec::new(),
            pinned: false,
            manual_notes: String::new(),
            source_count: 1,
            updated_ts: now_ts,
        };
        store.upsert_memory_profile(&profile, true)?;
        written += 1;
    }

    Ok(written)
}

/// 为当前智能体轮次/后台任务召回相关长期记忆。
/// 隐私硬闸：非 `FamilyInner` 会话绝对过滤掉全部 `FamilyInner` 记忆档案，防止家人私密串入工作提示词。
pub fn recall_memories_for_agent(
    store: &HybridStore,
    session_id: &str,
    channel_id: &str,
    query: &str,
    limit: usize,
) -> Result<Vec<MemoryProfile>> {
    let is_family_context = if !session_id.trim().is_empty() {
        store
            .get_session(session_id)?
            .map(|s| s.circle == CircleTier::FamilyInner)
            .unwrap_or(false)
    } else if !channel_id.trim().is_empty() {
        channel_id == "ch-family-private"
    } else {
        false
    };

    let all = store.list_memory_profiles(None, "", is_family_context, 120)?;
    let q_lower = query.trim().to_lowercase();
    let q_terms: Vec<&str> = q_lower
        .split(|c: char| c.is_whitespace() || matches!(c, '，' | '。' | '、' | ',' | '.' | '？' | '?'))
        .filter(|t| t.chars().count() >= 2)
        .collect();

    let mut scored: Vec<(i32, MemoryProfile)> = Vec::new();
    for prof in all {
        if !is_family_context && prof.circle == CircleTier::FamilyInner {
            continue;
        }
        let mut score = 0i32;
        if !session_id.is_empty() && prof.linked_session_ids.iter().any(|s| s == session_id) {
            score += 100;
        }
        if !channel_id.is_empty() && prof.linked_channel_id.as_deref() == Some(channel_id) {
            score += 90;
        }
        if prof.pinned {
            score += 20;
        }
        if !q_lower.is_empty() {
            let hay = format!(
                "{} {} {} {} {} {}",
                prof.title,
                prof.subtitle,
                prof.summary,
                prof.manual_notes,
                prof.key_facts.join(" "),
                prof.commitments.join(" ")
            )
            .to_lowercase();
            if hay.contains(&q_lower) {
                score += 60;
            }
            for term in &q_terms {
                if hay.contains(term) {
                    score += 18;
                }
            }
        }
        if score > 0 {
            scored.push((score, prof));
        }
    }

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.updated_ts.cmp(&a.1.updated_ts)));
    Ok(scored
        .into_iter()
        .take(limit.clamp(1, 8))
        .map(|(_, p)| p)
        .collect())
}

/// 将召回的长期记忆格式化为可安全注入智能体提示词的只读背景段落（内置敏感信息脱敏）。
pub fn format_memories_for_prompt(profiles: &[MemoryProfile]) -> String {
    if profiles.is_empty() {
        return String::new();
    }
    let mut out = String::from("\n## 长期记忆档案（人物与事项·只读背景）\n");
    for p in profiles {
        let kind_label = match p.kind {
            MemoryEntityKind::Person => "人物",
            MemoryEntityKind::Matter => "事项",
        };
        out.push_str(&format!(
            "- [{}] {}（{}）: {}\n",
            kind_label,
            p.title,
            p.subtitle,
            redact_sensitive_for_llm(&p.summary)
        ));
        if !p.manual_notes.trim().is_empty() {
            out.push_str(&format!(
                "  · 人工备注（高优遵循）：{}\n",
                redact_sensitive_for_llm(&p.manual_notes)
            ));
        }
        if !p.key_facts.is_empty() {
            let joined = p.key_facts.iter().take(4).cloned().collect::<Vec<_>>().join("；");
            out.push_str(&format!("  · 关键定版事实：{}\n", redact_sensitive_for_llm(&joined)));
        }
        if !p.commitments.is_empty() {
            let joined = p.commitments.iter().take(4).cloned().collect::<Vec<_>>().join("；");
            out.push_str(&format!("  · 未完承诺与节点：{}\n", redact_sensitive_for_llm(&joined)));
        }
        if !p.preferences.is_empty() {
            let joined = p.preferences.iter().take(3).cloned().collect::<Vec<_>>().join("；");
            out.push_str(&format!("  · 偏好与风险提示：{}\n", redact_sensitive_for_llm(&joined)));
        }
        if let Some(ws) = p.workspace_path.as_deref().filter(|s| !s.trim().is_empty()) {
            out.push_str(&format!("  · 关联工作区：{}\n", ws));
        }
    }
    out
}

/// 把一条粘贴深析台账沉淀为长期事项记忆档案。
pub fn promote_analysis_entry_to_memory(store: &HybridStore, entry_id: i64, now_ts: i64) -> Result<MemoryProfile> {
    let entries = store.list_analysis_entries("", 200)?;
    let entry = entries
        .into_iter()
        .find(|e| e.id == entry_id)
        .ok_or_else(|| crate::error::WeSlackError::InvalidInput(format!("未找到深析台账 #{}", entry_id)))?;

    let title = if entry.chat.trim().is_empty() {
        truncate_chars(&entry.summary, 28)
    } else {
        entry.chat.trim().to_string()
    };
    let mut facts = entry.deep.facts.clone();
    for d in &entry.deep.decisions {
        push_unique_bounded(&mut facts, &format!("拍板：{}（{}）", d.decision, d.reason), 10);
    }
    let commitments: Vec<String> = entry
        .todos
        .iter()
        .map(|t| format!("{}（{} · {}）", t.task, t.who, t.due))
        .collect();
    let sessions = store.list_sessions()?;
    let is_family = sessions.iter().any(|s| {
        s.circle == CircleTier::FamilyInner
            && !s.title.is_empty()
            && (entry.chat.contains(&s.title) || s.title.contains(&entry.chat))
    });

    let profile = MemoryProfile {
        memory_id: slug_hash("mem-matter-entry", &title),
        kind: MemoryEntityKind::Matter,
        title,
        subtitle: "深析沉淀事项".to_string(),
        circle: if is_family {
            CircleTier::FamilyInner
        } else {
            CircleTier::CustomerDelivery
        },
        summary: truncate_chars(&entry.summary, 160),
        key_facts: facts,
        commitments,
        preferences: entry.deep.risks,
        linked_session_ids: Vec::new(),
        linked_channel_id: None,
        workspace_path: None,
        recent_files: Vec::new(),
        pinned: true,
        manual_notes: String::new(),
        source_count: 1,
        updated_ts: now_ts,
    };
    store.upsert_memory_profile(&profile, true)
}
