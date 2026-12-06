use crate::deep_analysis::DraftAnalysisEntry;
use crate::degrade::normalize_raw_message;
use crate::error::{Result, WeSlackError};
use crate::models::{
    ActionTodo, AnalysisEntry, AppSettings, ChatSession, ContactEntry, DeepBreakdown,
    DegradationKind, HybridSearchHit, HybridSearchResponse, NormalizedMessage, RawChatMessage,
    ThreadClusterCard, TodoCategory,
};
use crate::security::{ensure_secure_data_dir, write_secure_file};
use jieba_rs::Jieba;
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Instant;

fn global_jieba() -> &'static Jieba {
    static JIEBA: OnceLock<Jieba> = OnceLock::new();
    JIEBA.get_or_init(Jieba::new)
}

/// 使用 jieba-rs 搜索模式切分中英文混合语句，供 SQLite FTS5 建立倒排索引与查询。
pub fn segment_for_fts(text: &str) -> String {
    let lowered = text.to_lowercase();
    let tokens = global_jieba().cut_for_search(&lowered, true);
    let mut out: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for tok in tokens {
        let cleaned: String = tok
            .chars()
            .filter(|c| c.is_alphanumeric() || ('\u{4e00}'..='\u{9fff}').contains(c))
            .collect();
        if !cleaned.is_empty() && seen.insert(cleaned.clone()) {
            out.push(cleaned);
        }
    }
    out.join(" ")
}

/// 端侧确定性语义投影向量（支持断网离线语义召回，同时与外部自定义维度模型共享维度校验门禁）。
pub fn compute_local_embedding(text: &str, dim: usize) -> Vec<f32> {
    let dim = dim.max(8);
    let mut vec = vec![0.0_f32; dim];
    let lowered = text.to_lowercase();

    // 职场高频语义锚点簇（使同义不同词如「报价单 / 含税单价 / FOB 价格」映射到相邻子空间）
    let semantic_clusters: &[(&[&str], usize)] = &[
        (&["报价", "单价", "价格", "含税", "usd", "rmb", "fob", "cif", "金额", "费用", "预算"], 0),
        (&["交期", "船期", "截关", "发货", "交付", "截止", "周三", "周五", "下周", "明天", "排期"], 1),
        (&["合同", "协议", "盖章", "发票", "水单", "定金", "尾款", "付款", "打款"], 2),
        (&["样品", "打样", "寄样", "规格", "参数", "尺寸", "材质", "图纸", "测试"], 3),
        (&["候选人", "简历", "面试", "薪资", "年包", "offer", "入职", "背调", "猎头"], 4),
        (&["待办", "跟进", "确认", "拍板", "回复", "@我", "麻烦", "请发"], 5),
        (&["异常", "延期", "投诉", "返工", "破损", "缺货", "风险"], 6),
        (&["飞书", "多维表格", "notion", "同步", "归档", "纪要"], 7),
    ];

    for (keywords, slot) in semantic_clusters {
        let idx = *slot % dim;
        for kw in *keywords {
            if lowered.contains(kw) {
                vec[idx] += 2.4;
            }
        }
    }

    // 叠加 jieba 分词与双字特征哈希投影
    for term in segment_for_fts(&lowered).split_whitespace() {
        let mut hasher = Sha256::new();
        hasher.update(term.as_bytes());
        let digest = hasher.finalize();
        let idx = (u16::from_le_bytes([digest[0], digest[1]]) as usize) % dim;
        let sign = if digest[2] & 1 == 0 { 1.0_f32 } else { -1.0_f32 };
        vec[idx] += sign * 1.0;
    }

    normalize_l2(&mut vec);
    vec
}

fn normalize_l2(vec: &mut [f32]) {
    let norm = vec.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm > 1e-6 {
        for v in vec.iter_mut() {
            *v /= norm;
        }
    }
}

fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    a.iter().zip(b.iter()).map(|(x, y)| x * y).sum()
}

fn encode_f32_blob(vec: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(vec.len() * 4);
    for v in vec {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    bytes
}

fn decode_f32_blob(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(4)
        .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}

pub struct HybridStore {
    conn: Connection,
    db_path: PathBuf,
}

impl HybridStore {
    pub fn open(db_path: &Path) -> Result<Self> {
        if let Some(parent) = db_path.parent() {
            if !parent.as_os_str().is_empty() {
                ensure_secure_data_dir(parent)?;
            }
        }
        let conn = Connection::open(db_path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;",
        )?;
        let store = Self {
            conn,
            db_path: db_path.to_path_buf(),
        };
        store.init_schema()?;
        #[cfg(unix)]
        if db_path.exists() {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(db_path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(store)
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    pub fn engine_set(&self, key: &str, val: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO engine_meta(key,val) VALUES (?1,?2) ON CONFLICT(key) DO UPDATE SET val=excluded.val",
            params![key, val],
        )?;
        Ok(())
    }

    pub fn engine_get(&self, key: &str) -> Result<Option<String>> {
        let val = self
            .conn
            .query_row(
                "SELECT val FROM engine_meta WHERE key = ?1",
                params![key],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        Ok(val)
    }

    fn init_schema(&self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS engine_meta (
                key TEXT PRIMARY KEY,
                val TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS sessions (
                session_id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                is_group INTEGER NOT NULL DEFAULT 1,
                participant_count INTEGER NOT NULL DEFAULT 2,
                whitelisted INTEGER NOT NULL DEFAULT 0,
                blacklisted INTEGER NOT NULL DEFAULT 0,
                last_message_preview TEXT NOT NULL DEFAULT '',
                last_active_ts INTEGER NOT NULL DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS contacts (
                contact_id TEXT PRIMARY KEY,
                display_name TEXT NOT NULL,
                organization_hint TEXT,
                role_hint TEXT
            );

            CREATE TABLE IF NOT EXISTS messages (
                rowid INTEGER PRIMARY KEY AUTOINCREMENT,
                message_id TEXT NOT NULL UNIQUE,
                session_id TEXT NOT NULL,
                session_title TEXT NOT NULL,
                sender_id TEXT NOT NULL,
                sender_name TEXT NOT NULL,
                timestamp INTEGER NOT NULL,
                msg_type TEXT NOT NULL,
                display_text TEXT NOT NULL,
                segmented_terms TEXT NOT NULL,
                degradation TEXT NOT NULL,
                source_channel TEXT NOT NULL,
                embedding_blob BLOB NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_messages_session_ts
                ON messages(session_id, timestamp DESC);

            CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
                segmented_terms,
                display_text,
                sender_name,
                session_title,
                content='messages',
                content_rowid='rowid'
            );

            CREATE TABLE IF NOT EXISTS clusters (
                cluster_id TEXT PRIMARY KEY,
                session_id TEXT NOT NULL,
                topic_title TEXT NOT NULL,
                conclusion TEXT NOT NULL,
                participants_json TEXT NOT NULL,
                pending_decisions_json TEXT NOT NULL,
                message_ids_json TEXT NOT NULL,
                start_ts INTEGER NOT NULL,
                end_ts INTEGER NOT NULL,
                engine_source TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS todos (
                todo_id TEXT PRIMARY KEY,
                session_id TEXT NOT NULL,
                session_title TEXT NOT NULL,
                title TEXT NOT NULL,
                category TEXT NOT NULL,
                due_hint TEXT,
                amount_hint TEXT,
                owner_name TEXT NOT NULL,
                completed INTEGER NOT NULL DEFAULT 0,
                source_message_id TEXT NOT NULL,
                source_excerpt TEXT NOT NULL,
                pushed_targets_json TEXT NOT NULL DEFAULT '[]',
                created_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS analysis_entries (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                chat TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL,
                raw TEXT NOT NULL,
                summary TEXT NOT NULL,
                todos_json TEXT NOT NULL,
                drafts_json TEXT NOT NULL,
                deep_json TEXT NOT NULL DEFAULT '{}',
                engine_source TEXT NOT NULL DEFAULT 'local-rule-v2',
                warning TEXT
            );",
        )?;

        let existing_dim: Option<String> = self
            .conn
            .query_row(
                "SELECT val FROM engine_meta WHERE key = 'embedding_dim'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        if existing_dim.is_none() {
            let defaults = AppSettings::default();
            self.conn.execute(
                "INSERT INTO engine_meta(key, val) VALUES ('embedding_dim', ?1)",
                params![defaults.embedding_dim.to_string()],
            )?;
            self.save_settings(&defaults)?;
        }
        Ok(())
    }

    pub fn locked_embedding_dim(&self) -> Result<usize> {
        let raw: String = self.conn.query_row(
            "SELECT val FROM engine_meta WHERE key = 'embedding_dim'",
            [],
            |r| r.get(0),
        )?;
        raw.parse::<usize>()
            .map_err(|e| WeSlackError::StorageIo(format!("无效维度元数据: {}", e)))
    }

    pub fn load_settings(&self) -> Result<AppSettings> {
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT val FROM engine_meta WHERE key = 'app_settings'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        match raw {
            Some(json_str) => serde_json::from_str(&json_str)
                .map_err(|e| WeSlackError::StorageIo(format!("设置解析失败: {}", e))),
            None => Ok(AppSettings::default()),
        }
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<()> {
        let current_dim = self.locked_embedding_dim().unwrap_or(settings.embedding_dim);
        if settings.embedding_dim != current_dim {
            let msg_count: usize = self
                .conn
                .query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))?;
            if msg_count > 0 {
                return Err(WeSlackError::EmbeddingDimMismatch {
                    expected: current_dim,
                    actual: settings.embedding_dim,
                });
            }
            self.conn.execute(
                "INSERT INTO engine_meta(key, val) VALUES ('embedding_dim', ?1)
                 ON CONFLICT(key) DO UPDATE SET val = excluded.val",
                params![settings.embedding_dim.to_string()],
            )?;
        }

        let json_str = serde_json::to_string_pretty(settings)
            .map_err(|e| WeSlackError::StorageIo(e.to_string()))?;
        self.conn.execute(
            "INSERT INTO engine_meta(key, val) VALUES ('app_settings', ?1)
             ON CONFLICT(key) DO UPDATE SET val = excluded.val",
            params![json_str],
        )?;

        if let Some(parent) = self.db_path.parent() {
            if !parent.as_os_str().is_empty() {
                let cfg_path = parent.join("settings.json");
                write_secure_file(&cfg_path, json_str.as_bytes())?;
            }
        }
        Ok(())
    }

    pub fn rebuild_vector_index(&mut self, new_dim: usize) -> Result<usize> {
        if new_dim < 8 || new_dim > 4096 {
            return Err(WeSlackError::InvalidInput(
                "嵌入向量维度需在 8 至 4096 之间".to_string(),
            ));
        }
        let rows: Vec<(i64, String)> = {
            let mut stmt = self
                .conn
                .prepare("SELECT rowid, display_text FROM messages")?;
            let mapped = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            mapped.collect::<std::result::Result<Vec<_>, _>>()?
        };
        let tx = self.conn.transaction()?;
        for (rowid, text) in &rows {
            let emb = compute_local_embedding(text, new_dim);
            tx.execute(
                "UPDATE messages SET embedding_blob = ?1 WHERE rowid = ?2",
                params![encode_f32_blob(&emb), rowid],
            )?;
        }
        tx.execute(
            "INSERT INTO engine_meta(key, val) VALUES ('embedding_dim', ?1)
             ON CONFLICT(key) DO UPDATE SET val = excluded.val",
            params![new_dim.to_string()],
        )?;
        tx.commit()?;

        let mut settings = self.load_settings()?;
        settings.embedding_dim = new_dim;
        self.save_settings(&settings)?;
        Ok(rows.len())
    }

    pub fn upsert_session(
        &self,
        session_id: &str,
        title: &str,
        is_group: bool,
        participant_count: usize,
        whitelisted: bool,
        blacklisted: bool,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO sessions(session_id, title, is_group, participant_count, whitelisted, blacklisted)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(session_id) DO UPDATE SET
               title = excluded.title,
               is_group = excluded.is_group,
               participant_count = excluded.participant_count,
               whitelisted = excluded.whitelisted,
               blacklisted = excluded.blacklisted",
            params![
                session_id,
                title,
                i32::from(is_group),
                participant_count as i64,
                i32::from(whitelisted),
                i32::from(blacklisted),
            ],
        )?;
        Ok(())
    }

    pub fn set_session_whitelist(&self, session_id: &str, whitelisted: bool) -> Result<()> {
        let changed = self.conn.execute(
            "UPDATE sessions SET whitelisted = ?1, blacklisted = CASE WHEN ?1 = 1 THEN 0 ELSE blacklisted END WHERE session_id = ?2",
            params![i32::from(whitelisted), session_id],
        )?;
        if changed == 0 {
            return Err(WeSlackError::InvalidInput(format!("未找到会话 {}", session_id)));
        }
        Ok(())
    }

    pub fn ensure_session_whitelisted(&self, session_id: &str) -> Result<bool> {
        let state: Option<(i32, i32)> = self
            .conn
            .query_row(
                "SELECT whitelisted, blacklisted FROM sessions WHERE session_id = ?1",
                params![session_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        match state {
            Some((1, 0)) => Ok(true),
            _ => Err(WeSlackError::SessionNotWhitelisted(session_id.to_string())),
        }
    }

    pub fn upsert_contact(&self, contact: &ContactEntry) -> Result<()> {
        self.conn.execute(
            "INSERT INTO contacts(contact_id, display_name, organization_hint, role_hint)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(contact_id) DO UPDATE SET
               display_name = excluded.display_name,
               organization_hint = excluded.organization_hint,
               role_hint = excluded.role_hint",
            params![
                contact.contact_id,
                contact.display_name,
                contact.organization_hint,
                contact.role_hint
            ],
        )?;
        Ok(())
    }

    /// 严格按白名单门禁与单事务 ACID 同步写入原文、Jieba FTS5 索引与向量块。
    pub fn ingest_raw_message(
        &mut self,
        raw: &RawChatMessage,
        custom_embedding: Option<&[f32]>,
    ) -> Result<Option<NormalizedMessage>> {
        self.ensure_session_whitelisted(&raw.session_id)?;
        let expected_dim = self.locked_embedding_dim()?;
        let pre_norm = normalize_raw_message(raw, String::new());
        let segmented = segment_for_fts(&format!(
            "{} {} {}",
            raw.session_title, raw.sender_name, pre_norm.display_text
        ));
        let normalized = NormalizedMessage {
            segmented_terms: segmented,
            ..pre_norm
        };

        let vec_values: Vec<f32> = match custom_embedding {
            Some(ext) => {
                if ext.len() != expected_dim {
                    return Err(WeSlackError::EmbeddingDimMismatch {
                        expected: expected_dim,
                        actual: ext.len(),
                    });
                }
                ext.to_vec()
            }
            None => compute_local_embedding(&normalized.display_text, expected_dim),
        };
        let blob = encode_f32_blob(&vec_values);
        let deg_str = serde_json::to_value(normalized.degradation)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| "none".to_string());

        let tx = self.conn.transaction()?;
        let exists: Option<i64> = tx
            .query_row(
                "SELECT rowid FROM messages WHERE message_id = ?1",
                params![normalized.message_id],
                |r| r.get(0),
            )
            .optional()?;
        if exists.is_some() {
            return Ok(None);
        }

        tx.execute(
            "INSERT INTO messages(
                message_id, session_id, session_title, sender_id, sender_name,
                timestamp, msg_type, display_text, segmented_terms, degradation,
                source_channel, embedding_blob
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                normalized.message_id,
                normalized.session_id,
                normalized.session_title,
                normalized.sender_id,
                normalized.sender_name,
                normalized.timestamp,
                normalized.msg_type,
                normalized.display_text,
                normalized.segmented_terms,
                deg_str,
                normalized.source_channel,
                blob,
            ],
        )?;
        let rowid = tx.last_insert_rowid();
        tx.execute(
            "INSERT INTO messages_fts(rowid, segmented_terms, display_text, sender_name, session_title)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                rowid,
                normalized.segmented_terms,
                normalized.display_text,
                normalized.sender_name,
                normalized.session_title,
            ],
        )?;
        tx.execute(
            "UPDATE sessions
             SET last_message_preview = ?1,
                 last_active_ts = MAX(last_active_ts, ?2)
             WHERE session_id = ?3",
            params![
                format!("{}: {}", normalized.sender_name, normalized.display_text),
                normalized.timestamp,
                normalized.session_id,
            ],
        )?;
        tx.commit()?;
        Ok(Some(normalized))
    }

    pub fn list_sessions(&self) -> Result<Vec<ChatSession>> {
        let mut stmt = self.conn.prepare(
            "SELECT s.session_id, s.title, s.is_group, s.participant_count,
                    s.whitelisted, s.blacklisted, s.last_message_preview, s.last_active_ts,
                    COUNT(m.rowid) AS msg_cnt
             FROM sessions s
             LEFT JOIN messages m ON m.session_id = s.session_id
             GROUP BY s.session_id
             ORDER BY s.whitelisted DESC, s.last_active_ts DESC, s.session_id ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(ChatSession {
                session_id: r.get(0)?,
                title: r.get(1)?,
                is_group: r.get::<_, i32>(2)? != 0,
                participant_count: r.get::<_, i64>(3)? as usize,
                whitelisted: r.get::<_, i32>(4)? != 0,
                blacklisted: r.get::<_, i32>(5)? != 0,
                last_message_preview: r.get(6)?,
                last_active_ts: r.get(7)?,
                message_count: r.get::<_, i64>(8)? as usize,
            })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn list_contacts(&self) -> Result<Vec<ContactEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT contact_id, display_name, organization_hint, role_hint
             FROM contacts ORDER BY display_name ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(ContactEntry {
                contact_id: r.get(0)?,
                display_name: r.get(1)?,
                organization_hint: r.get(2)?,
                role_hint: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn get_session_messages(
        &self,
        session_id: &str,
        limit: usize,
    ) -> Result<Vec<NormalizedMessage>> {
        self.ensure_session_whitelisted(session_id)?;
        let mut stmt = self.conn.prepare(
            "SELECT message_id, session_id, session_title, sender_id, sender_name,
                    timestamp, msg_type, display_text, segmented_terms, degradation, source_channel
             FROM messages
             WHERE session_id = ?1
             ORDER BY timestamp ASC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![session_id, limit.max(1) as i64], map_message_row)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn get_new_messages(&self, since_ts: i64, limit: usize) -> Result<Vec<NormalizedMessage>> {
        let mut stmt = self.conn.prepare(
            "SELECT m.message_id, m.session_id, m.session_title, m.sender_id, m.sender_name,
                    m.timestamp, m.msg_type, m.display_text, m.segmented_terms, m.degradation, m.source_channel
             FROM messages m
             INNER JOIN sessions s ON s.session_id = m.session_id
             WHERE s.whitelisted = 1 AND s.blacklisted = 0 AND m.timestamp > ?1
             ORDER BY m.timestamp ASC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![since_ts, limit.max(1) as i64], map_message_row)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// ADR-003 混合检索：Jieba FTS5 BM25 + 单文件向量余弦扫描 + RRF(k=60) 重排。
    pub fn hybrid_search(
        &self,
        query: &str,
        session_filter: Option<&str>,
        top_k: usize,
    ) -> Result<HybridSearchResponse> {
        // 预热全局分词词典，确保检索计时仅反映单次查询真实延迟（排除进程首次词典加载开销）
        let _ = global_jieba();
        let started = Instant::now();
        let trimmed = query.trim();
        let top_k = top_k.clamp(1, 50);
        if trimmed.is_empty() {
            return Ok(HybridSearchResponse {
                query: String::new(),
                segmented_query: String::new(),
                total_indexed: self.total_whitelisted_messages()?,
                elapsed_ms: 0.0,
                hits: Vec::new(),
            });
        }
        if let Some(sid) = session_filter {
            if !sid.is_empty() {
                self.ensure_session_whitelisted(sid)?;
            }
        }

        let segmented_query = segment_for_fts(trimmed);
        let terms: Vec<&str> = segmented_query.split_whitespace().collect();
        let candidate_limit = (top_k * 6).max(30);

        // 1. FTS5 BM25 召回
        let mut bm25_ranks: HashMap<i64, usize> = HashMap::new();
        if !terms.is_empty() {
            let fts_expr = terms
                .iter()
                .map(|t| format!("\"{}\"", t.replace('"', "")))
                .collect::<Vec<_>>()
                .join(" OR ");
            let mut stmt = self.conn.prepare(
                "SELECT f.rowid
                 FROM messages_fts f
                 INNER JOIN messages m ON m.rowid = f.rowid
                 INNER JOIN sessions s ON s.session_id = m.session_id
                 WHERE messages_fts MATCH ?1
                   AND s.whitelisted = 1 AND s.blacklisted = 0
                   AND (?2 IS NULL OR ?2 = '' OR m.session_id = ?2)
                 ORDER BY bm25(messages_fts) ASC
                 LIMIT ?3",
            )?;
            let rowids = stmt.query_map(
                params![fts_expr, session_filter, candidate_limit as i64],
                |r| r.get::<_, i64>(0),
            )?;
            for (idx, rowid_res) in rowids.enumerate() {
                bm25_ranks.insert(rowid_res?, idx + 1);
            }
        }

        // 2. 向量余弦相似度召回
        let dim = self.locked_embedding_dim()?;
        let query_vec = compute_local_embedding(trimmed, dim);
        let mut vec_scored: Vec<(i64, f32)> = Vec::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT m.rowid, m.embedding_blob
                 FROM messages m
                 INNER JOIN sessions s ON s.session_id = m.session_id
                 WHERE s.whitelisted = 1 AND s.blacklisted = 0
                   AND (?1 IS NULL OR ?1 = '' OR m.session_id = ?1)",
            )?;
            let iter = stmt.query_map(params![session_filter], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, Vec<u8>>(1)?))
            })?;
            for item in iter {
                let (rowid, blob) = item?;
                let emb = decode_f32_blob(&blob);
                let sim = cosine_similarity(&query_vec, &emb);
                if sim > 0.05 {
                    vec_scored.push((rowid, sim));
                }
            }
        }
        vec_scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        vec_scored.truncate(candidate_limit);

        let mut vec_ranks: HashMap<i64, usize> = HashMap::new();
        for (idx, (rowid, _)) in vec_scored.iter().enumerate() {
            vec_ranks.insert(*rowid, idx + 1);
        }

        // 3. RRF (k = 60) 混合重排
        const RRF_K: f64 = 60.0;
        let mut candidate_ids: HashSet<i64> = HashSet::new();
        candidate_ids.extend(bm25_ranks.keys().copied());
        candidate_ids.extend(vec_ranks.keys().copied());

        let mut fused: Vec<(i64, f64, Option<usize>, Option<usize>)> = candidate_ids
            .into_iter()
            .map(|rowid| {
                let b_rank = bm25_ranks.get(&rowid).copied();
                let v_rank = vec_ranks.get(&rowid).copied();
                let mut score = 0.0;
                if let Some(r) = b_rank {
                    score += 1.0 / (RRF_K + r as f64);
                }
                if let Some(r) = v_rank {
                    score += 1.0 / (RRF_K + r as f64);
                }
                (rowid, score, b_rank, v_rank)
            })
            .collect();

        fused.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        fused.truncate(top_k);

        let mut hits = Vec::with_capacity(fused.len());
        for (rowid, rrf_score, bm25_rank, vector_rank) in fused {
            let msg = self.conn.query_row(
                "SELECT message_id, session_id, session_title, sender_id, sender_name,
                        timestamp, msg_type, display_text, segmented_terms, degradation, source_channel
                 FROM messages WHERE rowid = ?1",
                params![rowid],
                map_message_row,
            )?;
            let matched_snippet = msg.display_text.clone();
            hits.push(HybridSearchHit {
                message: msg,
                bm25_rank,
                vector_rank,
                rrf_score: (rrf_score * 10000.0).round() / 10000.0,
                matched_snippet,
            });
        }

        let elapsed_ms = (started.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0;
        Ok(HybridSearchResponse {
            query: trimmed.to_string(),
            segmented_query,
            total_indexed: self.total_whitelisted_messages()?,
            elapsed_ms,
            hits,
        })
    }

    pub fn total_whitelisted_messages(&self) -> Result<usize> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM messages m
             INNER JOIN sessions s ON s.session_id = m.session_id
             WHERE s.whitelisted = 1 AND s.blacklisted = 0",
            [],
            |r| r.get(0),
        )?;
        Ok(count as usize)
    }

    pub fn save_clusters(&mut self, session_id: &str, cards: &[ThreadClusterCard]) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM clusters WHERE session_id = ?1", params![session_id])?;
        for c in cards {
            tx.execute(
                "INSERT INTO clusters(
                    cluster_id, session_id, topic_title, conclusion,
                    participants_json, pending_decisions_json, message_ids_json,
                    start_ts, end_ts, engine_source
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    c.cluster_id,
                    c.session_id,
                    c.topic_title,
                    c.conclusion,
                    serde_json::to_string(&c.participants).unwrap_or_else(|_| "[]".into()),
                    serde_json::to_string(&c.pending_decisions).unwrap_or_else(|_| "[]".into()),
                    serde_json::to_string(&c.message_ids).unwrap_or_else(|_| "[]".into()),
                    c.start_ts,
                    c.end_ts,
                    c.engine_source,
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_clusters(&self, session_id: &str) -> Result<Vec<ThreadClusterCard>> {
        self.ensure_session_whitelisted(session_id)?;
        let mut stmt = self.conn.prepare(
            "SELECT cluster_id, session_id, topic_title, conclusion,
                    participants_json, pending_decisions_json, message_ids_json,
                    start_ts, end_ts, engine_source
             FROM clusters WHERE session_id = ?1 ORDER BY end_ts DESC, cluster_id ASC",
        )?;
        let rows = stmt.query_map(params![session_id], |r| {
            let p_str: String = r.get(4)?;
            let d_str: String = r.get(5)?;
            let m_str: String = r.get(6)?;
            Ok(ThreadClusterCard {
                cluster_id: r.get(0)?,
                session_id: r.get(1)?,
                topic_title: r.get(2)?,
                conclusion: r.get(3)?,
                participants: serde_json::from_str(&p_str).unwrap_or_default(),
                pending_decisions: serde_json::from_str(&d_str).unwrap_or_default(),
                message_ids: serde_json::from_str(&m_str).unwrap_or_default(),
                start_ts: r.get(7)?,
                end_ts: r.get(8)?,
                engine_source: r.get(9)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn upsert_todo(&self, todo: &ActionTodo) -> Result<()> {
        let cat = serde_json::to_value(todo.category)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| "commitment".to_string());
        self.conn.execute(
            "INSERT INTO todos(
                todo_id, session_id, session_title, title, category, due_hint,
                amount_hint, owner_name, completed, source_message_id,
                source_excerpt, pushed_targets_json, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
             ON CONFLICT(todo_id) DO UPDATE SET
               title = excluded.title,
               completed = excluded.completed,
               pushed_targets_json = excluded.pushed_targets_json",
            params![
                todo.todo_id,
                todo.session_id,
                todo.session_title,
                todo.title,
                cat,
                todo.due_hint,
                todo.amount_hint,
                todo.owner_name,
                i32::from(todo.completed),
                todo.source_message_id,
                todo.source_excerpt,
                serde_json::to_string(&todo.pushed_targets).unwrap_or_else(|_| "[]".into()),
                todo.created_at,
            ],
        )?;
        Ok(())
    }

    pub fn list_todos(&self, session_filter: Option<&str>) -> Result<Vec<ActionTodo>> {
        let mut stmt = self.conn.prepare(
            "SELECT t.todo_id, t.session_id, t.session_title, t.title, t.category,
                    t.due_hint, t.amount_hint, t.owner_name, t.completed,
                    t.source_message_id, t.source_excerpt, t.pushed_targets_json, t.created_at
             FROM todos t
             INNER JOIN sessions s ON s.session_id = t.session_id
             WHERE s.whitelisted = 1 AND s.blacklisted = 0
               AND (?1 IS NULL OR ?1 = '' OR t.session_id = ?1)
             ORDER BY t.completed ASC, t.created_at DESC",
        )?;
        let rows = stmt.query_map(params![session_filter], |r| {
            let cat_str: String = r.get(4)?;
            let pushed_str: String = r.get(11)?;
            let category: TodoCategory =
                serde_json::from_value(serde_json::Value::String(cat_str))
                    .unwrap_or(TodoCategory::Commitment);
            Ok(ActionTodo {
                todo_id: r.get(0)?,
                session_id: r.get(1)?,
                session_title: r.get(2)?,
                title: r.get(3)?,
                category,
                due_hint: r.get(5)?,
                amount_hint: r.get(6)?,
                owner_name: r.get(7)?,
                completed: r.get::<_, i32>(8)? != 0,
                source_message_id: r.get(9)?,
                source_excerpt: r.get(10)?,
                pushed_targets: serde_json::from_str(&pushed_str).unwrap_or_default(),
                created_at: r.get(12)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn update_todo_state(
        &self,
        todo_id: &str,
        completed: Option<bool>,
        new_title: Option<&str>,
    ) -> Result<ActionTodo> {
        if let Some(done) = completed {
            self.conn.execute(
                "UPDATE todos SET completed = ?1 WHERE todo_id = ?2",
                params![i32::from(done), todo_id],
            )?;
        }
        if let Some(t) = new_title {
            let trimmed = t.trim();
            if trimmed.is_empty() {
                return Err(WeSlackError::InvalidInput("待办标题不能为空".to_string()));
            }
            self.conn.execute(
                "UPDATE todos SET title = ?1 WHERE todo_id = ?2",
                params![trimmed, todo_id],
            )?;
        }
        self.get_todo(todo_id)
    }

    pub fn mark_todo_pushed(&self, todo_id: &str, target_label: &str) -> Result<ActionTodo> {
        let mut todo = self.get_todo(todo_id)?;
        if !todo.pushed_targets.iter().any(|t| t == target_label) {
            todo.pushed_targets.push(target_label.to_string());
            self.upsert_todo(&todo)?;
        }
        Ok(todo)
    }

    pub fn delete_todo(&self, todo_id: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM todos WHERE todo_id = ?1", params![todo_id])?;
        Ok(())
    }

    pub fn get_todo(&self, todo_id: &str) -> Result<ActionTodo> {
        let todos = self.list_todos(None)?;
        todos
            .into_iter()
            .find(|t| t.todo_id == todo_id)
            .ok_or_else(|| WeSlackError::InvalidInput(format!("未找到待办项 {}", todo_id)))
    }

    pub fn save_analysis_entry(&self, draft: &DraftAnalysisEntry) -> Result<AnalysisEntry> {
        let created_at = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string();
        let todos_json = serde_json::to_string(&draft.todos).unwrap_or_else(|_| "[]".into());
        let drafts_json = serde_json::to_string(&draft.drafts).unwrap_or_else(|_| "[]".into());
        let deep_json = serde_json::to_string(&draft.deep).unwrap_or_else(|_| "{}".into());
        self.conn.execute(
            "INSERT INTO analysis_entries(
                chat, created_at, raw, summary, todos_json, drafts_json, deep_json, engine_source, warning
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                draft.chat,
                created_at,
                draft.raw,
                draft.summary,
                todos_json,
                drafts_json,
                deep_json,
                draft.engine_source,
                draft.warning,
            ],
        )?;
        let id = self.conn.last_insert_rowid();
        self.get_analysis_entry(id)
    }

    pub fn get_analysis_entry(&self, id: i64) -> Result<AnalysisEntry> {
        self.conn
            .query_row(
                "SELECT id, chat, created_at, raw, summary, todos_json, drafts_json, deep_json, engine_source, warning
                 FROM analysis_entries WHERE id = ?1",
                params![id],
                map_analysis_entry_row,
            )
            .optional()?
            .ok_or_else(|| WeSlackError::InvalidInput(format!("未找到归档台账 #{}", id)))
    }

    /// 多词联合子串检索（兼容中英文数字版本号，转义 LIKE 通配符）。
    pub fn list_analysis_entries(&self, query: &str, limit: usize) -> Result<Vec<AnalysisEntry>> {
        let mut clauses: Vec<String> = Vec::new();
        let mut bind_vals: Vec<rusqlite::types::Value> = Vec::new();
        for term in query.split_whitespace() {
            let escaped = term
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_");
            let pattern = format!("%{}%", escaped);
            clauses.push(
                "(chat LIKE ? ESCAPE '\\' OR raw LIKE ? ESCAPE '\\' OR summary LIKE ? ESCAPE '\\' OR todos_json LIKE ? ESCAPE '\\' OR deep_json LIKE ? ESCAPE '\\')"
                    .to_string(),
            );
            for _ in 0..5 {
                bind_vals.push(rusqlite::types::Value::Text(pattern.clone()));
            }
        }
        let mut sql = String::from(
            "SELECT id, chat, created_at, raw, summary, todos_json, drafts_json, deep_json, engine_source, warning
             FROM analysis_entries",
        );
        if !clauses.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&clauses.join(" AND "));
        }
        sql.push_str(" ORDER BY id DESC LIMIT ?");
        bind_vals.push(rusqlite::types::Value::Integer(limit.clamp(1, 200) as i64));

        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(bind_vals), map_analysis_entry_row)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn delete_analysis_entry(&self, id: i64) -> Result<bool> {
        let changed = self
            .conn
            .execute("DELETE FROM analysis_entries WHERE id = ?1", params![id])?;
        Ok(changed > 0)
    }
}

fn map_analysis_entry_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<AnalysisEntry> {
    let todos_str: String = r.get(5)?;
    let drafts_str: String = r.get(6)?;
    let deep_str: String = r.get(7)?;
    Ok(AnalysisEntry {
        id: r.get(0)?,
        chat: r.get(1)?,
        created_at: r.get(2)?,
        raw: r.get(3)?,
        summary: r.get(4)?,
        todos: serde_json::from_str(&todos_str).unwrap_or_default(),
        drafts: serde_json::from_str(&drafts_str).unwrap_or_default(),
        deep: serde_json::from_str::<DeepBreakdown>(&deep_str).unwrap_or_default(),
        engine_source: r.get(8)?,
        warning: r.get(9)?,
        crm_quote: None,
    })
}

fn map_message_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<NormalizedMessage> {
    let deg_str: String = r.get(9)?;
    let degradation: DegradationKind =
        serde_json::from_value(serde_json::Value::String(deg_str)).unwrap_or_default();
    Ok(NormalizedMessage {
        message_id: r.get(0)?,
        session_id: r.get(1)?,
        session_title: r.get(2)?,
        sender_id: r.get(3)?,
        sender_name: r.get(4)?,
        timestamp: r.get(5)?,
        msg_type: r.get(6)?,
        display_text: r.get(7)?,
        segmented_terms: r.get(8)?,
        degradation,
        source_channel: r.get(10)?,
    })
}
