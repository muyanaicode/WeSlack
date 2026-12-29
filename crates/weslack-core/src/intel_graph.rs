//! 个人知识图谱（Real-Data Personal Knowledge Graph with Structural Privacy Walls）。
//!
//! - 严格从真实 SQLite 实体（`memory_profiles` / 白名单 `sessions` / `virtual_channels` /
//!   `analysis_entries` / `material_assets` / 可选 `commitments`）增量 upsert 与 prune；
//! - 零装饰性/合成边，每条边携带 `evidence_ref` 与 `evidence_text`；
//! - 每条节点与边均落盘 `circle` 与 `audience_scope`（取两端最严格可见性：
//!   `FamilyInner` > `PersonalOneToOne` > `ChannelOrGroup` > `WorkspaceShared`）。

use crate::error::Result;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

pub const SCOPE_FAMILY_INNER: &str = "family_inner";
pub const SCOPE_PERSONAL_DM: &str = "personal_one_to_one";
pub const SCOPE_CHANNEL_OR_GROUP: &str = "channel_or_group";
pub const SCOPE_WORKSPACE_SHARED: &str = "workspace_shared";

const CIRCLE_FAMILY_INNER: &str = "family_inner";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphNodeDto {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub summary: String,
    pub circle: String,
    pub audience_scope: String,
    pub ref_table: String,
    pub ref_id: String,
    pub degree: usize,
    pub meta_json: String,
    pub updated_ts: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphEdgeDto {
    pub id: String,
    pub src: String,
    pub dst: String,
    pub rel: String,
    pub rel_label: String,
    pub weight: f64,
    pub circle: String,
    pub audience_scope: String,
    pub evidence_ref: String,
    pub evidence_text: String,
    pub updated_ts: i64,
    #[serde(default)]
    pub valid_at_ts: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invalid_at_ts: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphNeighborhood {
    pub nodes: Vec<GraphNodeDto>,
    pub edges: Vec<GraphEdgeDto>,
    pub seed_node_ids: Vec<String>,
    pub hops: u8,
    pub truncated: bool,
}

/// 关系代码中文显示标签。
pub fn rel_label_zh(rel: &str) -> &'static str {
    match rel {
        "linked_session" => "关联会话",
        "linked_channel" => "归属频道",
        "bound_workspace" => "绑定工作区",
        "references_file" => "提及文件",
        "analyzed_from" => "深析来源",
        "matched_material" => "匹配资料",
        "commitment_in" => "承诺来源",
        _ => "关联",
    }
}

fn scope_rank(circle: &str, scope: &str) -> u8 {
    if circle == CIRCLE_FAMILY_INNER || scope == SCOPE_FAMILY_INNER {
        return 0;
    }
    match scope {
        SCOPE_PERSONAL_DM => 1,
        SCOPE_CHANNEL_OR_GROUP => 2,
        SCOPE_WORKSPACE_SHARED => 3,
        _ => 2,
    }
}

fn combine_visibility(c1: &str, s1: &str, c2: &str, s2: &str) -> (String, String) {
    let r1 = scope_rank(c1, s1);
    let r2 = scope_rank(c2, s2);
    if r1 == 0 || r2 == 0 {
        return (CIRCLE_FAMILY_INNER.to_string(), SCOPE_FAMILY_INNER.to_string());
    }
    if r1 <= r2 {
        (c1.to_string(), s1.to_string())
    } else {
        (c2.to_string(), s2.to_string())
    }
}

fn short_hash(seed: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(seed.trim().to_lowercase().as_bytes());
    let d = hasher.finalize();
    format!(
        "{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        d[0], d[1], d[2], d[3], d[4], d[5]
    )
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

fn table_exists(conn: &Connection, table: &str) -> Result<bool> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(1) FROM sqlite_master WHERE type = 'table' AND name = ?1",
        params![table],
        |r| r.get(0),
    )?;
    Ok(count > 0)
}

fn table_columns(conn: &Connection, table: &str) -> Result<HashSet<String>> {
    let mut cols = HashSet::new();
    let sql = format!("PRAGMA table_info(\"{}\")", table.replace('"', ""));
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
    for row in rows {
        cols.insert(row?);
    }
    Ok(cols)
}

fn escape_like(raw: &str) -> String {
    raw.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// 初始化知识图谱表结构与双端隐私检索索引。
pub fn init_graph_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS kg_nodes (
            id TEXT PRIMARY KEY,
            kind TEXT NOT NULL,
            label TEXT NOT NULL,
            summary TEXT NOT NULL DEFAULT '',
            circle TEXT NOT NULL DEFAULT 'customer_delivery',
            audience_scope TEXT NOT NULL DEFAULT 'channel_or_group',
            ref_table TEXT NOT NULL DEFAULT '',
            ref_id TEXT NOT NULL DEFAULT '',
            meta_json TEXT NOT NULL DEFAULT '{}',
            updated_ts INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS kg_edges (
            id TEXT PRIMARY KEY,
            src TEXT NOT NULL,
            dst TEXT NOT NULL,
            rel TEXT NOT NULL,
            weight REAL NOT NULL DEFAULT 1.0,
            circle TEXT NOT NULL DEFAULT 'customer_delivery',
            audience_scope TEXT NOT NULL DEFAULT 'channel_or_group',
            evidence_ref TEXT NOT NULL DEFAULT '',
            evidence_text TEXT NOT NULL DEFAULT '',
            updated_ts INTEGER NOT NULL DEFAULT 0,
            valid_at_ts INTEGER NOT NULL DEFAULT 0,
            invalid_at_ts INTEGER
        );
        CREATE INDEX IF NOT EXISTS idx_kg_edges_src ON kg_edges(src, circle);
        CREATE INDEX IF NOT EXISTS idx_kg_edges_dst ON kg_edges(dst, circle);
        CREATE INDEX IF NOT EXISTS idx_kg_nodes_circle ON kg_nodes(circle, kind);",
    )?;
    // 幂等双时态列迁移（兼容既有旧库）
    let edge_cols = table_columns(conn, "kg_edges")?;
    if !edge_cols.contains("valid_at_ts") {
        conn.execute(
            "ALTER TABLE kg_edges ADD COLUMN valid_at_ts INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    if !edge_cols.contains("invalid_at_ts") {
        conn.execute("ALTER TABLE kg_edges ADD COLUMN invalid_at_ts INTEGER", [])?;
    }
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_kg_edges_bitemporal ON kg_edges(invalid_at_ts, valid_at_ts)",
        [],
    )?;
    Ok(())
}

#[derive(Clone)]
struct PendingNode {
    id: String,
    kind: String,
    label: String,
    summary: String,
    circle: String,
    audience_scope: String,
    ref_table: String,
    ref_id: String,
    meta_json: String,
    updated_ts: i64,
}

#[derive(Clone)]
struct PendingEdge {
    id: String,
    src: String,
    dst: String,
    rel: String,
    weight: f64,
    evidence_ref: String,
    evidence_text: String,
    updated_ts: i64,
}

fn upsert_pending_node(nodes: &mut BTreeMap<String, PendingNode>, candidate: PendingNode) {
    if let Some(existing) = nodes.get_mut(&candidate.id) {
        let (circle, scope) = combine_visibility(
            &existing.circle,
            &existing.audience_scope,
            &candidate.circle,
            &candidate.audience_scope,
        );
        existing.circle = circle;
        existing.audience_scope = scope;
        if existing.summary.is_empty() && !candidate.summary.is_empty() {
            existing.summary = candidate.summary;
        }
        if candidate.updated_ts > existing.updated_ts {
            existing.updated_ts = candidate.updated_ts;
        }
    } else {
        nodes.insert(candidate.id.clone(), candidate);
    }
}

/// 单事务增量同步真实数据知识图谱（仅采纳白名单会话与真实库内关联，零合成边），返回 `(nodes, edges)` 数量。
pub fn sync_knowledge_graph(conn: &Connection, now_ts: i64) -> Result<(usize, usize)> {
    init_graph_schema(conn)?;

    let mut nodes: BTreeMap<String, PendingNode> = BTreeMap::new();
    let mut edges: BTreeMap<String, PendingEdge> = BTreeMap::new();
    let mut session_meta: HashMap<String, (String, String, bool)> = HashMap::new(); // sid -> (title, circle, is_group)
    let mut family_session_titles: Vec<String> = Vec::new();
    let mut title_to_sessions: HashMap<String, Vec<String>> = HashMap::new();

    // 1. 白名单会话
    if table_exists(conn, "sessions")? {
        let mut stmt = conn.prepare(
            "SELECT session_id, title, is_group, circle, last_message_preview, last_active_ts
             FROM sessions
             WHERE whitelisted = 1 AND blacklisted = 0",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)? != 0,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)?,
            ))
        })?;
        for row in rows {
            let (sid, title, is_group, circle, preview, active_ts) = row?;
            let scope = if circle == CIRCLE_FAMILY_INNER {
                SCOPE_FAMILY_INNER
            } else if is_group {
                SCOPE_CHANNEL_OR_GROUP
            } else {
                SCOPE_PERSONAL_DM
            };
            let norm_title = title.trim().to_lowercase();
            if circle == CIRCLE_FAMILY_INNER && !title.trim().is_empty() {
                family_session_titles.push(title.trim().to_string());
            }
            if norm_title.chars().count() >= 2 {
                title_to_sessions.entry(norm_title).or_default().push(sid.clone());
            }
            session_meta.insert(sid.clone(), (title.clone(), circle.clone(), is_group));
            let node_id = format!("session:{sid}");
            upsert_pending_node(
                &mut nodes,
                PendingNode {
                    id: node_id,
                    kind: "session".to_string(),
                    label: if title.trim().is_empty() { sid.clone() } else { title },
                    summary: truncate_chars(&preview, 120),
                    circle,
                    audience_scope: scope.to_string(),
                    ref_table: "sessions".to_string(),
                    ref_id: sid,
                    meta_json: serde_json::json!({ "is_group": is_group }).to_string(),
                    updated_ts: if active_ts > 0 { active_ts } else { now_ts },
                },
            );
        }
    }

    // 2. 未归档虚拟频道
    let mut channel_titles: HashMap<String, String> = HashMap::new();
    if table_exists(conn, "virtual_channels")? {
        let mut stmt = conn.prepare(
            "SELECT channel_id, display_name, kind, circle, summary_snapshot, updated_at
             FROM virtual_channels
             WHERE archived = 0",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)?,
            ))
        })?;
        for row in rows {
            let (cid, name, kind, circle, summary, updated_ts) = row?;
            let (eff_circle, eff_scope) = if circle == CIRCLE_FAMILY_INNER || kind == "family_private" {
                (CIRCLE_FAMILY_INNER.to_string(), SCOPE_FAMILY_INNER.to_string())
            } else {
                (circle, SCOPE_CHANNEL_OR_GROUP.to_string())
            };
            channel_titles.insert(cid.clone(), name.clone());
            upsert_pending_node(
                &mut nodes,
                PendingNode {
                    id: format!("channel:{cid}"),
                    kind: "channel".to_string(),
                    label: name,
                    summary: truncate_chars(&summary, 140),
                    circle: eff_circle,
                    audience_scope: eff_scope,
                    ref_table: "virtual_channels".to_string(),
                    ref_id: cid,
                    meta_json: serde_json::json!({ "channel_kind": kind }).to_string(),
                    updated_ts: if updated_ts > 0 { updated_ts } else { now_ts },
                },
            );
        }
    }

    // 3. 长期记忆档案（人物与事项）+ 真实关联边
    if table_exists(conn, "memory_profiles")? {
        let mut stmt = conn.prepare(
            "SELECT memory_id, kind, title, subtitle, circle, summary,
                    linked_session_ids_json, linked_channel_id, workspace_path,
                    recent_files_json, updated_ts
             FROM memory_profiles",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, Option<String>>(7)?,
                r.get::<_, Option<String>>(8)?,
                r.get::<_, String>(9)?,
                r.get::<_, i64>(10)?,
            ))
        })?;
        for row in rows {
            let (
                mid,
                kind,
                title,
                subtitle,
                circle,
                summary,
                linked_sessions_json,
                linked_channel_id,
                workspace_path,
                recent_files_json,
                updated_ts,
            ) = row?;
            let linked_sessions: Vec<String> =
                serde_json::from_str(&linked_sessions_json).unwrap_or_default();
            let recent_files: Vec<String> =
                serde_json::from_str(&recent_files_json).unwrap_or_default();

            let mut eff_circle = circle.clone();
            let mut saw_any_session = false;
            let mut all_dm = true;
            for sid in &linked_sessions {
                if let Some((_, scircle, is_group)) = session_meta.get(sid) {
                    saw_any_session = true;
                    if scircle == CIRCLE_FAMILY_INNER {
                        eff_circle = CIRCLE_FAMILY_INNER.to_string();
                    }
                    if *is_group {
                        all_dm = false;
                    }
                }
            }
            let ws_clean = workspace_path.as_deref().map(str::trim).unwrap_or("");
            let ch_clean = linked_channel_id.as_deref().map(str::trim).unwrap_or("");
            let eff_scope = if eff_circle == CIRCLE_FAMILY_INNER {
                SCOPE_FAMILY_INNER
            } else if !ws_clean.is_empty() {
                SCOPE_WORKSPACE_SHARED
            } else if !ch_clean.is_empty() {
                SCOPE_CHANNEL_OR_GROUP
            } else if saw_any_session && all_dm {
                SCOPE_PERSONAL_DM
            } else {
                SCOPE_CHANNEL_OR_GROUP
            };

            let mem_node_id = format!("memory:{mid}");
            let ts = if updated_ts > 0 { updated_ts } else { now_ts };
            upsert_pending_node(
                &mut nodes,
                PendingNode {
                    id: mem_node_id.clone(),
                    kind: if kind == "matter" { "matter".to_string() } else { "person".to_string() },
                    label: title.clone(),
                    summary: truncate_chars(&summary, 160),
                    circle: eff_circle.clone(),
                    audience_scope: eff_scope.to_string(),
                    ref_table: "memory_profiles".to_string(),
                    ref_id: mid.clone(),
                    meta_json: serde_json::json!({ "subtitle": subtitle }).to_string(),
                    updated_ts: ts,
                },
            );

            for sid in &linked_sessions {
                let target_id = format!("session:{sid}");
                if let Some((stitle, _, _)) = session_meta.get(sid) {
                    let eid = format!("edge:{}", short_hash(&format!("{mem_node_id}|linked_session|{target_id}")));
                    edges.insert(
                        eid.clone(),
                        PendingEdge {
                            id: eid,
                            src: mem_node_id.clone(),
                            dst: target_id,
                            rel: "linked_session".to_string(),
                            weight: 1.0,
                            evidence_ref: format!("memory_profiles:{mid}"),
                            evidence_text: format!("关联会话：{}", truncate_chars(stitle, 48)),
                            updated_ts: ts,
                        },
                    );
                }
            }

            if !ch_clean.is_empty() {
                let target_id = format!("channel:{ch_clean}");
                if let Some(cname) = channel_titles.get(ch_clean) {
                    let eid = format!("edge:{}", short_hash(&format!("{mem_node_id}|linked_channel|{target_id}")));
                    edges.insert(
                        eid.clone(),
                        PendingEdge {
                            id: eid,
                            src: mem_node_id.clone(),
                            dst: target_id,
                            rel: "linked_channel".to_string(),
                            weight: 1.0,
                            evidence_ref: format!("memory_profiles:{mid}"),
                            evidence_text: format!("归属频道：{}", truncate_chars(cname, 48)),
                            updated_ts: ts,
                        },
                    );
                }
            }

            if !ws_clean.is_empty() {
                let ws_id = format!("workspace:{}", short_hash(ws_clean));
                let ws_label = std::path::Path::new(ws_clean)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(ws_clean);
                let (ws_circle, ws_scope) = if eff_circle == CIRCLE_FAMILY_INNER {
                    (CIRCLE_FAMILY_INNER.to_string(), SCOPE_FAMILY_INNER.to_string())
                } else {
                    (eff_circle.clone(), SCOPE_WORKSPACE_SHARED.to_string())
                };
                upsert_pending_node(
                    &mut nodes,
                    PendingNode {
                        id: ws_id.clone(),
                        kind: "workspace".to_string(),
                        label: ws_label.to_string(),
                        summary: truncate_chars(ws_clean, 140),
                        circle: ws_circle,
                        audience_scope: ws_scope,
                        ref_table: "memory_profiles".to_string(),
                        ref_id: mid.clone(),
                        meta_json: serde_json::json!({ "path": ws_clean }).to_string(),
                        updated_ts: ts,
                    },
                );
                let eid = format!("edge:{}", short_hash(&format!("{mem_node_id}|bound_workspace|{ws_id}")));
                edges.insert(
                    eid.clone(),
                    PendingEdge {
                        id: eid,
                        src: mem_node_id.clone(),
                        dst: ws_id,
                        rel: "bound_workspace".to_string(),
                        weight: 1.0,
                        evidence_ref: format!("memory_profiles:{mid}"),
                        evidence_text: format!("绑定工作区：{}", truncate_chars(ws_label, 48)),
                        updated_ts: ts,
                    },
                );
            }

            for file_name in &recent_files {
                let clean = file_name.trim();
                if clean.is_empty() {
                    continue;
                }
                let fid = format!("file:{}", short_hash(clean));
                upsert_pending_node(
                    &mut nodes,
                    PendingNode {
                        id: fid.clone(),
                        kind: "file".to_string(),
                        label: truncate_chars(clean, 80),
                        summary: String::new(),
                        circle: eff_circle.clone(),
                        audience_scope: eff_scope.to_string(),
                        ref_table: "memory_profiles".to_string(),
                        ref_id: mid.clone(),
                        meta_json: "{}".to_string(),
                        updated_ts: ts,
                    },
                );
                let eid = format!("edge:{}", short_hash(&format!("{mem_node_id}|references_file|{fid}")));
                edges.insert(
                    eid.clone(),
                    PendingEdge {
                        id: eid,
                        src: mem_node_id.clone(),
                        dst: fid,
                        rel: "references_file".to_string(),
                        weight: 0.8,
                        evidence_ref: format!("memory_profiles:{mid}"),
                        evidence_text: format!("{} 提及文件：{}", truncate_chars(&title, 24), truncate_chars(clean, 48)),
                        updated_ts: ts,
                    },
                );
            }
        }
    }

    // 4. 粘贴深析台账
    if table_exists(conn, "analysis_entries")? {
        let mut stmt = conn.prepare(
            "SELECT id, chat, summary
             FROM analysis_entries
             ORDER BY id DESC
             LIMIT 300",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        for row in rows {
            let (entry_id, chat, summary) = row?;
            let is_family = !chat.trim().is_empty()
                && family_session_titles
                    .iter()
                    .any(|ft| chat.contains(ft) || ft.contains(chat.trim()));
            let (circle, scope) = if is_family {
                (CIRCLE_FAMILY_INNER.to_string(), SCOPE_FAMILY_INNER.to_string())
            } else {
                ("customer_delivery".to_string(), SCOPE_CHANNEL_OR_GROUP.to_string())
            };
            let label = if !chat.trim().is_empty() {
                truncate_chars(&chat, 48)
            } else {
                truncate_chars(&summary, 36)
            };
            let eid_node = format!("analysis:{entry_id}");
            upsert_pending_node(
                &mut nodes,
                PendingNode {
                    id: eid_node.clone(),
                    kind: "analysis".to_string(),
                    label,
                    summary: truncate_chars(&summary, 140),
                    circle,
                    audience_scope: scope,
                    ref_table: "analysis_entries".to_string(),
                    ref_id: entry_id.to_string(),
                    meta_json: "{}".to_string(),
                    updated_ts: now_ts,
                },
            );
            let norm_chat = chat.trim().to_lowercase();
            if let Some(matched_sids) = title_to_sessions.get(&norm_chat) {
                if matched_sids.len() == 1 {
                    let sid = &matched_sids[0];
                    let target_id = format!("session:{sid}");
                    let edge_id = format!("edge:{}", short_hash(&format!("{eid_node}|analyzed_from|{target_id}")));
                    edges.insert(
                        edge_id.clone(),
                        PendingEdge {
                            id: edge_id,
                            src: eid_node,
                            dst: target_id,
                            rel: "analyzed_from".to_string(),
                            weight: 0.9,
                            evidence_ref: format!("analysis_entries:{entry_id}"),
                            evidence_text: format!("深析来源：{}", truncate_chars(&chat, 48)),
                            updated_ts: now_ts,
                        },
                    );
                }
            }
        }
    }

    // 5. 资料资产（table name: material_assets）+ 真实 proactive_items 引用边
    let mut material_ids: HashSet<String> = HashSet::new();
    if table_exists(conn, "material_assets")? {
        let mut stmt = conn.prepare(
            "SELECT asset_id, title, kind, tags, updated_at
             FROM material_assets
             LIMIT 300",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
            ))
        })?;
        for row in rows {
            let (aid, title, kind, tags, updated_at) = row?;
            material_ids.insert(aid.clone());
            upsert_pending_node(
                &mut nodes,
                PendingNode {
                    id: format!("material:{aid}"),
                    kind: "material".to_string(),
                    label: truncate_chars(&title, 64),
                    summary: truncate_chars(&tags, 100),
                    circle: "customer_delivery".to_string(),
                    audience_scope: SCOPE_WORKSPACE_SHARED.to_string(),
                    ref_table: "material_assets".to_string(),
                    ref_id: aid,
                    meta_json: serde_json::json!({ "material_kind": kind }).to_string(),
                    updated_ts: if updated_at > 0 { updated_at } else { now_ts },
                },
            );
        }
    }
    if !material_ids.is_empty() && table_exists(conn, "proactive_items")? {
        let mut stmt = conn.prepare(
            "SELECT item_id, session_id, title, matched_asset_ids_json, updated_at_ts
             FROM proactive_items
             WHERE matched_asset_ids_json != '[]'",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
            ))
        })?;
        for row in rows {
            let (item_id, sid, ptitle, asset_json, updated_ts) = row?;
            if !session_meta.contains_key(&sid) {
                continue;
            }
            let asset_ids: Vec<String> = serde_json::from_str(&asset_json).unwrap_or_default();
            for aid in asset_ids {
                if !material_ids.contains(&aid) {
                    continue;
                }
                let src = format!("session:{sid}");
                let dst = format!("material:{aid}");
                let eid = format!("edge:{}", short_hash(&format!("{src}|matched_material|{dst}")));
                edges.insert(
                    eid.clone(),
                    PendingEdge {
                        id: eid,
                        src,
                        dst,
                        rel: "matched_material".to_string(),
                        weight: 0.75,
                        evidence_ref: format!("proactive_items:{item_id}"),
                        evidence_text: format!("主动事项匹配资料：{}", truncate_chars(&ptitle, 48)),
                        updated_ts: if updated_ts > 0 { updated_ts } else { now_ts },
                    },
                );
            }
        }
    }

    // 6. 可选 commitments 表（优先兼容 ops_engine 的 text/scope_kind/scope_id/waiting_on/updated_at_ts 列）
    if table_exists(conn, "commitments")? {
        let cols = table_columns(conn, "commitments")?;
        let id_col = if cols.contains("commitment_id") {
            Some("commitment_id")
        } else if cols.contains("id") {
            Some("id")
        } else {
            None
        };
        if let Some(id_col) = id_col {
            let title_col = if cols.contains("text") {
                "text"
            } else if cols.contains("title") {
                "title"
            } else if cols.contains("summary") {
                "summary"
            } else if cols.contains("content") {
                "content"
            } else {
                id_col
            };
            let sess_expr = if cols.contains("session_id") {
                "COALESCE(session_id, '')"
            } else if cols.contains("scope_kind") && cols.contains("scope_id") {
                "CASE WHEN scope_kind = 'session' THEN COALESCE(scope_id, '') ELSE '' END"
            } else {
                "''"
            };
            let chan_expr = if cols.contains("scope_kind") && cols.contains("scope_id") {
                "CASE WHEN scope_kind = 'channel' THEN COALESCE(scope_id, '') ELSE '' END"
            } else {
                "''"
            };
            let circle_expr = if cols.contains("circle") {
                "COALESCE(circle, 'customer_delivery')"
            } else {
                "'customer_delivery'"
            };
            let status_expr = if cols.contains("status") {
                "COALESCE(status, 'active')"
            } else {
                "'active'"
            };
            let waiting_expr = if cols.contains("waiting_on") {
                "COALESCE(waiting_on, 'owner')"
            } else {
                "'owner'"
            };
            let ts_expr = if cols.contains("updated_at_ts") {
                "COALESCE(updated_at_ts, 0)"
            } else if cols.contains("updated_ts") {
                "COALESCE(updated_ts, 0)"
            } else if cols.contains("created_ts") {
                "COALESCE(created_ts, 0)"
            } else if cols.contains("created_at_ts") {
                "COALESCE(created_at_ts, 0)"
            } else {
                "0"
            };
            let due_expr = if cols.contains("due_at_ts") {
                "due_at_ts"
            } else {
                "NULL"
            };
            let sql = format!(
                "SELECT CAST({id_col} AS TEXT), CAST({title_col} AS TEXT), {sess_expr}, {chan_expr}, {circle_expr}, {status_expr}, {waiting_expr}, {ts_expr}, {due_expr}
                 FROM commitments
                 ORDER BY {ts_expr} DESC
                 LIMIT 500"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, i64>(7)?,
                    r.get::<_, Option<i64>>(8)?,
                ))
            })?;
            for row in rows {
                let (cid, ctitle, sid, chid, circle, status, waiting_on, ts, due_at_ts) = row?;
                let session_info = if !sid.is_empty() {
                    session_meta.get(&sid)
                } else {
                    None
                };
                if !sid.is_empty() && session_info.is_none() {
                    continue;
                }
                let (eff_circle, eff_scope) = if let Some((_, scircle, is_group)) = session_info {
                    let sscope = if scircle == CIRCLE_FAMILY_INNER {
                        SCOPE_FAMILY_INNER
                    } else if *is_group {
                        SCOPE_CHANNEL_OR_GROUP
                    } else {
                        SCOPE_PERSONAL_DM
                    };
                    combine_visibility(&circle, SCOPE_CHANNEL_OR_GROUP, scircle, sscope)
                } else if circle == CIRCLE_FAMILY_INNER {
                    (CIRCLE_FAMILY_INNER.to_string(), SCOPE_FAMILY_INNER.to_string())
                } else {
                    (circle, SCOPE_CHANNEL_OR_GROUP.to_string())
                };
                let wait_zh = match waiting_on.as_str() {
                    "counterparty" => "等对方",
                    "external" => "等外部",
                    _ => "我答应",
                };
                let cnode_id = format!("commitment:{cid}");
                upsert_pending_node(
                    &mut nodes,
                    PendingNode {
                        id: cnode_id.clone(),
                        kind: "commitment".to_string(),
                        label: truncate_chars(&ctitle, 64),
                        summary: format!("{wait_zh} · 状态：{status}"),
                        circle: eff_circle,
                        audience_scope: eff_scope,
                        ref_table: "commitments".to_string(),
                        ref_id: cid.clone(),
                        meta_json: serde_json::json!({
                            "status": status,
                            "waiting_on": waiting_on,
                            "due_at_ts": due_at_ts
                        })
                        .to_string(),
                        updated_ts: if ts > 0 { ts } else { now_ts },
                    },
                );
                if !sid.is_empty() {
                    let dst = format!("session:{sid}");
                    let eid = format!("edge:{}", short_hash(&format!("{cnode_id}|commitment_in|{dst}")));
                    edges.insert(
                        eid.clone(),
                        PendingEdge {
                            id: eid,
                            src: cnode_id.clone(),
                            dst,
                            rel: "commitment_in".to_string(),
                            weight: 1.0,
                            evidence_ref: format!("commitments:{cid}"),
                            evidence_text: format!("承诺来源（{wait_zh}）：{}", truncate_chars(&ctitle, 48)),
                            updated_ts: if ts > 0 { ts } else { now_ts },
                        },
                    );
                } else if !chid.is_empty() && channel_titles.contains_key(&chid) {
                    let dst = format!("channel:{chid}");
                    let eid = format!("edge:{}", short_hash(&format!("{cnode_id}|commitment_in|{dst}")));
                    edges.insert(
                        eid.clone(),
                        PendingEdge {
                            id: eid,
                            src: cnode_id,
                            dst,
                            rel: "commitment_in".to_string(),
                            weight: 1.0,
                            evidence_ref: format!("commitments:{cid}"),
                            evidence_text: format!("频道约定（{wait_zh}）：{}", truncate_chars(&ctitle, 48)),
                            updated_ts: if ts > 0 { ts } else { now_ts },
                        },
                    );
                }
            }
        }
    }

    // 7. 单事务增量 upsert + prune（每条边严格继承两端最严格可见性）
    let tx = conn.unchecked_transaction()?;

    let existing_node_ids: Vec<String> = {
        let mut stmt = tx.prepare("SELECT id FROM kg_nodes")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        out
    };
    let existing_edge_ids: Vec<String> = {
        let mut stmt = tx.prepare("SELECT id FROM kg_edges")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        out
    };

    {
        let mut upsert_node = tx.prepare(
            "INSERT INTO kg_nodes(id, kind, label, summary, circle, audience_scope, ref_table, ref_id, meta_json, updated_ts)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(id) DO UPDATE SET
                kind = excluded.kind,
                label = excluded.label,
                summary = excluded.summary,
                circle = excluded.circle,
                audience_scope = excluded.audience_scope,
                ref_table = excluded.ref_table,
                ref_id = excluded.ref_id,
                meta_json = excluded.meta_json,
                updated_ts = excluded.updated_ts",
        )?;
        for node in nodes.values() {
            upsert_node.execute(params![
                node.id,
                node.kind,
                node.label,
                node.summary,
                node.circle,
                node.audience_scope,
                node.ref_table,
                node.ref_id,
                node.meta_json,
                node.updated_ts
            ])?;
        }
    }

    let mut written_edges: HashSet<String> = HashSet::new();
    {
        let mut upsert_edge = tx.prepare(
            "INSERT INTO kg_edges(id, src, dst, rel, weight, circle, audience_scope, evidence_ref, evidence_text, updated_ts, valid_at_ts, invalid_at_ts)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?10, NULL)
             ON CONFLICT(id) DO UPDATE SET
                src = excluded.src,
                dst = excluded.dst,
                rel = excluded.rel,
                weight = excluded.weight,
                circle = excluded.circle,
                audience_scope = excluded.audience_scope,
                evidence_ref = excluded.evidence_ref,
                evidence_text = excluded.evidence_text,
                updated_ts = excluded.updated_ts,
                valid_at_ts = CASE WHEN kg_edges.valid_at_ts > 0 THEN kg_edges.valid_at_ts ELSE excluded.valid_at_ts END",
        )?;
        for edge in edges.values() {
            let (Some(src_node), Some(dst_node)) = (nodes.get(&edge.src), nodes.get(&edge.dst)) else {
                continue;
            };
            let (edge_circle, edge_scope) = combine_visibility(
                &src_node.circle,
                &src_node.audience_scope,
                &dst_node.circle,
                &dst_node.audience_scope,
            );
            upsert_edge.execute(params![
                edge.id,
                edge.src,
                edge.dst,
                edge.rel,
                edge.weight,
                edge_circle,
                edge_scope,
                edge.evidence_ref,
                edge.evidence_text,
                edge.updated_ts
            ])?;
            written_edges.insert(edge.id.clone());
        }
    }

    for stale_eid in existing_edge_ids {
        if !written_edges.contains(&stale_eid) {
            tx.execute("DELETE FROM kg_edges WHERE id = ?1", params![stale_eid])?;
        }
    }
    for stale_nid in existing_node_ids {
        if !nodes.contains_key(&stale_nid) {
            tx.execute("DELETE FROM kg_nodes WHERE id = ?1", params![stale_nid])?;
        }
    }

    tx.commit()?;
    Ok((nodes.len(), written_edges.len()))
}

/// 双时态知识图谱软淘汰（Sleep-Time Compute 调用）：
/// - 对已履约/取消/过期承诺对应的 `commitment_in` 边打 `invalid_at_ts`，保留历史审计痕迹但不污染当前邻域；
/// - 对指向已归档/已办妥/已忽略 `proactive_items` 的 `matched_material` 边软淘汰；
/// - 对同 `(src, rel)` 存在较新替代边的旧 `bound_workspace` 边打 `invalid_at_ts`。
pub fn soft_expire_superseded_edges(conn: &Connection, now_ts: i64) -> Result<usize> {
    init_graph_schema(conn)?;
    let _ = conn.execute(
        "UPDATE kg_edges SET valid_at_ts = updated_ts WHERE valid_at_ts = 0 AND updated_ts > 0",
        [],
    );
    let mut expired = 0usize;

    // 1. 已终态承诺对应的关系边软淘汰
    if table_exists(conn, "commitments")? {
        let cols = table_columns(conn, "commitments")?;
        if cols.contains("commitment_id") && cols.contains("status") {
            let changed = conn.execute(
                "UPDATE kg_edges
                 SET invalid_at_ts = ?1
                 WHERE invalid_at_ts IS NULL
                   AND rel = 'commitment_in'
                   AND evidence_ref LIKE 'commitments:%'
                   AND EXISTS (
                       SELECT 1 FROM commitments c
                       WHERE ('commitments:' || c.commitment_id) = kg_edges.evidence_ref
                         AND COALESCE(c.status, 'active') != 'active'
                   )",
                params![now_ts],
            )?;
            expired += changed;
        }
    }

    // 2. 已终态主动事项对应的旧资料引用边软淘汰
    if table_exists(conn, "proactive_items")? {
        let changed = conn.execute(
            "UPDATE kg_edges
             SET invalid_at_ts = ?1
             WHERE invalid_at_ts IS NULL
               AND rel = 'matched_material'
               AND evidence_ref LIKE 'proactive_items:%'
               AND EXISTS (
                   SELECT 1 FROM proactive_items p
                   WHERE ('proactive_items:' || p.item_id) = kg_edges.evidence_ref
                     AND p.status IN ('done', 'auto_resolved', 'dismissed')
               )",
            params![now_ts],
        )?;
        expired += changed;
    }

    // 3. 同一主体被较新边替代的旧工作区绑定边软淘汰
    let changed_ws = conn.execute(
        "UPDATE kg_edges
         SET invalid_at_ts = ?1
         WHERE invalid_at_ts IS NULL
           AND rel = 'bound_workspace'
           AND EXISTS (
               SELECT 1 FROM kg_edges newer
               WHERE newer.src = kg_edges.src
                 AND newer.rel = 'bound_workspace'
                 AND newer.id != kg_edges.id
                 AND newer.invalid_at_ts IS NULL
                 AND newer.updated_ts > kg_edges.updated_ts
           )",
        params![now_ts],
    )?;
    expired += changed_ws;

    // 4. 若关联的 memory_facts 已被标记 superseded，对应引用边软淘汰
    if table_exists(conn, "memory_facts")? {
        let changed_facts = conn.execute(
            "UPDATE kg_edges
             SET invalid_at_ts = ?1
             WHERE invalid_at_ts IS NULL
               AND evidence_ref LIKE 'memory_facts:%'
               AND EXISTS (
                   SELECT 1 FROM memory_facts f
                   WHERE ('memory_facts:' || f.fact_id) = kg_edges.evidence_ref
                     AND f.status IN ('superseded', 'dismissed')
               )",
            params![now_ts],
        )?;
        expired += changed_facts;
    }

    Ok(expired)
}

fn visibility_clause(prefix: &str, include_family: bool, allow_one_to_one: bool) -> String {
    let mut parts = vec!["1 = 1".to_string()];
    if !include_family {
        parts.push(format!(
            "{prefix}circle != '{CIRCLE_FAMILY_INNER}' AND {prefix}audience_scope != '{SCOPE_FAMILY_INNER}'"
        ));
    }
    if !allow_one_to_one {
        parts.push(format!("{prefix}audience_scope != '{SCOPE_PERSONAL_DM}'"));
    }
    parts.join(" AND ")
}

fn load_visible_node(
    conn: &Connection,
    node_id: &str,
    include_family: bool,
    allow_one_to_one: bool,
) -> Result<Option<GraphNodeDto>> {
    let guard = visibility_clause("", include_family, allow_one_to_one);
    let sql = format!(
        "SELECT id, kind, label, summary, circle, audience_scope, ref_table, ref_id, meta_json, updated_ts
         FROM kg_nodes
         WHERE id = ?1 AND {guard}"
    );
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query_map(params![node_id], |r| {
        Ok(GraphNodeDto {
            id: r.get(0)?,
            kind: r.get(1)?,
            label: r.get(2)?,
            summary: r.get(3)?,
            circle: r.get(4)?,
            audience_scope: r.get(5)?,
            ref_table: r.get(6)?,
            ref_id: r.get(7)?,
            degree: 0,
            meta_json: r.get(8)?,
            updated_ts: r.get(9)?,
        })
    })?;
    if let Some(row) = rows.next() {
        Ok(Some(row?))
    } else {
        Ok(None)
    }
}

/// 1..=2 跳知识图谱邻域 BFS 查询（结构化 SQL 隐私过滤 `family_inner` 与 `personal_one_to_one`）。
pub fn graph_neighbors(
    conn: &Connection,
    node_id: Option<&str>,
    query: Option<&str>,
    kinds: &[String],
    hops: u8,
    include_family: bool,
    allow_one_to_one: bool,
    limit: usize,
) -> Result<GraphNeighborhood> {
    init_graph_schema(conn)?;
    let eff_hops = hops.clamp(1, 2);
    let eff_limit = limit.clamp(1, 200);
    let node_guard = visibility_clause("", include_family, allow_one_to_one);
    let edge_guard = visibility_clause("e.", include_family, allow_one_to_one);
    let kind_filter: HashSet<String> = kinds
        .iter()
        .map(|k| k.trim().to_lowercase())
        .filter(|k| !k.is_empty())
        .collect();

    // 1. 种子节点选取
    let mut seed_ids: Vec<String> = Vec::new();
    let mut node_map: BTreeMap<String, GraphNodeDto> = BTreeMap::new();

    if let Some(nid) = node_id.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(node) = load_visible_node(conn, nid, include_family, allow_one_to_one)? {
            seed_ids.push(node.id.clone());
            node_map.insert(node.id.clone(), node);
        }
    } else if let Some(q) = query.map(str::trim).filter(|s| !s.is_empty()) {
        let pattern = format!("%{}%", escape_like(&q.to_lowercase()));
        let sql = format!(
            "SELECT id, kind, label, summary, circle, audience_scope, ref_table, ref_id, meta_json, updated_ts
             FROM kg_nodes
             WHERE ({node_guard})
               AND (LOWER(label) LIKE ?1 ESCAPE '\\' OR LOWER(summary) LIKE ?1 ESCAPE '\\' OR LOWER(id) LIKE ?1 ESCAPE '\\')
             ORDER BY updated_ts DESC
             LIMIT ?2"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![pattern, eff_limit.min(24) as i64], |r| {
            Ok(GraphNodeDto {
                id: r.get(0)?,
                kind: r.get(1)?,
                label: r.get(2)?,
                summary: r.get(3)?,
                circle: r.get(4)?,
                audience_scope: r.get(5)?,
                ref_table: r.get(6)?,
                ref_id: r.get(7)?,
                degree: 0,
                meta_json: r.get(8)?,
                updated_ts: r.get(9)?,
            })
        })?;
        for row in rows {
            let n = row?;
            if !kind_filter.is_empty() && !kind_filter.contains(&n.kind.to_lowercase()) {
                continue;
            }
            seed_ids.push(n.id.clone());
            node_map.insert(n.id.clone(), n);
        }
    } else {
        let sql = format!(
            "SELECT id, kind, label, summary, circle, audience_scope, ref_table, ref_id, meta_json, updated_ts
             FROM kg_nodes
             WHERE {node_guard}
             ORDER BY updated_ts DESC
             LIMIT ?1"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![(eff_limit * 2).min(200) as i64], |r| {
            Ok(GraphNodeDto {
                id: r.get(0)?,
                kind: r.get(1)?,
                label: r.get(2)?,
                summary: r.get(3)?,
                circle: r.get(4)?,
                audience_scope: r.get(5)?,
                ref_table: r.get(6)?,
                ref_id: r.get(7)?,
                degree: 0,
                meta_json: r.get(8)?,
                updated_ts: r.get(9)?,
            })
        })?;
        for row in rows {
            let n = row?;
            if !kind_filter.is_empty() && !kind_filter.contains(&n.kind.to_lowercase()) {
                continue;
            }
            seed_ids.push(n.id.clone());
            node_map.insert(n.id.clone(), n);
            if seed_ids.len() >= eff_limit.min(20) {
                break;
            }
        }
    }

    // 2. 1..=2 跳索引 BFS
    let mut visited: HashSet<String> = seed_ids.iter().cloned().collect();
    let mut queue: VecDeque<(String, u8)> = seed_ids.iter().map(|id| (id.clone(), 0u8)).collect();
    let mut edge_map: BTreeMap<String, GraphEdgeDto> = BTreeMap::new();
    let mut truncated = false;

    let edge_sql = format!(
        "SELECT e.id, e.src, e.dst, e.rel, e.weight, e.circle, e.audience_scope, e.evidence_ref, e.evidence_text, e.updated_ts, e.valid_at_ts, e.invalid_at_ts
         FROM kg_edges e
         WHERE (e.src = ?1 OR e.dst = ?1) AND e.invalid_at_ts IS NULL AND ({edge_guard})
         LIMIT ?2"
    );
    let mut edge_stmt = conn.prepare(&edge_sql)?;

    while let Some((cur_id, depth)) = queue.pop_front() {
        if depth >= eff_hops {
            continue;
        }
        let rows = edge_stmt.query_map(params![cur_id, eff_limit as i64], |r| {
            let rel: String = r.get(3)?;
            Ok(GraphEdgeDto {
                id: r.get(0)?,
                src: r.get(1)?,
                dst: r.get(2)?,
                rel_label: rel_label_zh(&rel).to_string(),
                rel,
                weight: r.get(4)?,
                circle: r.get(5)?,
                audience_scope: r.get(6)?,
                evidence_ref: r.get(7)?,
                evidence_text: r.get(8)?,
                updated_ts: r.get(9)?,
                valid_at_ts: r.get(10)?,
                invalid_at_ts: r.get(11)?,
            })
        })?;
        for row in rows {
            let edge = row?;
            let neighbor_id = if edge.src == cur_id {
                edge.dst.clone()
            } else {
                edge.src.clone()
            };
            let Some(neighbor) =
                load_visible_node(conn, &neighbor_id, include_family, allow_one_to_one)?
            else {
                continue;
            };
            edge_map.insert(edge.id.clone(), edge);
            if visited.insert(neighbor_id.clone()) {
                if node_map.len() >= eff_limit {
                    truncated = true;
                    continue;
                }
                node_map.insert(neighbor_id.clone(), neighbor);
                if depth + 1 < eff_hops {
                    queue.push_back((neighbor_id, depth + 1));
                }
            }
        }
    }

    // 3. 过滤节点类型（BFS 途中保留桥接节点以支撑 2 跳关系发现）并计算 degree
    let kept_nodes: BTreeSet<String> = node_map
        .iter()
        .filter(|(id, n)| {
            kind_filter.is_empty()
                || seed_ids.contains(*id)
                || kind_filter.contains(&n.kind.to_lowercase())
        })
        .map(|(id, _)| id.clone())
        .collect();

    let mut edges_out: Vec<GraphEdgeDto> = edge_map
        .into_values()
        .filter(|e| node_map.contains_key(&e.src) && node_map.contains_key(&e.dst))
        .collect();
    let mut degrees: HashMap<String, usize> = HashMap::new();
    for e in &edges_out {
        *degrees.entry(e.src.clone()).or_insert(0) += 1;
        *degrees.entry(e.dst.clone()).or_insert(0) += 1;
    }

    if !kind_filter.is_empty() {
        edges_out.retain(|e| kept_nodes.contains(&e.src) && kept_nodes.contains(&e.dst));
    }
    let mut nodes_out: Vec<GraphNodeDto> = node_map
        .into_values()
        .filter(|n| kept_nodes.contains(&n.id))
        .map(|mut n| {
            n.degree = degrees.get(&n.id).copied().unwrap_or(0);
            n
        })
        .collect();
    nodes_out.sort_by(|a, b| b.degree.cmp(&a.degree).then_with(|| b.updated_ts.cmp(&a.updated_ts)));

    Ok(GraphNeighborhood {
        nodes: nodes_out,
        edges: edges_out,
        seed_node_ids: seed_ids,
        hops: eff_hops,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE sessions (
                session_id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                is_group INTEGER NOT NULL,
                circle TEXT NOT NULL,
                whitelisted INTEGER NOT NULL,
                blacklisted INTEGER NOT NULL,
                last_message_preview TEXT NOT NULL DEFAULT '',
                last_active_ts INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE virtual_channels (
                channel_id TEXT PRIMARY KEY,
                display_name TEXT NOT NULL,
                kind TEXT NOT NULL,
                circle TEXT NOT NULL,
                summary_snapshot TEXT NOT NULL DEFAULT '',
                archived INTEGER NOT NULL DEFAULT 0,
                updated_at INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE memory_profiles (
                memory_id TEXT PRIMARY KEY,
                kind TEXT NOT NULL,
                title TEXT NOT NULL,
                subtitle TEXT NOT NULL DEFAULT '',
                circle TEXT NOT NULL,
                summary TEXT NOT NULL DEFAULT '',
                linked_session_ids_json TEXT NOT NULL DEFAULT '[]',
                linked_channel_id TEXT,
                workspace_path TEXT,
                recent_files_json TEXT NOT NULL DEFAULT '[]',
                updated_ts INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE analysis_entries (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                chat TEXT NOT NULL,
                summary TEXT NOT NULL
            );
            CREATE TABLE material_assets (
                asset_id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                kind TEXT NOT NULL,
                tags TEXT NOT NULL DEFAULT '',
                updated_at INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE proactive_items (
                item_id TEXT PRIMARY KEY,
                session_id TEXT NOT NULL,
                title TEXT NOT NULL,
                matched_asset_ids_json TEXT NOT NULL DEFAULT '[]',
                updated_at_ts INTEGER NOT NULL DEFAULT 0
            );",
        )
        .unwrap();
        conn
    }

    #[test]
    fn sync_and_privacy_walls_strictly_inherit_endpoint_visibility() {
        let conn = setup_db();
        conn.execute(
            "INSERT INTO sessions VALUES ('s-dm', '王总私聊', 0, 'network_nurture', 1, 0, '底价18万', 100),
                                        ('s-grp', '客户交付群', 1, 'customer_delivery', 1, 0, '公开报价26万', 200),
                                        ('s-fam', '相亲相爱一家人', 1, 'family_inner', 1, 0, '体检报告', 300),
                                        ('s-unwl', '未授权群', 1, 'customer_delivery', 0, 0, '禁止入图', 400)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO memory_profiles VALUES
                ('m-dm', 'person', '王总', '私聊', 'network_nurture', '底价18万', '[\"s-dm\"]', NULL, NULL, '[\"保密.pdf\"]', 100),
                ('m-grp', 'person', '张总', '客户', 'customer_delivery', '标准报价', '[\"s-grp\"]', NULL, '/tmp/ws', '[\"公开方案.pdf\"]', 200),
                ('m-fam', 'person', '妈妈', '家人', 'family_inner', '体检', '[\"s-fam\"]', NULL, NULL, '[]', 300)",
            [],
        )
        .unwrap();

        let (n, e) = sync_knowledge_graph(&conn, 500).unwrap();
        assert!(n >= 6);
        assert!(e >= 4);

        // Unwhitelisted session must NOT exist in graph
        let unwl_count: i64 = conn
            .query_row("SELECT COUNT(1) FROM kg_nodes WHERE ref_id = 's-unwl'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(unwl_count, 0);

        // External group view (include_family=false, allow_one_to_one=false) hides both family & DM
        let ext = graph_neighbors(&conn, None, None, &[], 2, false, false, 50).unwrap();
        assert!(ext.nodes.iter().all(|n| n.circle != "family_inner"));
        assert!(ext.nodes.iter().all(|n| n.audience_scope != "personal_one_to_one"));
        assert!(ext.nodes.iter().any(|n| n.id == "memory:m-grp"));
        assert!(ext.edges.iter().all(|e| e.audience_scope != "personal_one_to_one"));
        assert!(ext.edges.iter().all(|e| e.circle != "family_inner"));

        // Local DM view allows DM but still blocks family
        let dm = graph_neighbors(&conn, Some("memory:m-dm"), None, &[], 1, false, true, 50).unwrap();
        assert!(dm.nodes.iter().any(|n| n.id == "session:s-dm"));
        assert!(dm.nodes.iter().any(|n| n.label == "保密.pdf"));
        assert!(dm.edges.iter().all(|e| e.rel_label != ""));

        // Revoking whitelist prunes stale session on next sync
        conn.execute("UPDATE sessions SET whitelisted = 0 WHERE session_id = 's-grp'", [])
            .unwrap();
        let _ = sync_knowledge_graph(&conn, 600).unwrap();
        let grp_left: i64 = conn
            .query_row("SELECT COUNT(1) FROM kg_nodes WHERE id = 'session:s-grp'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(grp_left, 0);
    }
}
