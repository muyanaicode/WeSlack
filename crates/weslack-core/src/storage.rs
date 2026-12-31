use crate::deep_analysis::DraftAnalysisEntry;
use crate::degrade::normalize_raw_message;
use crate::error::{Result, WeSlackError};
use crate::models::{
    ActionTodo, AgentChat, AgentChatTurn, AgentContextRef, AgentTask, AnalysisEntry, AnchorType,
    AppSettings, CandidateChannelHint, ChannelAnchor,
    ChannelBindOp, ChannelKind, ChatSession, CircleTier, ContactEntry, ContactMomentItem,
    DeepBreakdown, DegradationKind, HybridSearchHit, HybridSearchResponse, ImageOcrRecord,
    MaterialAsset, MaterialKind, MemoryEntityKind, MemoryFactClaim, MemoryProfile, MessageSpan,
    NormalizedMessage,
    PersonalAgentPersona, ProactiveItem, ProactiveKind, ProactivePriority, ProactiveSettings,
    ProactiveStatus, ProposedChannelDraft, RawChatMessage, SessionRoutingMode, ThreadClusterCard,
    TodoCategory, VirtualChannel, VisibilityLane, VoiceTranscriptRecord, WatchSubscription,
    TRIAGE_INBOX_CHANNEL_ID,
};
use crate::security::{ensure_secure_data_dir, write_secure_file_atomic};
use jieba_rs::Jieba;
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const SCHEMA_INIT_REV: &str = "2026-12-29-100x-brain-v1";
const MAX_IDLE_CONNS_PER_DB: usize = 8;
const MAX_VECTOR_CACHE_ENTRIES: usize = 2;
const DOMINANT_SENDER_CACHE_TTL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct DbFileKey {
    canonical_path: PathBuf,
    dev: u64,
    ino: u64,
}

fn db_file_key(path: &Path) -> Option<DbFileKey> {
    let meta = std::fs::metadata(path).ok()?;
    let canonical_path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    #[cfg(unix)]
    let (dev, ino) = {
        use std::os::unix::fs::MetadataExt;
        (meta.dev(), meta.ino())
    };
    #[cfg(not(unix))]
    let (dev, ino) = (0u64, meta.len());
    Some(DbFileKey {
        canonical_path,
        dev,
        ino,
    })
}

fn initialized_dbs() -> &'static Mutex<HashSet<DbFileKey>> {
    static CACHE: OnceLock<Mutex<HashSet<DbFileKey>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashSet::new()))
}

fn store_pool() -> &'static Mutex<HashMap<DbFileKey, Vec<HybridStore>>> {
    static POOL: OnceLock<Mutex<HashMap<DbFileKey, Vec<HybridStore>>>> = OnceLock::new();
    POOL.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct VectorCacheKey {
    file_key: Option<DbFileKey>,
    dim: usize,
    msg_count: i64,
    max_rowid: i64,
    wl_hash: u64,
    vector_rev: u64,
}

struct VectorMatrix {
    key: VectorCacheKey,
    dim: usize,
    rowids: Vec<i64>,
    /// Row-major contiguous embedding matrix of length `rowids.len() * dim`.
    data: Vec<f32>,
    last_used: Instant,
}

fn vector_matrix_cache() -> &'static Mutex<Vec<VectorMatrix>> {
    static CACHE: OnceLock<Mutex<Vec<VectorMatrix>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

type DominantSenderKey = (DbFileKey, usize, i64, i64, u64);
type DominantSenderVal = (Instant, Option<(String, String, usize)>);

fn dominant_sender_cache() -> &'static Mutex<HashMap<DominantSenderKey, DominantSenderVal>> {
    static CACHE: OnceLock<Mutex<HashMap<DominantSenderKey, DominantSenderVal>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 线程安全有界池化句柄：`Drop` 时校验事务已提交且文件 `(dev, ino)` 未变更后归还连接池。
pub struct PooledStore {
    inner: Option<HybridStore>,
}

impl Deref for PooledStore {
    type Target = HybridStore;
    fn deref(&self) -> &Self::Target {
        self.inner.as_ref().expect("pooled store active")
    }
}

impl DerefMut for PooledStore {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.inner.as_mut().expect("pooled store active")
    }
}

impl Drop for PooledStore {
    fn drop(&mut self) {
        let Some(store) = self.inner.take() else {
            return;
        };
        if !store.conn.is_autocommit() {
            return;
        }
        let Some(expected_key) = store.file_key.clone() else {
            return;
        };
        if db_file_key(&store.db_path).as_ref() != Some(&expected_key) {
            return;
        }
        if let Ok(mut pool) = store_pool().lock() {
            let bucket = pool.entry(expected_key).or_default();
            if bucket.len() < MAX_IDLE_CONNS_PER_DB {
                bucket.push(store);
            }
        }
    }
}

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
    let segmented = segment_for_fts(text);
    compute_local_embedding_with_terms(text, &segmented, dim)
}

fn compute_local_embedding_with_terms(text: &str, segmented_terms: &str, dim: usize) -> Vec<f32> {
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

    // 叠加 jieba 分词与双字特征哈希投影（复用已完成分词，避免重复切词）
    for term in segmented_terms.split_whitespace() {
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

#[inline]
fn parse_json_vec<T: serde::de::DeserializeOwned>(raw: &str) -> Vec<T> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "[]" {
        return Vec::new();
    }
    serde_json::from_str(trimmed).unwrap_or_default()
}

fn normalize_l2(vec: &mut [f32]) {
    let norm = vec.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm > 1e-6 {
        for v in vec.iter_mut() {
            *v /= norm;
        }
    }
}

fn cosine_similarity_blob(query: &[f32], blob: &[u8]) -> f32 {
    let dim = query.len();
    if dim == 0 || blob.len() != dim * 4 {
        return 0.0;
    }
    let mut sum = 0.0_f32;
    for (q, chunk) in query.iter().zip(blob.chunks_exact(4)) {
        let v = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        sum += q * v;
    }
    sum
}

#[inline]
fn dot_product_f32(a: &[f32], b: &[f32]) -> f32 {
    if let (Ok(ax), Ok(bx)) = (<&[f32; 64]>::try_from(a), <&[f32; 64]>::try_from(b)) {
        let mut s0 = 0.0_f32;
        let mut s1 = 0.0_f32;
        let mut s2 = 0.0_f32;
        let mut s3 = 0.0_f32;
        let mut i = 0;
        while i < 64 {
            s0 += ax[i] * bx[i];
            s1 += ax[i + 1] * bx[i + 1];
            s2 += ax[i + 2] * bx[i + 2];
            s3 += ax[i + 3] * bx[i + 3];
            i += 4;
        }
        return (s0 + s1) + (s2 + s3);
    }
    let n = a.len().min(b.len());
    let mut s0 = 0.0_f32;
    let mut s1 = 0.0_f32;
    let mut i = 0;
    while i + 2 <= n {
        s0 += a[i] * b[i];
        s1 += a[i + 1] * b[i + 1];
        i += 2;
    }
    if i < n {
        s0 += a[i] * b[i];
    }
    s0 + s1
}

/// 维持容量不超过 `cap` 的有序 Top-K（同分保留先出现的 rowid，与稳定排序完全等价），零额外堆分配。
#[inline]
fn push_top_k(top: &mut Vec<(i64, f32)>, cap: usize, rowid: i64, sim: f32) {
    if sim <= 0.05 || cap == 0 {
        return;
    }
    if top.len() == cap && sim <= top[cap - 1].1 {
        return;
    }
    let pos = top.partition_point(|item| item.1 >= sim);
    if pos < cap {
        if top.len() == cap {
            top.pop();
        }
        top.insert(pos, (rowid, sim));
    }
}

fn encode_f32_blob(vec: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(vec.len() * 4);
    for v in vec {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    bytes
}

pub struct HybridStore {
    conn: Connection,
    db_path: PathBuf,
    file_key: Option<DbFileKey>,
}

fn apply_connection_pragmas(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "PRAGMA busy_timeout = 5000;
         PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;
         PRAGMA cache_size = -64000;
         PRAGMA temp_store = MEMORY;
         PRAGMA mmap_size = 268435456;
         PRAGMA wal_autocheckpoint = 1000;",
    )?;
    Ok(())
}

impl HybridStore {
    /// 从按 `(canonical_path, dev, ino)` 隔离的有界空闲连接池获取可复用 `HybridStore`。
    pub fn open_pooled(db_path: &Path) -> Result<PooledStore> {
        if let Some(key) = db_file_key(db_path) {
            if let Ok(mut pool) = store_pool().lock() {
                if let Some(bucket) = pool.get_mut(&key) {
                    if let Some(store) = bucket.pop() {
                        if db_file_key(&store.db_path).as_ref() == Some(&key)
                            && store.conn.is_autocommit()
                        {
                            return Ok(PooledStore { inner: Some(store) });
                        }
                    }
                }
            }
        }
        let store = Self::open(db_path)?;
        Ok(PooledStore { inner: Some(store) })
    }

    pub fn open(db_path: &Path) -> Result<Self> {
        if let Some(parent) = db_path.parent() {
            if !parent.as_os_str().is_empty() {
                ensure_secure_data_dir(parent)?;
            }
        }
        let pre_key = db_file_key(db_path);
        let conn = Connection::open(db_path)?;
        apply_connection_pragmas(&conn)?;

        let already_initialized = if let Some(ref key) = pre_key {
            let cached = initialized_dbs()
                .lock()
                .map(|set| set.contains(key))
                .unwrap_or(false);
            if cached {
                // 防 inode 复用：O(1) PK 读取核验当前库确已完成本版本 schema 初始化
                conn.query_row(
                    "SELECT val FROM engine_meta WHERE key = 'weslack_schema_rev'",
                    [],
                    |r| r.get::<_, String>(0),
                )
                .ok()
                .as_deref()
                    == Some(SCHEMA_INIT_REV)
            } else {
                false
            }
        } else {
            false
        };

        let mut store = Self {
            conn,
            db_path: db_path.to_path_buf(),
            file_key: pre_key,
        };
        if !already_initialized {
            store.init_schema()?;
            #[cfg(unix)]
            if db_path.exists() {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(db_path, std::fs::Permissions::from_mode(0o600));
            }
            store.file_key = db_file_key(db_path);
            if let Some(ref key) = store.file_key {
                if let Ok(mut set) = initialized_dbs().lock() {
                    if set.len() > 256 {
                        set.clear();
                    }
                    set.insert(key.clone());
                }
            }
        }
        Ok(store)
    }

    pub(crate) fn cache_fingerprint(&self) -> (Option<PathBuf>, u64, u64, i64, i64, u64) {
        let (path, dev, ino) = match self.file_key.as_ref() {
            Some(k) => (Some(k.canonical_path.clone()), k.dev, k.ino),
            None => (None, 0, 0),
        };
        let msg_count: i64 = self
            .conn
            .query_row(
                "SELECT COALESCE(SUM(message_count), 0) FROM sessions",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let max_rowid: i64 = self
            .conn
            .query_row("SELECT COALESCE(MAX(rowid), 0) FROM messages", [], |r| r.get(0))
            .unwrap_or(0);
        let wl_hash = self.whitelist_hash();
        (path, dev, ino, msg_count, max_rowid, wl_hash)
    }

    fn whitelist_hash(&self) -> u64 {
        let mut xor_acc = 0u64;
        let mut sum_acc = 0u64;
        let mut count = 0u64;
        if let Ok(mut stmt) = self.conn.prepare_cached(
            "SELECT session_id FROM sessions WHERE whitelisted = 1 AND blacklisted = 0",
        ) {
            if let Ok(rows) = stmt.query_map([], |r| {
                let s = r.get_ref(0)?.as_str()?;
                let mut h: u64 = 0xcbf29ce484222325;
                for b in s.as_bytes() {
                    h ^= *b as u64;
                    h = h.wrapping_mul(0x100000001b3);
                }
                Ok(h)
            }) {
                for h in rows.flatten() {
                    xor_acc ^= h;
                    sum_acc = sum_acc.wrapping_add(h.rotate_left(17));
                    count = count.wrapping_add(1);
                }
            }
        }
        xor_acc ^ sum_acc.rotate_left(11) ^ count.wrapping_mul(0x9e3779b97f4a7c15)
    }

    fn vector_rev(&self) -> u64 {
        self.conn
            .query_row(
                "SELECT val FROM engine_meta WHERE key = 'vector_rev'",
                [],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .ok()
            .flatten()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0)
    }

    fn bump_vector_rev(&self) {
        let next = self.vector_rev().saturating_add(1);
        let _ = self.engine_set("vector_rev", &next.to_string());
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    pub fn raw_conn(&self) -> &Connection {
        &self.conn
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
                last_active_ts INTEGER NOT NULL DEFAULT 0,
                message_count INTEGER NOT NULL DEFAULT 0,
                agent_paused_until INTEGER NOT NULL DEFAULT 0,
                pause_reason TEXT NOT NULL DEFAULT ''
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
            );

            CREATE TABLE IF NOT EXISTS ingestion_cursors (
                session_id TEXT PRIMARY KEY,
                source_channel TEXT NOT NULL DEFAULT 'wechat_vault',
                last_msg_ts INTEGER NOT NULL DEFAULT 0,
                last_msg_id TEXT NOT NULL DEFAULT '',
                updated_at INTEGER NOT NULL DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS watch_subscriptions (
                sub_id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                intent_query TEXT NOT NULL,
                exclude_keywords TEXT NOT NULL DEFAULT '',
                scope_circles_json TEXT NOT NULL DEFAULT '[\"community_radar\",\"network_nurture\",\"prospect_followup\"]',
                notify_level TEXT NOT NULL DEFAULT 'p1_important',
                enabled INTEGER NOT NULL DEFAULT 1,
                hit_count INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS material_assets (
                asset_id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                kind TEXT NOT NULL DEFAULT 'snippet',
                file_path TEXT NOT NULL DEFAULT '',
                content_or_url TEXT NOT NULL DEFAULT '',
                tags TEXT NOT NULL DEFAULT '',
                embedding_blob BLOB NOT NULL,
                use_count INTEGER NOT NULL DEFAULT 0,
                last_used_ts INTEGER NOT NULL DEFAULT 0,
                updated_at INTEGER NOT NULL DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS proactive_items (
                item_id TEXT PRIMARY KEY,
                dedup_key TEXT NOT NULL UNIQUE,
                kind TEXT NOT NULL,
                circle TEXT NOT NULL,
                priority TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'pending',
                session_id TEXT NOT NULL,
                session_title TEXT NOT NULL,
                title TEXT NOT NULL,
                summary TEXT NOT NULL,
                evidence_excerpt TEXT NOT NULL DEFAULT '',
                suggested_reply TEXT NOT NULL DEFAULT '',
                matched_asset_ids_json TEXT NOT NULL DEFAULT '[]',
                subscription_id TEXT,
                due_at_ts INTEGER,
                remind_at_ts INTEGER,
                notified_at_ts INTEGER,
                created_at_ts INTEGER NOT NULL,
                updated_at_ts INTEGER NOT NULL,
                waiting_on TEXT NOT NULL DEFAULT 'owner'
            );

            CREATE INDEX IF NOT EXISTS idx_proactive_status_remind
                ON proactive_items(status, remind_at_ts);
            CREATE INDEX IF NOT EXISTS idx_proactive_session
                ON proactive_items(session_id, status);

            CREATE TABLE IF NOT EXISTS virtual_channels (
                channel_id TEXT PRIMARY KEY,
                slug TEXT NOT NULL UNIQUE,
                display_name TEXT NOT NULL,
                kind TEXT NOT NULL DEFAULT 'customer_deal',
                circle TEXT NOT NULL DEFAULT 'prospect_followup',
                primary_domain TEXT,
                crm_account_hint TEXT,
                summary_snapshot TEXT NOT NULL DEFAULT '',
                pinned INTEGER NOT NULL DEFAULT 0,
                archived INTEGER NOT NULL DEFAULT 0,
                unread_span_count INTEGER NOT NULL DEFAULT 0,
                last_active_ts INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL DEFAULT 0,
                updated_at INTEGER NOT NULL DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS channel_anchors (
                anchor_id TEXT PRIMARY KEY,
                channel_id TEXT NOT NULL,
                anchor_type TEXT NOT NULL,
                anchor_value TEXT NOT NULL,
                normalized_value TEXT NOT NULL,
                weight REAL NOT NULL DEFAULT 0.9,
                is_mutex INTEGER NOT NULL DEFAULT 1,
                source TEXT NOT NULL DEFAULT 'auto_extracted',
                hit_count INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL DEFAULT 0,
                UNIQUE(channel_id, anchor_type, normalized_value)
            );
            CREATE INDEX IF NOT EXISTS idx_channel_anchors_norm
                ON channel_anchors(normalized_value);

            CREATE TABLE IF NOT EXISTS message_spans (
                span_id TEXT PRIMARY KEY,
                channel_id TEXT NOT NULL,
                session_id TEXT NOT NULL,
                session_title TEXT NOT NULL,
                visibility_lane TEXT NOT NULL DEFAULT 'customer_facing',
                start_ts INTEGER NOT NULL,
                end_ts INTEGER NOT NULL,
                message_ids_json TEXT NOT NULL,
                message_count INTEGER NOT NULL,
                topic_headline TEXT NOT NULL DEFAULT '',
                extracted_domains_json TEXT NOT NULL DEFAULT '[]',
                extracted_people_json TEXT NOT NULL DEFAULT '[]',
                extracted_files_json TEXT NOT NULL DEFAULT '[]',
                has_call_boundary INTEGER NOT NULL DEFAULT 0,
                confidence REAL NOT NULL DEFAULT 0.5,
                bind_reason TEXT NOT NULL DEFAULT '',
                proposed_channel_json TEXT,
                candidate_channels_json TEXT NOT NULL DEFAULT '[]',
                manually_locked INTEGER NOT NULL DEFAULT 0,
                updated_at INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_message_spans_channel_ts
                ON message_spans(channel_id, end_ts DESC);
            CREATE INDEX IF NOT EXISTS idx_message_spans_session_ts
                ON message_spans(session_id, start_ts ASC);

            CREATE TABLE IF NOT EXISTS span_messages (
                message_id TEXT PRIMARY KEY,
                span_id TEXT NOT NULL,
                channel_id TEXT NOT NULL,
                session_id TEXT NOT NULL,
                timestamp INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_span_messages_channel_ts
                ON span_messages(channel_id, timestamp DESC);

            CREATE TABLE IF NOT EXISTS channel_bind_ops (
                op_id INTEGER PRIMARY KEY AUTOINCREMENT,
                op_kind TEXT NOT NULL,
                span_id TEXT NOT NULL,
                prev_channel_id TEXT NOT NULL,
                new_channel_id TEXT NOT NULL,
                created_channel_id TEXT,
                prev_manually_locked INTEGER NOT NULL DEFAULT 0,
                learned_anchor_ids_json TEXT NOT NULL DEFAULT '[]',
                split_child_span_id TEXT,
                created_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS agent_tasks (
                task_id TEXT PRIMARY KEY,
                created_ts INTEGER NOT NULL,
                updated_ts INTEGER NOT NULL,
                source_session_id TEXT NOT NULL DEFAULT '',
                source_session_title TEXT NOT NULL DEFAULT '',
                source_message_ids_json TEXT NOT NULL DEFAULT '[]',
                title TEXT NOT NULL,
                trigger_text TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'proposed',
                plan TEXT NOT NULL DEFAULT '',
                result TEXT NOT NULL DEFAULT '',
                agent_id TEXT NOT NULL DEFAULT 'claude',
                run_pid INTEGER
            );

            CREATE INDEX IF NOT EXISTS idx_agent_tasks_status
                ON agent_tasks(status, created_ts DESC);

            CREATE TABLE IF NOT EXISTS agent_chats (
                chat_id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                session_id TEXT NOT NULL DEFAULT '',
                session_title TEXT NOT NULL DEFAULT '',
                channel_id TEXT NOT NULL DEFAULT '',
                agent_id TEXT NOT NULL DEFAULT 'claude',
                session_ref TEXT NOT NULL DEFAULT '',
                status TEXT NOT NULL DEFAULT 'idle',
                last_preview TEXT NOT NULL DEFAULT '',
                turn_count INTEGER NOT NULL DEFAULT 0,
                created_ts INTEGER NOT NULL,
                updated_ts INTEGER NOT NULL,
                focus_json TEXT NOT NULL DEFAULT '{}'
            );
            CREATE INDEX IF NOT EXISTS idx_agent_chats_updated
                ON agent_chats(updated_ts DESC);

            CREATE TABLE IF NOT EXISTS agent_chat_turns (
                turn_id TEXT PRIMARY KEY,
                chat_id TEXT NOT NULL,
                seq INTEGER NOT NULL,
                role TEXT NOT NULL,
                agent_id TEXT NOT NULL DEFAULT '',
                content TEXT NOT NULL DEFAULT '',
                status TEXT NOT NULL DEFAULT 'done',
                context_refs_json TEXT NOT NULL DEFAULT '[]',
                run_pid INTEGER,
                created_ts INTEGER NOT NULL,
                updated_ts INTEGER NOT NULL,
                UNIQUE(chat_id, seq)
            );
            CREATE INDEX IF NOT EXISTS idx_agent_chat_turns_chat
                ON agent_chat_turns(chat_id, seq ASC);

            CREATE TABLE IF NOT EXISTS voice_transcripts (
                message_id TEXT PRIMARY KEY,
                session_id TEXT NOT NULL,
                duration_ms INTEGER NOT NULL DEFAULT 0,
                wav_path TEXT NOT NULL DEFAULT '',
                transcript TEXT NOT NULL,
                engine TEXT NOT NULL,
                created_ts INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_voice_transcripts_session
                ON voice_transcripts(session_id, created_ts DESC);

            CREATE TABLE IF NOT EXISTS memory_profiles (
                memory_id TEXT PRIMARY KEY,
                kind TEXT NOT NULL,
                title TEXT NOT NULL,
                subtitle TEXT NOT NULL DEFAULT '',
                circle TEXT NOT NULL DEFAULT 'customer_delivery',
                summary TEXT NOT NULL DEFAULT '',
                key_facts_json TEXT NOT NULL DEFAULT '[]',
                commitments_json TEXT NOT NULL DEFAULT '[]',
                preferences_json TEXT NOT NULL DEFAULT '[]',
                linked_session_ids_json TEXT NOT NULL DEFAULT '[]',
                linked_channel_id TEXT,
                workspace_path TEXT,
                recent_files_json TEXT NOT NULL DEFAULT '[]',
                pinned INTEGER NOT NULL DEFAULT 0,
                manual_notes TEXT NOT NULL DEFAULT '',
                conflict_alerts_json TEXT NOT NULL DEFAULT '[]',
                recent_moments_json TEXT NOT NULL DEFAULT '[]',
                source_count INTEGER NOT NULL DEFAULT 0,
                updated_ts INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_memory_profiles_kind_updated
                ON memory_profiles(kind, pinned DESC, updated_ts DESC);

            CREATE TABLE IF NOT EXISTS image_ocr_records (
                message_id TEXT PRIMARY KEY,
                session_id TEXT NOT NULL,
                image_path TEXT NOT NULL DEFAULT '',
                extracted_text TEXT NOT NULL,
                engine TEXT NOT NULL,
                created_ts INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_image_ocr_session
                ON image_ocr_records(session_id, created_ts DESC);

            CREATE TABLE IF NOT EXISTS contact_moments (
                tid TEXT PRIMARY KEY,
                contact_id TEXT NOT NULL,
                contact_name TEXT NOT NULL,
                circle TEXT NOT NULL DEFAULT 'network_nurture',
                timestamp INTEGER NOT NULL DEFAULT 0,
                time_str TEXT NOT NULL DEFAULT '',
                content TEXT NOT NULL,
                links_json TEXT NOT NULL DEFAULT '[]'
            );
            CREATE INDEX IF NOT EXISTS idx_contact_moments_contact_ts
                ON contact_moments(contact_id, timestamp DESC);

            CREATE TABLE IF NOT EXISTS memory_facts (
                fact_id TEXT PRIMARY KEY,
                memory_id TEXT NOT NULL,
                category TEXT NOT NULL,
                claim_text TEXT NOT NULL,
                normalized_val TEXT NOT NULL DEFAULT '',
                source_msg_id TEXT NOT NULL DEFAULT '',
                source_session_id TEXT NOT NULL DEFAULT '',
                source_ts INTEGER NOT NULL DEFAULT 0,
                status TEXT NOT NULL DEFAULT 'active',
                superseded_by TEXT,
                updated_at_ts INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_memory_facts_mem_cat
                ON memory_facts(memory_id, category, status, source_ts DESC);

            CREATE TABLE IF NOT EXISTS daily_briefs (
                brief_id TEXT PRIMARY KEY,
                date_key TEXT NOT NULL,
                mode TEXT NOT NULL,
                proactive_rev INTEGER NOT NULL DEFAULT 0,
                payload_json TEXT NOT NULL,
                generated_at_ts INTEGER NOT NULL,
                UNIQUE(date_key, mode)
            );",
        )?;

        self.ensure_session_columns()?;
        self.ensure_agent_task_columns()?;
        self.ensure_agent_chat_columns()?;
        self.ensure_proactive_item_columns()?;
        self.ensure_memory_profile_columns()?;
        self.ensure_builtin_triage_channel()?;
        self.conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_messages_timestamp
                ON messages(timestamp DESC);
             CREATE INDEX IF NOT EXISTS idx_messages_sender_session
                ON messages(sender_id, sender_name, session_id);
             CREATE INDEX IF NOT EXISTS idx_messages_session_ts_id
                ON messages(session_id, timestamp DESC, message_id DESC);
             CREATE INDEX IF NOT EXISTS idx_messages_source_channel
                ON messages(source_channel, message_id);
             CREATE INDEX IF NOT EXISTS idx_proactive_status_priority_created
                ON proactive_items(status, priority, created_at_ts DESC);
             CREATE INDEX IF NOT EXISTS idx_span_messages_span_id
                ON span_messages(span_id);
             CREATE INDEX IF NOT EXISTS idx_agent_tasks_status_updated
                ON agent_tasks(status, updated_ts DESC, created_ts DESC);
             CREATE INDEX IF NOT EXISTS idx_memory_profiles_pinned_updated
                ON memory_profiles(pinned DESC, updated_ts DESC);
             CREATE INDEX IF NOT EXISTS idx_memory_profiles_kind_updated_v2
                ON memory_profiles(kind, updated_ts DESC);
             CREATE INDEX IF NOT EXISTS idx_todos_session_completed
                ON todos(session_id, completed ASC, created_at DESC);
             CREATE INDEX IF NOT EXISTS idx_todos_completed_created
                ON todos(completed ASC, created_at DESC);
             CREATE INDEX IF NOT EXISTS idx_todos_source_msg
                ON todos(source_message_id);
             CREATE TRIGGER IF NOT EXISTS trg_messages_after_insert_cnt
                AFTER INSERT ON messages
                BEGIN
                    UPDATE sessions SET message_count = message_count + 1 WHERE session_id = NEW.session_id;
                END;
             CREATE TRIGGER IF NOT EXISTS trg_messages_after_delete_cnt
                AFTER DELETE ON messages
                BEGIN
                    UPDATE sessions SET message_count = MAX(0, message_count - 1) WHERE session_id = OLD.session_id;
                END;",
        )?;
        // 一次性回填 sessions.message_count 缓存列（随后由上述触发器原子增量维护）
        self.conn.execute(
            "UPDATE sessions
             SET message_count = COALESCE((
                 SELECT COUNT(*) FROM messages m WHERE m.session_id = sessions.session_id
             ), 0)",
            [],
        )?;
        crate::ops_engine::init_ops_schema(&self.conn)?;
        crate::intel_graph::init_graph_schema(&self.conn)?;
        crate::ai_metering::init_metering_schema(&self.conn)?;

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
        self.engine_set("weslack_schema_rev", SCHEMA_INIT_REV)?;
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
                write_secure_file_atomic(&cfg_path, json_str.as_bytes())?;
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
        self.bump_vector_rev();

        let mut settings = self.load_settings()?;
        settings.embedding_dim = new_dim;
        self.save_settings(&settings)?;
        Ok(rows.len())
    }

    fn ensure_agent_task_columns(&self) -> Result<()> {
        let mut cols = HashSet::new();
        {
            let mut stmt = self.conn.prepare("PRAGMA table_info(agent_tasks)")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
            for name in rows.flatten() {
                cols.insert(name);
            }
        }
        if !cols.contains("agent_id") {
            self.conn.execute(
                "ALTER TABLE agent_tasks ADD COLUMN agent_id TEXT NOT NULL DEFAULT 'claude'",
                [],
            )?;
        }
        Ok(())
    }

    fn ensure_memory_profile_columns(&self) -> Result<()> {
        let mut cols = HashSet::new();
        {
            let mut stmt = self.conn.prepare("PRAGMA table_info(memory_profiles)")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
            for name in rows.flatten() {
                cols.insert(name);
            }
        }
        if !cols.contains("conflict_alerts_json") {
            self.conn.execute(
                "ALTER TABLE memory_profiles ADD COLUMN conflict_alerts_json TEXT NOT NULL DEFAULT '[]'",
                [],
            )?;
        }
        if !cols.contains("recent_moments_json") {
            self.conn.execute(
                "ALTER TABLE memory_profiles ADD COLUMN recent_moments_json TEXT NOT NULL DEFAULT '[]'",
                [],
            )?;
        }
        Ok(())
    }

    fn ensure_session_columns(&self) -> Result<()> {
        let mut cols = HashSet::new();
        {
            let mut stmt = self.conn.prepare("PRAGMA table_info(sessions)")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
            for name in rows.flatten() {
                cols.insert(name);
            }
        }
        if !cols.contains("circle") {
            self.conn.execute(
                "ALTER TABLE sessions ADD COLUMN circle TEXT NOT NULL DEFAULT 'customer_delivery'",
                [],
            )?;
        }
        if !cols.contains("proactive_muted") {
            self.conn.execute(
                "ALTER TABLE sessions ADD COLUMN proactive_muted INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
        }
        if !cols.contains("routing_mode") {
            self.conn.execute(
                "ALTER TABLE sessions ADD COLUMN routing_mode TEXT NOT NULL DEFAULT 'auto'",
                [],
            )?;
        }
        if !cols.contains("bound_channel_id") {
            self.conn.execute(
                "ALTER TABLE sessions ADD COLUMN bound_channel_id TEXT",
                [],
            )?;
        }
        if !cols.contains("agent_paused_until") {
            self.conn.execute(
                "ALTER TABLE sessions ADD COLUMN agent_paused_until INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
        }
        if !cols.contains("pause_reason") {
            self.conn.execute(
                "ALTER TABLE sessions ADD COLUMN pause_reason TEXT NOT NULL DEFAULT ''",
                [],
            )?;
        }
        if !cols.contains("message_count") {
            self.conn.execute(
                "ALTER TABLE sessions ADD COLUMN message_count INTEGER NOT NULL DEFAULT 0",
                [],
            )?;
        }
        Ok(())
    }

    fn ensure_agent_chat_columns(&self) -> Result<()> {
        let mut cols = HashSet::new();
        {
            let mut stmt = self.conn.prepare("PRAGMA table_info(agent_chats)")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
            for name in rows.flatten() {
                cols.insert(name);
            }
        }
        if !cols.contains("focus_json") {
            self.conn.execute(
                "ALTER TABLE agent_chats ADD COLUMN focus_json TEXT NOT NULL DEFAULT '{}'",
                [],
            )?;
        }
        Ok(())
    }

    fn ensure_proactive_item_columns(&self) -> Result<()> {
        let mut cols = HashSet::new();
        {
            let mut stmt = self.conn.prepare("PRAGMA table_info(proactive_items)")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
            for name in rows.flatten() {
                cols.insert(name);
            }
        }
        if !cols.contains("waiting_on") {
            self.conn.execute(
                "ALTER TABLE proactive_items ADD COLUMN waiting_on TEXT NOT NULL DEFAULT 'owner'",
                [],
            )?;
        }
        Ok(())
    }

    pub fn set_session_agent_pause(
        &self,
        session_id: &str,
        paused_until_ts: i64,
        reason: &str,
    ) -> Result<()> {
        let changed = self.conn.execute(
            "UPDATE sessions SET agent_paused_until = ?1, pause_reason = ?2 WHERE session_id = ?3",
            params![paused_until_ts.max(0), reason.trim(), session_id.trim()],
        )?;
        if changed == 0 {
            return Err(WeSlackError::InvalidInput(format!("未找到会话 {}", session_id)));
        }
        let _ = self.bump_proactive_rev();
        Ok(())
    }

    pub fn get_chat_focus(&self, chat_id: &str) -> Result<String> {
        let focus = self
            .conn
            .query_row(
                "SELECT focus_json FROM agent_chats WHERE chat_id = ?1 LIMIT 1",
                params![chat_id.trim()],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        Ok(focus
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "{}".to_string()))
    }

    pub fn save_chat_focus(&self, chat_id: &str, focus_json: &str) -> Result<()> {
        let clean = if focus_json.trim().is_empty() {
            "{}"
        } else {
            focus_json.trim()
        };
        self.conn.execute(
            "UPDATE agent_chats SET focus_json = ?1 WHERE chat_id = ?2",
            params![clean, chat_id.trim()],
        )?;
        Ok(())
    }

    pub fn latest_non_ack_owner_reply_ts(&self, session_id: &str) -> Result<i64> {
        let owners = crate::personal_brain::resolve_owner_identities(self);
        let mut stmt = self.conn.prepare(
            "SELECT sender_id, sender_name, timestamp, display_text FROM messages
             WHERE session_id = ?1 ORDER BY timestamp DESC, rowid DESC LIMIT 60",
        )?;
        let rows = stmt.query_map(params![session_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        for row in rows.flatten() {
            let (sid, sname, ts, text) = row;
            if crate::personal_brain::is_owner_speaker(&sid, &sname, &owners)
                && !crate::agent_tasks::is_pure_courtesy_ack(&text)
            {
                return Ok(ts);
            }
        }
        Ok(0)
    }

    fn ensure_builtin_triage_channel(&self) -> Result<()> {
        let now_ts = chrono::Utc::now().timestamp();
        self.conn.execute(
            "INSERT OR IGNORE INTO virtual_channels(
                channel_id, slug, display_name, kind, circle, primary_domain,
                crm_account_hint, summary_snapshot, pinned, archived, unread_span_count,
                last_active_ts, created_at, updated_at
             ) VALUES (?1, 'triage-inbox', '待归属收件箱', 'triage_inbox', 'prospect_followup',
                       NULL, NULL, '暂存低置信度与待确认新建的客户域名话轮，避免跨客户串台。',
                       1, 0, 0, 0, ?2, ?2)",
            params![TRIAGE_INBOX_CHANNEL_ID, now_ts],
        )?;
        Ok(())
    }

    pub fn set_session_routing(
        &self,
        session_id: &str,
        routing_mode: SessionRoutingMode,
        bound_channel_id: Option<&str>,
    ) -> Result<ChatSession> {
        let changed = self.conn.execute(
            "UPDATE sessions SET routing_mode = ?1, bound_channel_id = ?2 WHERE session_id = ?3",
            params![routing_mode.as_str(), bound_channel_id, session_id],
        )?;
        if changed == 0 {
            return Err(WeSlackError::InvalidInput(format!("未找到会话 {}", session_id)));
        }
        let _ = self.bump_proactive_rev();
        self.get_session(session_id)?
            .ok_or_else(|| WeSlackError::InvalidInput(format!("未找到会话 {}", session_id)))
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
        let inferred = CircleTier::infer_from_session(title, is_group, participant_count);
        self.conn.execute(
            "INSERT INTO sessions(session_id, title, is_group, participant_count, whitelisted, blacklisted, circle, proactive_muted)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0)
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
                inferred.as_str(),
            ],
        )?;
        Ok(())
    }

    pub fn set_session_circle(
        &self,
        session_id: &str,
        circle: CircleTier,
        proactive_muted: Option<bool>,
    ) -> Result<ChatSession> {
        let changed = match proactive_muted {
            Some(muted) => self.conn.execute(
                "UPDATE sessions SET circle = ?1, proactive_muted = ?2 WHERE session_id = ?3",
                params![circle.as_str(), i32::from(muted), session_id],
            )?,
            None => self.conn.execute(
                "UPDATE sessions SET circle = ?1 WHERE session_id = ?2",
                params![circle.as_str(), session_id],
            )?,
        };
        if changed == 0 {
            return Err(WeSlackError::InvalidInput(format!("未找到会话 {}", session_id)));
        }
        let _ = self.bump_proactive_rev();
        self.get_session(session_id)?
            .ok_or_else(|| WeSlackError::InvalidInput(format!("未找到会话 {}", session_id)))
    }

    pub fn get_session(&self, session_id: &str) -> Result<Option<ChatSession>> {
        let row = self
            .conn
            .prepare_cached(
                "SELECT s.session_id, s.title, s.is_group, s.participant_count,
                        s.whitelisted, s.blacklisted, s.last_message_preview, s.last_active_ts,
                        s.message_count AS msg_cnt,
                        s.circle, s.proactive_muted, s.routing_mode, s.bound_channel_id,
                        s.agent_paused_until, s.pause_reason
                 FROM sessions s
                 WHERE s.session_id = ?1",
            )?
            .query_row(params![session_id], map_session_row)
            .optional()?;
        Ok(row)
    }

    /// 家人与至亲圈层本机隐私硬闸：物理阻断外发至任何外部业务系统（CRM / 云洞察 / 飞书 / Notion）。
    pub fn ensure_session_allows_external_sync(&self, session_id: &str) -> Result<()> {
        if let Some(session) = self.get_session(session_id)? {
            if !session.circle.allows_external_business_sync() {
                return Err(WeSlackError::InvalidInput(
                    "家人与至亲圈层受本机隐私锁保护，禁止同步至外部业务系统".to_string(),
                ));
            }
        }
        Ok(())
    }

    /// 当粘贴深析台账标题匹配本机已标记为「家人与至亲」的会话时，同样阻断外部业务同步。
    pub fn ensure_chat_title_allows_external_sync(&self, chat_title: &str) -> Result<()> {
        let trimmed = chat_title.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        let matched: Option<String> = self
            .conn
            .query_row(
                "SELECT circle FROM sessions WHERE title = ?1 LIMIT 1",
                params![trimmed],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(circle_str) = matched {
            if !CircleTier::from_str_lossy(&circle_str).allows_external_business_sync() {
                return Err(WeSlackError::InvalidInput(
                    "家人与至亲圈层受本机隐私锁保护，禁止同步至外部业务系统".to_string(),
                ));
            }
        }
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
        let mut stmt = self.conn.prepare_cached(
            "SELECT s.session_id, s.title, s.is_group, s.participant_count,
                    s.whitelisted, s.blacklisted, s.last_message_preview, s.last_active_ts,
                    s.message_count AS msg_cnt, s.circle, s.proactive_muted,
                    s.routing_mode, s.bound_channel_id, s.agent_paused_until, s.pause_reason
             FROM sessions s
             ORDER BY s.whitelisted DESC, s.last_active_ts DESC, s.session_id ASC",
        )?;
        let rows = stmt.query_map([], map_session_row)?;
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

    /// 读取某会话最近 N 条消息（按时间正序返回），供本地智能体对话拼装上下文。
    pub fn get_recent_session_messages(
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
             ORDER BY timestamp DESC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![session_id, limit.clamp(1, 500) as i64], map_message_row)?;
        let mut out: Vec<NormalizedMessage> = rows.collect::<std::result::Result<Vec<_>, _>>()?;
        out.reverse();
        Ok(out)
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
        let active_session_filter = session_filter.filter(|s| !s.is_empty());
        if !terms.is_empty() {
            let fts_expr = terms
                .iter()
                .map(|t| format!("\"{}\"", t.replace('"', "")))
                .collect::<Vec<_>>()
                .join(" OR ");
            if let Some(sid) = active_session_filter {
                let mut stmt = self.conn.prepare_cached(
                    "SELECT f.rowid
                     FROM messages_fts f
                     INNER JOIN messages m ON m.rowid = f.rowid
                     INNER JOIN sessions s ON s.session_id = m.session_id
                     WHERE messages_fts MATCH ?1
                       AND s.whitelisted = 1 AND s.blacklisted = 0
                       AND m.session_id = ?2
                     ORDER BY bm25(messages_fts) ASC
                     LIMIT ?3",
                )?;
                let rowids = stmt.query_map(
                    params![fts_expr, sid, candidate_limit as i64],
                    |r| r.get::<_, i64>(0),
                )?;
                for (idx, rowid_res) in rowids.enumerate() {
                    bm25_ranks.insert(rowid_res?, idx + 1);
                }
            } else {
                let mut stmt = self.conn.prepare_cached(
                    "SELECT f.rowid
                     FROM messages_fts f
                     INNER JOIN messages m ON m.rowid = f.rowid
                     INNER JOIN sessions s ON s.session_id = m.session_id
                     WHERE messages_fts MATCH ?1
                       AND s.whitelisted = 1 AND s.blacklisted = 0
                     ORDER BY bm25(messages_fts) ASC
                     LIMIT ?2",
                )?;
                let rowids = stmt.query_map(
                    params![fts_expr, candidate_limit as i64],
                    |r| r.get::<_, i64>(0),
                )?;
                for (idx, rowid_res) in rowids.enumerate() {
                    bm25_ranks.insert(rowid_res?, idx + 1);
                }
            }
        }

        // 2. 向量余弦相似度召回（全局查走紧凑连续矩阵缓存；单会话走零拷贝 BLOB 直扫）
        let dim = self.locked_embedding_dim()?;
        let query_vec = compute_local_embedding_with_terms(trimmed, &segmented_query, dim);
        let mut vec_scored: Vec<(i64, f32)> = Vec::with_capacity(candidate_limit);
        if let Some(sid) = active_session_filter {
            let mut stmt = self.conn.prepare_cached(
                "SELECT m.rowid, m.embedding_blob
                 FROM messages m
                 INNER JOIN sessions s ON s.session_id = m.session_id
                 WHERE s.whitelisted = 1 AND s.blacklisted = 0
                   AND m.session_id = ?1",
            )?;
            let mut rows = stmt.query(params![sid])?;
            while let Some(r) = rows.next()? {
                let rowid: i64 = r.get(0)?;
                let blob = r.get_ref(1)?.as_blob().unwrap_or(&[]);
                let sim = cosine_similarity_blob(&query_vec, blob);
                push_top_k(&mut vec_scored, candidate_limit, rowid, sim);
            }
        } else {
            let msg_count: i64 = self
                .conn
                .query_row(
                    "SELECT COALESCE(SUM(message_count), 0) FROM sessions",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            let max_rowid: i64 = self
                .conn
                .query_row("SELECT COALESCE(MAX(rowid), 0) FROM messages", [], |r| r.get(0))
                .unwrap_or(0);
            let cache_key = VectorCacheKey {
                file_key: self.file_key.clone(),
                dim,
                msg_count,
                max_rowid,
                wl_hash: self.whitelist_hash(),
                vector_rev: self.vector_rev(),
            };

            let mut used_cache = false;
            if cache_key.file_key.is_some() {
                if let Ok(mut guard) = vector_matrix_cache().lock() {
                    if let Some(mat) = guard.iter_mut().find(|m| m.key == cache_key) {
                        mat.last_used = Instant::now();
                        let mat_dim = mat.dim;
                        let data = &mat.data;
                        let rowids = &mat.rowids;
                        let mut offset = 0;
                        for &rowid in rowids {
                            let sim = dot_product_f32(&query_vec, &data[offset..offset + mat_dim]);
                            push_top_k(&mut vec_scored, candidate_limit, rowid, sim);
                            offset += mat_dim;
                        }
                        used_cache = true;
                    }
                }
            }

            if !used_cache {
                let mut rowids = Vec::with_capacity((msg_count.max(0) as usize).min(100_000));
                let mut data = Vec::with_capacity(rowids.capacity().saturating_mul(dim));
                let mut stmt = self.conn.prepare_cached(
                    "SELECT m.rowid, m.embedding_blob
                     FROM messages m
                     INNER JOIN sessions s ON s.session_id = m.session_id
                     WHERE s.whitelisted = 1 AND s.blacklisted = 0
                     ORDER BY m.rowid ASC",
                )?;
                let mut rows = stmt.query([])?;
                while let Some(r) = rows.next()? {
                    let rowid: i64 = r.get(0)?;
                    let blob = r.get_ref(1)?.as_blob().unwrap_or(&[]);
                    if blob.len() == dim * 4 {
                        rowids.push(rowid);
                        for chunk in blob.chunks_exact(4) {
                            data.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
                        }
                    }
                }
                let mut offset = 0;
                for &rowid in &rowids {
                    let sim = dot_product_f32(&query_vec, &data[offset..offset + dim]);
                    push_top_k(&mut vec_scored, candidate_limit, rowid, sim);
                    offset += dim;
                }
                if cache_key.file_key.is_some() {
                    if let Ok(mut guard) = vector_matrix_cache().lock() {
                        guard.retain(|m| m.key.file_key != cache_key.file_key);
                        if guard.len() >= MAX_VECTOR_CACHE_ENTRIES {
                            if let Some((evict_idx, _)) = guard
                                .iter()
                                .enumerate()
                                .min_by_key(|(_, m)| m.last_used)
                            {
                                guard.remove(evict_idx);
                            }
                        }
                        guard.push(VectorMatrix {
                            key: cache_key,
                            dim,
                            rowids,
                            data,
                            last_used: Instant::now(),
                        });
                    }
                }
            }
        }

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

        // 4. 单次批量水合 Top-K 消息（消除 K 次单行往返）
        let mut msgs_by_rowid: HashMap<i64, NormalizedMessage> = HashMap::with_capacity(fused.len());
        if !fused.is_empty() {
            let placeholders = vec!["?"; fused.len()].join(",");
            let sql = format!(
                "SELECT rowid, message_id, session_id, session_title, sender_id, sender_name,
                        timestamp, msg_type, display_text, segmented_terms, degradation, source_channel
                 FROM messages WHERE rowid IN ({placeholders})"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let params_iter = fused.iter().map(|(rowid, _, _, _)| *rowid);
            let rows = stmt.query_map(rusqlite::params_from_iter(params_iter), |r| {
                let rowid: i64 = r.get(0)?;
                let deg_str: String = r.get(10)?;
                let degradation: DegradationKind =
                    serde_json::from_value(serde_json::Value::String(deg_str)).unwrap_or_default();
                Ok((
                    rowid,
                    NormalizedMessage {
                        message_id: r.get(1)?,
                        session_id: r.get(2)?,
                        session_title: r.get(3)?,
                        sender_id: r.get(4)?,
                        sender_name: r.get(5)?,
                        timestamp: r.get(6)?,
                        msg_type: r.get(7)?,
                        display_text: r.get(8)?,
                        segmented_terms: r.get(9)?,
                        degradation,
                        source_channel: r.get(11)?,
                    },
                ))
            })?;
            for pair in rows {
                let (rid, msg) = pair?;
                msgs_by_rowid.insert(rid, msg);
            }
        }

        let mut hits = Vec::with_capacity(fused.len());
        for (rowid, rrf_score, bm25_rank, vector_rank) in fused {
            if let Some(msg) = msgs_by_rowid.remove(&rowid) {
                let matched_snippet = msg.display_text.clone();
                hits.push(HybridSearchHit {
                    message: msg,
                    bm25_rank,
                    vector_rank,
                    rrf_score: (rrf_score * 10000.0).round() / 10000.0,
                    matched_snippet,
                });
            }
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

    /// 找出跨会话出现最广的发送者（本机只有一个「我」：微信账号本人在所有会话里都出现）。
    ///
    /// 用于在用户没手动配置别名时判定「哪些消息是我方发的」。只读聚合，返回
    /// `(sender_id, sender_name, 出现会话数)`，按会话覆盖数降序；样本太少时返回 `None`，
    /// 宁可漏判也不误把客户当自己人。
    pub fn dominant_sender_identity(
        &self,
        min_sessions: usize,
    ) -> Result<Option<(String, String, usize)>> {
        let min_s = min_sessions.max(1);
        let cache_key = self.file_key.clone().map(|fk| {
            let msg_count: i64 = self
                .conn
                .query_row(
                    "SELECT COALESCE(SUM(message_count), 0) FROM sessions",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            let max_rowid: i64 = self
                .conn
                .query_row("SELECT COALESCE(MAX(rowid), 0) FROM messages", [], |r| r.get(0))
                .unwrap_or(0);
            (fk, min_s, msg_count, max_rowid, self.whitelist_hash())
        });
        if let Some(ref key) = cache_key {
            if let Ok(guard) = dominant_sender_cache().lock() {
                if let Some((ts, val)) = guard.get(key) {
                    if ts.elapsed() < DOMINANT_SENDER_CACHE_TTL {
                        return Ok(val.clone());
                    }
                }
            }
        }
        let mut stmt = self.conn.prepare_cached(
            "SELECT m.sender_id, m.sender_name, COUNT(DISTINCT m.session_id) AS s
             FROM messages m
             INNER JOIN sessions s2 ON s2.session_id = m.session_id
             WHERE s2.whitelisted = 1 AND s2.blacklisted = 0
               AND TRIM(m.sender_id) != '' AND TRIM(m.sender_name) != ''
             GROUP BY m.sender_id, m.sender_name
             HAVING s >= ?1
             ORDER BY s DESC, COUNT(*) DESC
             LIMIT 1",
        )?;
        let mut rows = stmt.query(params![min_s as i64])?;
        let found = if let Some(row) = rows.next()? {
            Some((row.get(0)?, row.get(1)?, row.get(2)?))
        } else {
            None
        };
        if let Some(key) = cache_key {
            if let Ok(mut guard) = dominant_sender_cache().lock() {
                if guard.len() > 64 {
                    guard.clear();
                }
                guard.insert(key, (Instant::now(), found.clone()));
            }
        }
        Ok(found)
    }

    pub fn total_whitelisted_messages(&self) -> Result<usize> {
        let count: i64 = self.conn.query_row(
            "SELECT COALESCE(SUM(message_count), 0) FROM sessions
             WHERE whitelisted = 1 AND blacklisted = 0",
            [],
            |r| r.get(0),
        )?;
        Ok(count.max(0) as usize)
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
        let todo = self
            .conn
            .prepare_cached(
                "SELECT t.todo_id, t.session_id, t.session_title, t.title, t.category,
                        t.due_hint, t.amount_hint, t.owner_name, t.completed,
                        t.source_message_id, t.source_excerpt, t.pushed_targets_json, t.created_at
                 FROM todos t
                 INNER JOIN sessions s ON s.session_id = t.session_id
                 WHERE s.whitelisted = 1 AND s.blacklisted = 0 AND t.todo_id = ?1
                 LIMIT 1",
            )?
            .query_row(params![todo_id], |r| {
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
            })
            .optional()?;
        todo.ok_or_else(|| WeSlackError::InvalidInput(format!("未找到待办项 {}", todo_id)))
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

    pub fn current_proactive_rev(&self) -> Result<u64> {
        Ok(self
            .engine_get("proactive_rev")?
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0))
    }

    pub fn bump_proactive_rev(&self) -> Result<u64> {
        let next = self.current_proactive_rev()?.saturating_add(1);
        self.engine_set("proactive_rev", &next.to_string())?;
        Ok(next)
    }

    pub fn load_proactive_settings(&self) -> Result<ProactiveSettings> {
        match self.engine_get("proactive_settings")? {
            Some(raw) => serde_json::from_str::<ProactiveSettings>(&raw)
                .map_err(|e| WeSlackError::StorageIo(format!("主动守护配置解析失败: {}", e))),
            None => Ok(ProactiveSettings::default()),
        }
    }

    pub fn save_proactive_settings(&self, cfg: &ProactiveSettings) -> Result<()> {
        let json = serde_json::to_string_pretty(cfg)
            .map_err(|e| WeSlackError::StorageIo(e.to_string()))?;
        self.engine_set("proactive_settings", &json)?;
        let _ = self.bump_proactive_rev();
        Ok(())
    }

    pub fn get_ingestion_cursor(&self, session_id: &str) -> Result<Option<(i64, String)>> {
        let row = self
            .conn
            .query_row(
                "SELECT last_msg_ts, last_msg_id FROM ingestion_cursors WHERE session_id = ?1",
                params![session_id],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?;
        Ok(row)
    }

    pub fn set_ingestion_cursor(
        &self,
        session_id: &str,
        source_channel: &str,
        last_msg_ts: i64,
        last_msg_id: &str,
    ) -> Result<()> {
        let now_ts = chrono::Utc::now().timestamp();
        self.conn.execute(
            "INSERT INTO ingestion_cursors(session_id, source_channel, last_msg_ts, last_msg_id, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(session_id) DO UPDATE SET
               source_channel = excluded.source_channel,
               last_msg_ts = MAX(ingestion_cursors.last_msg_ts, excluded.last_msg_ts),
               last_msg_id = excluded.last_msg_id,
               updated_at = excluded.updated_at",
            params![session_id, source_channel, last_msg_ts, last_msg_id, now_ts],
        )?;
        Ok(())
    }

    pub fn get_session_messages_since(
        &self,
        session_id: &str,
        since_ts: i64,
        limit: usize,
    ) -> Result<Vec<NormalizedMessage>> {
        self.ensure_session_whitelisted(session_id)?;
        let mut stmt = self.conn.prepare(
            "SELECT message_id, session_id, session_title, sender_id, sender_name,
                    timestamp, msg_type, display_text, segmented_terms, degradation, source_channel
             FROM messages
             WHERE session_id = ?1 AND timestamp > ?2
             ORDER BY timestamp ASC
             LIMIT ?3",
        )?;
        let rows = stmt.query_map(
            params![session_id, since_ts, limit.clamp(1, 500) as i64],
            map_message_row,
        )?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn list_subscriptions(&self) -> Result<Vec<WatchSubscription>> {
        let mut stmt = self.conn.prepare(
            "SELECT sub_id, name, intent_query, exclude_keywords, scope_circles_json,
                    notify_level, enabled, hit_count, created_at
             FROM watch_subscriptions
             ORDER BY enabled DESC, created_at DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            let scopes_raw: String = r.get(4)?;
            let scopes: Vec<CircleTier> = serde_json::from_str(&scopes_raw).unwrap_or_else(|_| {
                vec![
                    CircleTier::CommunityRadar,
                    CircleTier::NetworkNurture,
                    CircleTier::ProspectFollowup,
                ]
            });
            Ok(WatchSubscription {
                sub_id: r.get(0)?,
                name: r.get(1)?,
                intent_query: r.get(2)?,
                exclude_keywords: r.get(3)?,
                scope_circles: scopes,
                notify_level: r.get(5)?,
                enabled: r.get::<_, i32>(6)? != 0,
                hit_count: r.get::<_, i64>(7)? as usize,
                created_at: r.get(8)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn upsert_subscription(&self, sub: &WatchSubscription) -> Result<WatchSubscription> {
        if sub.name.trim().is_empty() || sub.intent_query.trim().is_empty() {
            return Err(WeSlackError::InvalidInput(
                "关注订阅名称与意图关键词均不能为空".to_string(),
            ));
        }
        let scopes_json = serde_json::to_string(&sub.scope_circles).unwrap_or_else(|_| {
            "[\"community_radar\",\"network_nurture\",\"prospect_followup\"]".to_string()
        });
        self.conn.execute(
            "INSERT INTO watch_subscriptions(
                sub_id, name, intent_query, exclude_keywords, scope_circles_json,
                notify_level, enabled, hit_count, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(sub_id) DO UPDATE SET
                name = excluded.name,
                intent_query = excluded.intent_query,
                exclude_keywords = excluded.exclude_keywords,
                scope_circles_json = excluded.scope_circles_json,
                notify_level = excluded.notify_level,
                enabled = excluded.enabled",
            params![
                sub.sub_id,
                sub.name.trim(),
                sub.intent_query.trim(),
                sub.exclude_keywords.trim(),
                scopes_json,
                sub.notify_level,
                i32::from(sub.enabled),
                sub.hit_count as i64,
                sub.created_at,
            ],
        )?;
        let _ = self.bump_proactive_rev();
        self.list_subscriptions()?
            .into_iter()
            .find(|s| s.sub_id == sub.sub_id)
            .ok_or_else(|| WeSlackError::StorageIo("保存关注订阅失败".into()))
    }

    pub fn delete_subscription(&self, sub_id: &str) -> Result<bool> {
        let changed = self.conn.execute(
            "DELETE FROM watch_subscriptions WHERE sub_id = ?1",
            params![sub_id],
        )?;
        if changed > 0 {
            let _ = self.bump_proactive_rev();
        }
        Ok(changed > 0)
    }

    pub fn increment_subscription_hit(&self, sub_id: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE watch_subscriptions SET hit_count = hit_count + 1 WHERE sub_id = ?1",
            params![sub_id],
        )?;
        Ok(())
    }

    pub fn upsert_material(&self, asset: &MaterialAsset) -> Result<MaterialAsset> {
        if asset.title.trim().is_empty() {
            return Err(WeSlackError::InvalidInput("资料标题不能为空".to_string()));
        }
        let dim = self.locked_embedding_dim().unwrap_or(64);
        let semantic_text = format!(
            "{} {} {} {}",
            asset.title, asset.tags, asset.content_or_url, asset.file_path
        );
        let emb = compute_local_embedding(&semantic_text, dim);
        let now_ts = chrono::Utc::now().timestamp();
        self.conn.execute(
            "INSERT INTO material_assets(
                asset_id, title, kind, file_path, content_or_url, tags,
                embedding_blob, use_count, last_used_ts, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(asset_id) DO UPDATE SET
                title = excluded.title,
                kind = excluded.kind,
                file_path = excluded.file_path,
                content_or_url = excluded.content_or_url,
                tags = excluded.tags,
                embedding_blob = excluded.embedding_blob,
                updated_at = excluded.updated_at",
            params![
                asset.asset_id,
                asset.title.trim(),
                asset.kind.as_str(),
                asset.file_path.trim(),
                asset.content_or_url.trim(),
                asset.tags.trim(),
                encode_f32_blob(&emb),
                asset.use_count as i64,
                asset.last_used_ts,
                if asset.updated_at > 0 { asset.updated_at } else { now_ts },
            ],
        )?;
        let _ = self.bump_proactive_rev();
        self.get_material(&asset.asset_id)?
            .ok_or_else(|| WeSlackError::StorageIo("保存随手资料失败".into()))
    }

    pub fn get_material(&self, asset_id: &str) -> Result<Option<MaterialAsset>> {
        let row = self
            .conn
            .query_row(
                "SELECT asset_id, title, kind, file_path, content_or_url, tags,
                        use_count, last_used_ts, updated_at
                 FROM material_assets WHERE asset_id = ?1",
                params![asset_id],
                map_material_row,
            )
            .optional()?;
        Ok(row)
    }

    pub fn delete_material(&self, asset_id: &str) -> Result<bool> {
        let changed = self
            .conn
            .execute("DELETE FROM material_assets WHERE asset_id = ?1", params![asset_id])?;
        if changed > 0 {
            let _ = self.bump_proactive_rev();
        }
        Ok(changed > 0)
    }

    pub fn record_material_used(&self, asset_id: &str) -> Result<MaterialAsset> {
        let now_ts = chrono::Utc::now().timestamp();
        let changed = self.conn.execute(
            "UPDATE material_assets SET use_count = use_count + 1, last_used_ts = ?1 WHERE asset_id = ?2",
            params![now_ts, asset_id],
        )?;
        if changed == 0 {
            return Err(WeSlackError::InvalidInput(format!("未找到资料条目 {}", asset_id)));
        }
        self.get_material(asset_id)?
            .ok_or_else(|| WeSlackError::InvalidInput(format!("未找到资料条目 {}", asset_id)))
    }

    pub fn list_materials(&self, query: &str, limit: usize) -> Result<Vec<MaterialAsset>> {
        let dim = self.locked_embedding_dim().unwrap_or(64);
        let trimmed = query.trim();
        let mut stmt = self.conn.prepare(
            "SELECT asset_id, title, kind, file_path, content_or_url, tags,
                    use_count, last_used_ts, updated_at, embedding_blob
             FROM material_assets
             ORDER BY use_count DESC, updated_at DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            let asset = map_material_row(r)?;
            let blob: Vec<u8> = r.get(9)?;
            Ok((asset, blob))
        })?;
        let mut items: Vec<(MaterialAsset, Vec<u8>)> = rows.collect::<std::result::Result<Vec<_>, _>>()?;
        if trimmed.is_empty() {
            items.truncate(limit.clamp(1, 200));
            return Ok(items.into_iter().map(|(a, _)| a).collect());
        }

        let q_lower = trimmed.to_lowercase();
        let q_terms: Vec<String> = segment_for_fts(&q_lower)
            .split_whitespace()
            .map(str::to_string)
            .collect();
        let q_vec = compute_local_embedding(trimmed, dim);

        let mut scored: Vec<(f32, MaterialAsset)> = items
            .into_iter()
            .filter_map(|(asset, blob)| {
                let hay = format!(
                    "{} {} {} {}",
                    asset.title, asset.tags, asset.content_or_url, asset.file_path
                )
                .to_lowercase();
                let mut kw_score = 0.0_f32;
                if hay.contains(&q_lower) {
                    kw_score += 2.0;
                }
                for term in &q_terms {
                    if term.chars().count() >= 2 && hay.contains(term.as_str()) {
                        kw_score += 0.65;
                    }
                }
                let vec_sim = cosine_similarity_blob(&q_vec, &blob).max(0.0);
                let total = kw_score + vec_sim;
                if kw_score > 0.0 || vec_sim >= 0.35 {
                    Some((total, asset))
                } else {
                    None
                }
            })
            .collect();
        scored.sort_by(|a, b| {
            b.0.partial_cmp(&a.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.1.use_count.cmp(&a.1.use_count))
        });
        scored.truncate(limit.clamp(1, 200));
        Ok(scored.into_iter().map(|(_, a)| a).collect())
    }

    pub fn match_materials_for_context(&self, text: &str, top_k: usize) -> Result<Vec<MaterialAsset>> {
        let matched = self.list_materials(text, top_k)?;
        Ok(matched)
    }

    /// 只读扫描指定本地目录（最多 2 层深度），将常见对外文档/图片登记为可秒找秒发的随手资料索引。
    pub fn scan_material_directory(&self, dir_path: &Path, max_files: usize) -> Result<usize> {
        if !dir_path.exists() || !dir_path.is_dir() {
            return Err(WeSlackError::InvalidInput(format!(
                "资料目录不存在或不可读: {}",
                dir_path.display()
            )));
        }
        let allowed_exts = ["pdf", "docx", "pptx", "xlsx", "csv", "png", "jpg", "jpeg", "md", "txt"];
        let mut stack: Vec<(PathBuf, usize)> = vec![(dir_path.to_path_buf(), 0)];
        let mut indexed = 0usize;
        let cap = max_files.clamp(1, 100);

        while let Some((cur, depth)) = stack.pop() {
            if indexed >= cap {
                break;
            }
            let Ok(entries) = std::fs::read_dir(&cur) else {
                continue;
            };
            for entry in entries.flatten() {
                if indexed >= cap {
                    break;
                }
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with('.') {
                    continue;
                }
                if path.is_dir() {
                    if depth < 1 {
                        stack.push((path, depth + 1));
                    }
                    continue;
                }
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|s| s.to_lowercase())
                    .unwrap_or_default();
                if !allowed_exts.contains(&ext.as_str()) {
                    continue;
                }
                let canonical = std::fs::canonicalize(&path).unwrap_or(path);
                let path_str = canonical.to_string_lossy().to_string();
                let mut hasher = Sha256::new();
                hasher.update(path_str.as_bytes());
                let digest = hasher.finalize();
                let id_hex: String = digest[..8].iter().map(|b| format!("{:02x}", b)).collect();
                let stem = canonical
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("未命名资料")
                    .to_string();
                let parent_tag = canonical
                    .parent()
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string();
                let mtime = std::fs::metadata(&canonical)
                    .ok()
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or_else(|| chrono::Utc::now().timestamp());

                let asset = MaterialAsset {
                    asset_id: format!("mat-file-{}", id_hex),
                    title: stem.clone(),
                    kind: MaterialKind::File,
                    file_path: path_str,
                    content_or_url: format!("您好，这是为您准备的《{}》，请查收，有任何问题随时沟通。", stem),
                    tags: format!("{} {}", ext, parent_tag).trim().to_string(),
                    use_count: 0,
                    last_used_ts: 0,
                    updated_at: mtime,
                };
                self.upsert_material(&asset)?;
                indexed += 1;
            }
        }
        Ok(indexed)
    }

    pub fn upsert_proactive_item(
        &self,
        item: &ProactiveItem,
        matched_asset_ids: &[String],
    ) -> Result<bool> {
        let existing: Option<String> = self
            .conn
            .query_row(
                "SELECT item_id FROM proactive_items WHERE dedup_key = ?1",
                params![item.dedup_key],
                |r| r.get(0),
            )
            .optional()?;
        if existing.is_some() {
            return Ok(false);
        }
        let ids_json = serde_json::to_string(matched_asset_ids).unwrap_or_else(|_| "[]".into());
        self.conn.execute(
            "INSERT INTO proactive_items(
                item_id, dedup_key, kind, circle, priority, status,
                session_id, session_title, title, summary, evidence_excerpt,
                suggested_reply, matched_asset_ids_json, subscription_id,
                due_at_ts, remind_at_ts, notified_at_ts, created_at_ts, updated_at_ts, waiting_on
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)",
            params![
                item.item_id,
                item.dedup_key,
                item.kind.as_str(),
                item.circle.as_str(),
                item.priority.as_str(),
                item.status.as_str(),
                item.session_id,
                item.session_title,
                item.title,
                item.summary,
                item.evidence_excerpt,
                item.suggested_reply,
                ids_json,
                item.subscription_id,
                item.due_at_ts,
                item.remind_at_ts,
                item.notified_at_ts,
                item.created_at_ts,
                item.updated_at_ts,
                if item.waiting_on.trim().is_empty() { "owner" } else { item.waiting_on.trim() },
            ],
        )?;
        let _ = self.bump_proactive_rev();
        Ok(true)
    }

    pub fn list_proactive_items(
        &self,
        circle_filter: Option<CircleTier>,
        include_resolved: bool,
        limit: usize,
    ) -> Result<Vec<ProactiveItem>> {
        let clamped_limit = limit.clamp(1, 5000) as i64;
        let mut pairs: Vec<(ProactiveItem, Vec<String>)> = Vec::new();
        let mut unique_asset_ids: Vec<String> = Vec::new();
        let mut seen_asset_ids: HashSet<String> = HashSet::new();

        if circle_filter.is_none() && !include_resolved {
            let mut stmt = self.conn.prepare_cached(
                "SELECT item_id, dedup_key, kind, circle, priority, status,
                        session_id, session_title, title, summary, evidence_excerpt,
                        suggested_reply, matched_asset_ids_json, subscription_id,
                        due_at_ts, remind_at_ts, notified_at_ts, created_at_ts, updated_at_ts, waiting_on
                 FROM proactive_items
                 WHERE status IN ('pending', 'notified', 'snoozed')
                 ORDER BY CASE priority WHEN 'p0_urgent' THEN 0 WHEN 'p1_important' THEN 1 ELSE 2 END ASC,
                          COALESCE(notified_at_ts, remind_at_ts, created_at_ts) DESC
                 LIMIT ?1",
            )?;
            let raw_rows = stmt.query_map(params![clamped_limit], map_proactive_row)?;
            for pair in raw_rows {
                let (item, asset_ids) = pair?;
                for aid in &asset_ids {
                    if !aid.is_empty() && seen_asset_ids.insert(aid.clone()) {
                        unique_asset_ids.push(aid.clone());
                    }
                }
                pairs.push((item, asset_ids));
            }
        } else {
            let mut sql = String::from(
                "SELECT item_id, dedup_key, kind, circle, priority, status,
                        session_id, session_title, title, summary, evidence_excerpt,
                        suggested_reply, matched_asset_ids_json, subscription_id,
                        due_at_ts, remind_at_ts, notified_at_ts, created_at_ts, updated_at_ts, waiting_on
                 FROM proactive_items WHERE 1=1",
            );
            let mut bind_vals: Vec<rusqlite::types::Value> = Vec::new();
            if let Some(circle) = circle_filter {
                sql.push_str(" AND circle = ?");
                bind_vals.push(rusqlite::types::Value::Text(circle.as_str().to_string()));
            }
            if !include_resolved {
                sql.push_str(" AND status IN ('pending', 'notified', 'snoozed')");
            }
            sql.push_str(
                " ORDER BY CASE priority WHEN 'p0_urgent' THEN 0 WHEN 'p1_important' THEN 1 ELSE 2 END ASC,
                           COALESCE(notified_at_ts, remind_at_ts, created_at_ts) DESC
                  LIMIT ?",
            );
            bind_vals.push(rusqlite::types::Value::Integer(clamped_limit));

            let mut stmt = self.conn.prepare(&sql)?;
            let raw_rows = stmt.query_map(rusqlite::params_from_iter(bind_vals), map_proactive_row)?;
            for pair in raw_rows {
                let (item, asset_ids) = pair?;
                for aid in &asset_ids {
                    if !aid.is_empty() && seen_asset_ids.insert(aid.clone()) {
                        unique_asset_ids.push(aid.clone());
                    }
                }
                pairs.push((item, asset_ids));
            }
        }

        let mut materials_map: HashMap<String, MaterialAsset> = HashMap::new();
        for chunk in unique_asset_ids.chunks(500) {
            let placeholders = vec!["?"; chunk.len()].join(",");
            let m_sql = format!(
                "SELECT asset_id, title, kind, file_path, content_or_url, tags,
                        use_count, last_used_ts, updated_at
                 FROM material_assets WHERE asset_id IN ({placeholders})"
            );
            let mut m_stmt = self.conn.prepare(&m_sql)?;
            let m_rows = m_stmt.query_map(rusqlite::params_from_iter(chunk.iter()), map_material_row)?;
            for asset in m_rows.flatten() {
                materials_map.insert(asset.asset_id.clone(), asset);
            }
        }

        let mut out = Vec::with_capacity(pairs.len());
        for (mut item, asset_ids) in pairs {
            let mut materials = Vec::new();
            for aid in asset_ids {
                if let Some(asset) = materials_map.get(&aid) {
                    materials.push(asset.clone());
                }
            }
            item.matched_materials = materials;
            out.push(item);
        }
        Ok(out)
    }

    /// 只读 dedup_key（下行桥在落本地状态前先确认是否公司待批卡，避免先改后调接口产生假办妥）。
    pub fn proactive_item_dedup_key(&self, item_id: &str) -> Result<Option<String>> {
        let key = self
            .conn
            .query_row(
                "SELECT dedup_key FROM proactive_items WHERE item_id = ?1 LIMIT 1",
                params![item_id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(key)
    }

    pub fn update_proactive_item_status(
        &self,
        item_id: &str,
        status: ProactiveStatus,
        snooze_until: Option<i64>,
    ) -> Result<ProactiveItem> {
        let now_ts = chrono::Utc::now().timestamp();
        let changed = match snooze_until {
            Some(ts) => self.conn.execute(
                "UPDATE proactive_items SET status = ?1, remind_at_ts = ?2, updated_at_ts = ?3 WHERE item_id = ?4",
                params![status.as_str(), ts, now_ts, item_id],
            )?,
            None => self.conn.execute(
                "UPDATE proactive_items SET status = ?1, updated_at_ts = ?2 WHERE item_id = ?3",
                params![status.as_str(), now_ts, item_id],
            )?,
        };
        if changed == 0 {
            return Err(WeSlackError::InvalidInput(format!("未找到主动简报条目 {}", item_id)));
        }
        let _ = self.bump_proactive_rev();
        let (mut item, asset_ids) = self
            .conn
            .query_row(
                "SELECT item_id, dedup_key, kind, circle, priority, status,
                        session_id, session_title, title, summary, evidence_excerpt,
                        suggested_reply, matched_asset_ids_json, subscription_id,
                        due_at_ts, remind_at_ts, notified_at_ts, created_at_ts, updated_at_ts, waiting_on
                 FROM proactive_items WHERE item_id = ?1 LIMIT 1",
                params![item_id],
                map_proactive_row,
            )
            .map_err(|_| WeSlackError::InvalidInput(format!("未找到主动简报条目 {}", item_id)))?;
        let mut materials = Vec::new();
        for aid in asset_ids {
            if let Ok(Some(asset)) = self.get_material(&aid) {
                materials.push(asset);
            }
        }
        item.matched_materials = materials;
        Ok(item)
    }

    /// 当我方在会话发出后续消息时，自动将此前待回复/待履约条目静默消警为 `auto_resolved`。
    pub fn auto_resolve_session_items_before(
        &self,
        session_id: &str,
        outbound_ts: i64,
    ) -> Result<usize> {
        let now_ts = chrono::Utc::now().timestamp();
        let changed = self.conn.execute(
            "UPDATE proactive_items
             SET status = 'auto_resolved', updated_at_ts = ?1
             WHERE session_id = ?2
               AND status IN ('pending', 'notified', 'snoozed')
               AND kind IN ('family_care', 'order_or_service', 'followup_nudge')
               AND created_at_ts <= ?3",
            params![now_ts, session_id, outbound_ts],
        )?;
        if changed > 0 {
            let _ = self.bump_proactive_rev();
        }
        Ok(changed)
    }

    pub fn due_proactive_items(&self, now_ts: i64) -> Result<Vec<ProactiveItem>> {
        let mut stmt = self.conn.prepare(
            "SELECT item_id, dedup_key, kind, circle, priority, status,
                    session_id, session_title, title, summary, evidence_excerpt,
                    suggested_reply, matched_asset_ids_json, subscription_id,
                    due_at_ts, remind_at_ts, notified_at_ts, created_at_ts, updated_at_ts, waiting_on
             FROM proactive_items
             WHERE status IN ('pending', 'snoozed')
               AND (
                    (remind_at_ts IS NOT NULL AND remind_at_ts <= ?1)
                    OR (status = 'pending' AND priority = 'p0_urgent' AND notified_at_ts IS NULL)
               )
             ORDER BY CASE priority WHEN 'p0_urgent' THEN 0 WHEN 'p1_important' THEN 1 ELSE 2 END ASC,
                      COALESCE(remind_at_ts, created_at_ts) ASC
             LIMIT 50",
        )?;
        let rows = stmt.query_map(params![now_ts], map_proactive_row)?;
        let mut out = Vec::new();
        for pair in rows {
            let (item, _) = pair?;
            out.push(item);
        }
        Ok(out)
    }

    pub fn mark_proactive_items_notified(&self, item_ids: &[String], now_ts: i64) -> Result<()> {
        for id in item_ids {
            self.conn.execute(
                "UPDATE proactive_items
                 SET status = 'notified', notified_at_ts = ?1, updated_at_ts = ?1
                 WHERE item_id = ?2 AND status IN ('pending', 'snoozed')",
                params![now_ts, id],
            )?;
        }
        if !item_ids.is_empty() {
            let _ = self.bump_proactive_rev();
        }
        Ok(())
    }

    pub fn last_session_notified_ts(&self, session_id: &str) -> Result<Option<i64>> {
        let ts: Option<i64> = self
            .conn
            .query_row(
                "SELECT MAX(notified_at_ts) FROM proactive_items WHERE session_id = ?1 AND notified_at_ts IS NOT NULL",
                params![session_id],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        Ok(ts)
    }

    /// 返回 `(P0 数, 真正待处理数)`。
    ///
    /// 总数字段是用户顶栏唯一的「还有多少事等我」信号，必须可行动：
    /// - 排除 `p2_digest`（好友保温等摘要，不产生任何动作）；
    /// - 排除超过 7 天未处理的陈旧项（已由 `archive_stale_proactive_items` 兜底归档）；
    /// 否则历史积压会把数字顶到几百，用户直接忽略整个提醒系统。
    pub fn open_proactive_counts(&self) -> Result<(usize, usize)> {
        // 公司待批卡（company-run:）真源在工厂，不参与 7 天陈旧过滤（否则老运行在列表里但顶栏漏计）。
        let actionable_filter = "status IN ('pending', 'notified', 'snoozed')
               AND priority != 'p2_digest'
               AND (created_at_ts >= ?1 OR dedup_key LIKE 'company-run:%' OR dedup_key LIKE 'cloud-approval:%' OR dedup_key LIKE 'decision-ledger:%')";
        let cutoff = chrono::Utc::now().timestamp() - 7 * 24 * 3600;
        let total: i64 = self.conn.query_row(
            &format!("SELECT COUNT(*) FROM proactive_items WHERE {actionable_filter}"),
            params![cutoff],
            |r| r.get(0),
        )?;
        let p0: i64 = self.conn.query_row(
            &format!(
                "SELECT COUNT(*) FROM proactive_items WHERE {actionable_filter} AND priority = 'p0_urgent'"
            ),
            params![cutoff],
            |r| r.get(0),
        )?;
        Ok((p0.max(0) as usize, total.max(0) as usize))
    }

    pub fn upsert_virtual_channel(&self, ch: &VirtualChannel) -> Result<VirtualChannel> {
        self.conn.execute(
            "INSERT INTO virtual_channels(
                channel_id, slug, display_name, kind, circle, primary_domain,
                crm_account_hint, summary_snapshot, pinned, archived, unread_span_count,
                last_active_ts, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
             ON CONFLICT(channel_id) DO UPDATE SET
               display_name = excluded.display_name,
               kind = excluded.kind,
               circle = excluded.circle,
               primary_domain = COALESCE(excluded.primary_domain, virtual_channels.primary_domain),
               crm_account_hint = COALESCE(excluded.crm_account_hint, virtual_channels.crm_account_hint),
               summary_snapshot = CASE WHEN excluded.summary_snapshot <> '' THEN excluded.summary_snapshot ELSE virtual_channels.summary_snapshot END,
               pinned = excluded.pinned,
               archived = excluded.archived,
               last_active_ts = MAX(virtual_channels.last_active_ts, excluded.last_active_ts),
               updated_at = excluded.updated_at",
            params![
                ch.channel_id,
                ch.slug,
                ch.display_name,
                ch.kind.as_str(),
                ch.circle.as_str(),
                ch.primary_domain,
                ch.crm_account_hint,
                ch.summary_snapshot,
                i32::from(ch.pinned),
                i32::from(ch.archived),
                ch.unread_span_count as i64,
                ch.last_active_ts,
                ch.created_at,
                ch.updated_at,
            ],
        )?;
        let _ = self.bump_proactive_rev();
        self.get_virtual_channel(&ch.channel_id)?
            .ok_or_else(|| WeSlackError::StorageIo(format!("写入频道 {} 失败", ch.channel_id)))
    }

    pub fn get_virtual_channel(&self, channel_id: &str) -> Result<Option<VirtualChannel>> {
        let row = self
            .conn
            .query_row(
                "SELECT c.channel_id, c.slug, c.display_name, c.kind, c.circle,
                        c.primary_domain, c.crm_account_hint, c.summary_snapshot,
                        c.pinned, c.archived, c.unread_span_count,
                        MAX(c.last_active_ts, COALESCE((SELECT MAX(s.end_ts) FROM message_spans s WHERE s.channel_id = c.channel_id), 0)),
                        c.created_at, c.updated_at,
                        (SELECT COUNT(*) FROM message_spans s WHERE s.channel_id = c.channel_id) AS span_cnt
                 FROM virtual_channels c
                 WHERE c.channel_id = ?1",
                params![channel_id],
                map_virtual_channel_row,
            )
            .optional()?;
        match row {
            Some(mut ch) => {
                ch.anchors = self.list_channel_anchors(&ch.channel_id)?;
                Ok(Some(ch))
            }
            None => Ok(None),
        }
    }

    pub fn list_virtual_channels(&self) -> Result<Vec<VirtualChannel>> {
        let all_anchors = self.list_all_channel_anchors()?;
        let mut by_channel: HashMap<String, Vec<ChannelAnchor>> = HashMap::new();
        for a in all_anchors {
            by_channel.entry(a.channel_id.clone()).or_default().push(a);
        }

        let mut stmt = self.conn.prepare_cached(
            "SELECT c.channel_id, c.slug, c.display_name, c.kind, c.circle,
                    c.primary_domain, c.crm_account_hint, c.summary_snapshot,
                    c.pinned, c.archived, c.unread_span_count,
                    MAX(c.last_active_ts, COALESCE(agg.max_end_ts, 0)) AS active_ts,
                    c.created_at, c.updated_at,
                    COALESCE(agg.span_cnt, 0) AS span_cnt
             FROM virtual_channels c
             LEFT JOIN (
                 SELECT channel_id, MAX(end_ts) AS max_end_ts, COUNT(*) AS span_cnt
                 FROM message_spans
                 GROUP BY channel_id
             ) agg ON agg.channel_id = c.channel_id
             WHERE c.archived = 0
             ORDER BY
               CASE c.kind
                 WHEN 'triage_inbox' THEN 0
                 WHEN 'customer_deal' THEN 1
                 WHEN 'partner_ops' THEN 2
                 WHEN 'topic_radar' THEN 3
                 WHEN 'family_private' THEN 4
                 ELSE 5
               END ASC,
               c.pinned DESC,
               active_ts DESC,
               c.display_name ASC",
        )?;
        let rows = stmt.query_map([], map_virtual_channel_row)?;
        let mut out = Vec::new();
        for item in rows {
            let mut ch = item?;
            ch.anchors = by_channel.remove(&ch.channel_id).unwrap_or_default();
            out.push(ch);
        }
        Ok(out)
    }

    pub fn delete_virtual_channel(&self, channel_id: &str) -> Result<bool> {
        if channel_id == TRIAGE_INBOX_CHANNEL_ID {
            return Err(WeSlackError::InvalidInput("内置待归属收件箱不可删除".to_string()));
        }
        self.conn.execute(
            "DELETE FROM channel_anchors WHERE channel_id = ?1",
            params![channel_id],
        )?;
        let changed = self.conn.execute(
            "DELETE FROM virtual_channels WHERE channel_id = ?1",
            params![channel_id],
        )?;
        let _ = self.bump_proactive_rev();
        Ok(changed > 0)
    }

    pub fn upsert_channel_anchor(&self, anchor: &ChannelAnchor) -> Result<ChannelAnchor> {
        self.conn.execute(
            "INSERT INTO channel_anchors(
                anchor_id, channel_id, anchor_type, anchor_value, normalized_value,
                weight, is_mutex, source, hit_count, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(channel_id, anchor_type, normalized_value) DO UPDATE SET
               anchor_value = excluded.anchor_value,
               weight = MAX(channel_anchors.weight, excluded.weight),
               is_mutex = excluded.is_mutex,
               source = CASE WHEN channel_anchors.source = 'user_confirmed' THEN 'user_confirmed' ELSE excluded.source END",
            params![
                anchor.anchor_id,
                anchor.channel_id,
                anchor.anchor_type.as_str(),
                anchor.anchor_value,
                anchor.normalized_value,
                anchor.weight,
                i32::from(anchor.is_mutex),
                anchor.source,
                anchor.hit_count as i64,
                anchor.created_at,
            ],
        )?;
        let saved = self.conn.query_row(
            "SELECT anchor_id, channel_id, anchor_type, anchor_value, normalized_value,
                    weight, is_mutex, source, hit_count, created_at
             FROM channel_anchors
             WHERE channel_id = ?1 AND anchor_type = ?2 AND normalized_value = ?3",
            params![
                anchor.channel_id,
                anchor.anchor_type.as_str(),
                anchor.normalized_value,
            ],
            map_channel_anchor_row,
        )?;
        let _ = self.bump_proactive_rev();
        Ok(saved)
    }

    pub fn delete_channel_anchor(&self, anchor_id: &str) -> Result<bool> {
        let changed = self.conn.execute(
            "DELETE FROM channel_anchors WHERE anchor_id = ?1",
            params![anchor_id],
        )?;
        let _ = self.bump_proactive_rev();
        Ok(changed > 0)
    }

    pub fn list_channel_anchors(&self, channel_id: &str) -> Result<Vec<ChannelAnchor>> {
        let mut stmt = self.conn.prepare(
            "SELECT anchor_id, channel_id, anchor_type, anchor_value, normalized_value,
                    weight, is_mutex, source, hit_count, created_at
             FROM channel_anchors
             WHERE channel_id = ?1
             ORDER BY weight DESC, created_at ASC",
        )?;
        let rows = stmt.query_map(params![channel_id], map_channel_anchor_row)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn list_all_channel_anchors(&self) -> Result<Vec<ChannelAnchor>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT anchor_id, channel_id, anchor_type, anchor_value, normalized_value,
                    weight, is_mutex, source, hit_count, created_at
             FROM channel_anchors
             ORDER BY weight DESC, created_at ASC",
        )?;
        let rows = stmt.query_map([], map_channel_anchor_row)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn list_locked_span_message_ids(&self, session_id: &str) -> Result<HashSet<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT message_ids_json FROM message_spans
             WHERE session_id = ?1 AND manually_locked = 1",
        )?;
        let rows = stmt.query_map(params![session_id], |r| r.get::<_, String>(0))?;
        let mut set = HashSet::new();
        for raw in rows.flatten() {
            if let Ok(ids) = serde_json::from_str::<Vec<String>>(&raw) {
                for id in ids {
                    set.insert(id);
                }
            }
        }
        Ok(set)
    }

    /// 替换单个会话的自动话轮切片（manually_locked = 0），严格保留所有人工裁决切片。
    pub fn replace_session_auto_spans(
        &mut self,
        session_id: &str,
        auto_spans: &[MessageSpan],
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM span_messages
             WHERE span_id IN (SELECT span_id FROM message_spans WHERE session_id = ?1 AND manually_locked = 0)",
            params![session_id],
        )?;
        tx.execute(
            "DELETE FROM message_spans WHERE session_id = ?1 AND manually_locked = 0",
            params![session_id],
        )?;

        for span in auto_spans {
            insert_span_tx(&tx, span)?;
        }
        tx.commit()?;
        let _ = self.bump_proactive_rev();
        Ok(())
    }

    pub fn get_message_span(&self, span_id: &str) -> Result<Option<MessageSpan>> {
        let row = self
            .conn
            .query_row(
                "SELECT span_id, channel_id, session_id, session_title, visibility_lane,
                        start_ts, end_ts, message_ids_json, message_count, topic_headline,
                        extracted_domains_json, extracted_people_json, extracted_files_json,
                        has_call_boundary, confidence, bind_reason, proposed_channel_json,
                        candidate_channels_json, manually_locked, updated_at
                 FROM message_spans WHERE span_id = ?1",
                params![span_id],
                map_message_span_row,
            )
            .optional()?;
        match row {
            Some(mut span) => {
                self.hydrate_span_messages(&mut span)?;
                Ok(Some(span))
            }
            None => Ok(None),
        }
    }

    pub fn list_channel_spans(&self, channel_id: &str, limit: usize) -> Result<Vec<MessageSpan>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT span_id, channel_id, session_id, session_title, visibility_lane,
                    start_ts, end_ts, message_ids_json, message_count, topic_headline,
                    extracted_domains_json, extracted_people_json, extracted_files_json,
                    has_call_boundary, confidence, bind_reason, proposed_channel_json,
                    candidate_channels_json, manually_locked, updated_at
             FROM message_spans
             WHERE channel_id = ?1
             ORDER BY end_ts DESC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![channel_id, limit as i64], map_message_span_row)?;
        let mut spans: Vec<MessageSpan> = Vec::new();
        let mut all_ids: Vec<String> = Vec::new();
        let mut seen_ids: HashSet<String> = HashSet::new();
        for item in rows {
            let span = item?;
            for mid in &span.message_ids {
                if seen_ids.insert(mid.clone()) {
                    all_ids.push(mid.clone());
                }
            }
            spans.push(span);
        }
        if !all_ids.is_empty() {
            let fetched = self.get_messages_by_ids(&all_ids)?;
            let msg_map: HashMap<String, NormalizedMessage> = fetched
                .into_iter()
                .map(|m| (m.message_id.clone(), m))
                .collect();
            for span in &mut spans {
                let mut msgs: Vec<NormalizedMessage> = span
                    .message_ids
                    .iter()
                    .filter_map(|id| msg_map.get(id).cloned())
                    .collect();
                msgs.sort_by_key(|m| m.timestamp);
                span.preview_lines = msgs
                    .iter()
                    .take(5)
                    .map(|m| format!("{}: {}", m.sender_name, m.display_text))
                    .collect();
                span.messages = msgs;
            }
        }
        Ok(spans)
    }

    fn hydrate_span_messages(&self, span: &mut MessageSpan) -> Result<()> {
        if span.message_ids.is_empty() {
            return Ok(());
        }
        let msgs = self.get_messages_by_ids(&span.message_ids)?;
        span.preview_lines = msgs
            .iter()
            .take(5)
            .map(|m| format!("{}: {}", m.sender_name, m.display_text))
            .collect();
        span.messages = msgs;
        Ok(())
    }

    pub fn get_messages_by_ids(&self, ids: &[String]) -> Result<Vec<NormalizedMessage>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut out = Vec::with_capacity(ids.len());
        for chunk in ids.chunks(500) {
            let placeholders = vec!["?"; chunk.len()].join(",");
            let sql = format!(
                "SELECT message_id, session_id, session_title, sender_id, sender_name,
                        timestamp, msg_type, display_text, segmented_terms, degradation, source_channel
                 FROM messages WHERE message_id IN ({placeholders})"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(chunk.iter()), map_message_row)?;
            for msg in rows {
                out.push(msg?);
            }
        }
        out.sort_by_key(|m| m.timestamp);
        Ok(out)
    }

    pub fn update_span_channel(
        &mut self,
        span_id: &str,
        new_channel_id: &str,
        bind_reason: &str,
        manually_locked: bool,
        clear_proposal: bool,
    ) -> Result<MessageSpan> {
        let now_ts = chrono::Utc::now().timestamp();
        let tx = self.conn.transaction()?;
        let changed = if clear_proposal {
            tx.execute(
                "UPDATE message_spans
                 SET channel_id = ?1, bind_reason = ?2, manually_locked = ?3,
                     confidence = 1.0, proposed_channel_json = NULL, updated_at = ?4
                 WHERE span_id = ?5",
                params![new_channel_id, bind_reason, i32::from(manually_locked), now_ts, span_id],
            )?
        } else {
            tx.execute(
                "UPDATE message_spans
                 SET channel_id = ?1, bind_reason = ?2, manually_locked = ?3,
                     confidence = 1.0, updated_at = ?4
                 WHERE span_id = ?5",
                params![new_channel_id, bind_reason, i32::from(manually_locked), now_ts, span_id],
            )?
        };
        if changed == 0 {
            return Err(WeSlackError::InvalidInput(format!("未找到话轮 {}", span_id)));
        }
        tx.execute(
            "UPDATE span_messages SET channel_id = ?1 WHERE span_id = ?2",
            params![new_channel_id, span_id],
        )?;
        tx.execute(
            "UPDATE virtual_channels SET last_active_ts = MAX(last_active_ts, ?1), updated_at = ?1 WHERE channel_id = ?2",
            params![now_ts, new_channel_id],
        )?;
        tx.commit()?;
        let _ = self.bump_proactive_rev();
        self.get_message_span(span_id)?
            .ok_or_else(|| WeSlackError::InvalidInput(format!("未找到话轮 {}", span_id)))
    }

    pub fn split_span_at_message(
        &mut self,
        span_id: &str,
        split_at_message_id: &str,
        target_channel_for_tail: Option<&str>,
    ) -> Result<(MessageSpan, MessageSpan, ChannelBindOp)> {
        let orig = self
            .get_message_span(span_id)?
            .ok_or_else(|| WeSlackError::InvalidInput(format!("未找到话轮 {}", span_id)))?;
        let Some(pos) = orig
            .message_ids
            .iter()
            .position(|id| id == split_at_message_id)
        else {
            return Err(WeSlackError::InvalidInput(format!(
                "消息 {} 不在话轮 {} 中",
                split_at_message_id, span_id
            )));
        };
        if pos == 0 || pos >= orig.message_ids.len() {
            return Err(WeSlackError::InvalidInput(
                "需从第 2 条及以后的消息处拆开话轮".to_string(),
            ));
        }

        let head_ids = orig.message_ids[..pos].to_vec();
        let tail_ids = orig.message_ids[pos..].to_vec();
        let head_msgs = self.get_messages_by_ids(&head_ids)?;
        let tail_msgs = self.get_messages_by_ids(&tail_ids)?;
        let now_ts = chrono::Utc::now().timestamp();

        let tail_channel = target_channel_for_tail
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(TRIAGE_INBOX_CHANNEL_ID)
            .to_string();
        let child_span_id = format!("{}-split-{}", span_id, now_ts);

        let head_span = MessageSpan {
            span_id: orig.span_id.clone(),
            channel_id: orig.channel_id.clone(),
            session_id: orig.session_id.clone(),
            session_title: orig.session_title.clone(),
            visibility_lane: orig.visibility_lane,
            start_ts: head_msgs.first().map(|m| m.timestamp).unwrap_or(orig.start_ts),
            end_ts: head_msgs.last().map(|m| m.timestamp).unwrap_or(orig.end_ts),
            message_count: head_ids.len(),
            message_ids: head_ids,
            topic_headline: head_msgs
                .first()
                .map(|m| format!("{}：{}", m.sender_name, m.display_text.chars().take(36).collect::<String>()))
                .unwrap_or_else(|| orig.topic_headline.clone()),
            preview_lines: Vec::new(),
            messages: Vec::new(),
            extracted_domains: orig.extracted_domains.clone(),
            extracted_people: orig.extracted_people.clone(),
            extracted_files: orig.extracted_files.clone(),
            has_call_boundary: orig.has_call_boundary,
            confidence: 1.0,
            bind_reason: format!("人工拆开前半段（原：{}）", orig.bind_reason),
            proposed_channel: orig.proposed_channel.clone(),
            candidate_channels: orig.candidate_channels.clone(),
            manually_locked: true,
            updated_at: now_ts,
        };

        let tail_span = MessageSpan {
            span_id: child_span_id.clone(),
            channel_id: tail_channel.clone(),
            session_id: orig.session_id.clone(),
            session_title: orig.session_title.clone(),
            visibility_lane: orig.visibility_lane,
            start_ts: tail_msgs.first().map(|m| m.timestamp).unwrap_or(orig.start_ts),
            end_ts: tail_msgs.last().map(|m| m.timestamp).unwrap_or(orig.end_ts),
            message_count: tail_ids.len(),
            message_ids: tail_ids,
            topic_headline: tail_msgs
                .first()
                .map(|m| format!("{}：{}", m.sender_name, m.display_text.chars().take(36).collect::<String>()))
                .unwrap_or_else(|| "拆分出的独立话轮".to_string()),
            preview_lines: Vec::new(),
            messages: Vec::new(),
            extracted_domains: Vec::new(),
            extracted_people: Vec::new(),
            extracted_files: Vec::new(),
            has_call_boundary: false,
            confidence: 0.6,
            bind_reason: "由人工从原话轮中拆出，可一键归入对应频道".to_string(),
            proposed_channel: None,
            candidate_channels: orig.candidate_channels.clone(),
            manually_locked: true,
            updated_at: now_ts,
        };

        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM span_messages WHERE span_id = ?1", params![span_id])?;
        tx.execute("DELETE FROM message_spans WHERE span_id = ?1", params![span_id])?;
        insert_span_tx(&tx, &head_span)?;
        insert_span_tx(&tx, &tail_span)?;
        tx.commit()?;

        let op = self.record_channel_bind_op(
            "split_span",
            span_id,
            &orig.channel_id,
            &tail_channel,
            None,
            orig.manually_locked,
            &[],
            Some(&child_span_id),
        )?;
        let _ = self.bump_proactive_rev();
        let h = self.get_message_span(&head_span.span_id)?.unwrap_or(head_span);
        let t = self.get_message_span(&tail_span.span_id)?.unwrap_or(tail_span);
        Ok((h, t, op))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_channel_bind_op(
        &self,
        op_kind: &str,
        span_id: &str,
        prev_channel_id: &str,
        new_channel_id: &str,
        created_channel_id: Option<&str>,
        prev_manually_locked: bool,
        learned_anchor_ids: &[String],
        split_child_span_id: Option<&str>,
    ) -> Result<ChannelBindOp> {
        let now_ts = chrono::Utc::now().timestamp();
        let anchors_json = serde_json::to_string(learned_anchor_ids).unwrap_or_else(|_| "[]".into());
        self.conn.execute(
            "INSERT INTO channel_bind_ops(
                op_kind, span_id, prev_channel_id, new_channel_id, created_channel_id,
                prev_manually_locked, learned_anchor_ids_json, split_child_span_id, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                op_kind,
                span_id,
                prev_channel_id,
                new_channel_id,
                created_channel_id,
                i32::from(prev_manually_locked),
                anchors_json,
                split_child_span_id,
                now_ts,
            ],
        )?;
        let op_id = self.conn.last_insert_rowid();
        Ok(ChannelBindOp {
            op_id,
            op_kind: op_kind.to_string(),
            span_id: span_id.to_string(),
            prev_channel_id: prev_channel_id.to_string(),
            new_channel_id: new_channel_id.to_string(),
            created_channel_id: created_channel_id.map(str::to_string),
            prev_manually_locked,
            learned_anchor_ids: learned_anchor_ids.to_vec(),
            split_child_span_id: split_child_span_id.map(str::to_string),
            created_at: now_ts,
        })
    }

    pub fn latest_channel_bind_op(&self) -> Result<Option<ChannelBindOp>> {
        let row = self
            .conn
            .query_row(
                "SELECT op_id, op_kind, span_id, prev_channel_id, new_channel_id,
                        created_channel_id, prev_manually_locked, learned_anchor_ids_json,
                        split_child_span_id, created_at
                 FROM channel_bind_ops
                 ORDER BY op_id DESC LIMIT 1",
                [],
                map_channel_bind_op_row,
            )
            .optional()?;
        Ok(row)
    }

    /// 按逆操作原子撤销最近一次频道归位/建档/拆分。
    pub fn undo_channel_bind_op(&mut self, op_id: Option<i64>) -> Result<ChannelBindOp> {
        let op = match op_id {
            Some(id) => self
                .conn
                .query_row(
                    "SELECT op_id, op_kind, span_id, prev_channel_id, new_channel_id,
                            created_channel_id, prev_manually_locked, learned_anchor_ids_json,
                            split_child_span_id, created_at
                     FROM channel_bind_ops WHERE op_id = ?1",
                    params![id],
                    map_channel_bind_op_row,
                )
                .optional()?,
            None => self.latest_channel_bind_op()?,
        }
        .ok_or_else(|| WeSlackError::InvalidInput("暂无可撤销的频道操作".to_string()))?;

        if op.op_kind == "split_span" {
            if let (Some(head), Some(child_id)) =
                (self.get_message_span(&op.span_id)?, op.split_child_span_id.as_deref())
            {
                if let Some(tail) = self.get_message_span(child_id)? {
                    let mut merged_ids = head.message_ids.clone();
                    merged_ids.extend(tail.message_ids.clone());
                    let merged_span = MessageSpan {
                        channel_id: op.prev_channel_id.clone(),
                        end_ts: tail.end_ts.max(head.end_ts),
                        message_count: merged_ids.len(),
                        message_ids: merged_ids,
                        manually_locked: op.prev_manually_locked,
                        bind_reason: "已撤销拆分并恢复原话轮".to_string(),
                        ..head
                    };
                    let tx = self.conn.transaction()?;
                    tx.execute("DELETE FROM span_messages WHERE span_id IN (?1, ?2)", params![op.span_id, child_id])?;
                    tx.execute("DELETE FROM message_spans WHERE span_id IN (?1, ?2)", params![op.span_id, child_id])?;
                    insert_span_tx(&tx, &merged_span)?;
                    tx.execute("DELETE FROM channel_bind_ops WHERE op_id = ?1", params![op.op_id])?;
                    tx.commit()?;
                    let _ = self.bump_proactive_rev();
                    return Ok(op);
                }
            }
        }

        let tx = self.conn.transaction()?;
        for aid in &op.learned_anchor_ids {
            tx.execute("DELETE FROM channel_anchors WHERE anchor_id = ?1", params![aid])?;
        }
        tx.execute(
            "UPDATE message_spans
             SET channel_id = ?1, manually_locked = ?2, bind_reason = '已撤销上次归位'
             WHERE span_id = ?3",
            params![op.prev_channel_id, i32::from(op.prev_manually_locked), op.span_id],
        )?;
        tx.execute(
            "UPDATE span_messages SET channel_id = ?1 WHERE span_id = ?2",
            params![op.prev_channel_id, op.span_id],
        )?;
        if let Some(created_ch) = &op.created_channel_id {
            // 将因建档被自动吸附到该新频道的其他未锁定话轮也一并退回待归属收件箱
            tx.execute(
                "UPDATE message_spans
                 SET channel_id = ?1, manually_locked = 0, bind_reason = '已撤销新建频道，退回待归属收件箱'
                 WHERE channel_id = ?2",
                params![TRIAGE_INBOX_CHANNEL_ID, created_ch],
            )?;
            tx.execute(
                "UPDATE span_messages SET channel_id = ?1 WHERE channel_id = ?2",
                params![TRIAGE_INBOX_CHANNEL_ID, created_ch],
            )?;
            tx.execute("DELETE FROM channel_anchors WHERE channel_id = ?1", params![created_ch])?;
            tx.execute("DELETE FROM virtual_channels WHERE channel_id = ?1", params![created_ch])?;
        }
        tx.execute("DELETE FROM channel_bind_ops WHERE op_id = ?1", params![op.op_id])?;
        tx.commit()?;
        let _ = self.bump_proactive_rev();
        Ok(op)
    }

    pub fn list_channel_todos(&self, channel_id: &str) -> Result<Vec<ActionTodo>> {
        let mut stmt = self.conn.prepare(
            "SELECT t.todo_id, t.session_id, t.session_title, t.title, t.category,
                    t.due_hint, t.amount_hint, t.owner_name, t.completed,
                    t.source_message_id, t.source_excerpt, t.pushed_targets_json, t.created_at
             FROM todos t
             INNER JOIN span_messages sm ON sm.message_id = t.source_message_id
             WHERE sm.channel_id = ?1
             ORDER BY t.completed ASC, t.created_at DESC",
        )?;
        let rows = stmt.query_map(params![channel_id], |r| {
            let cat_str: String = r.get(4)?;
            let pushed_str: String = r.get(11)?;
            Ok(ActionTodo {
                todo_id: r.get(0)?,
                session_id: r.get(1)?,
                session_title: r.get(2)?,
                title: r.get(3)?,
                category: serde_json::from_value(serde_json::Value::String(cat_str))
                    .unwrap_or(TodoCategory::Commitment),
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

    pub fn hybrid_search_in_channel(
        &self,
        query: &str,
        channel_id: &str,
        top_k: usize,
    ) -> Result<HybridSearchResponse> {
        let mut res = self.hybrid_search(query, None, (top_k * 4).max(32))?;
        let mut allowed_ids = HashSet::new();
        {
            let mut stmt = self
                .conn
                .prepare("SELECT message_id FROM span_messages WHERE channel_id = ?1")?;
            let rows = stmt.query_map(params![channel_id], |r| r.get::<_, String>(0))?;
            for id in rows.flatten() {
                allowed_ids.insert(id);
            }
        }
        res.hits.retain(|h| allowed_ids.contains(&h.message.message_id));
        res.hits.truncate(top_k);
        Ok(res)
    }
}

fn insert_span_tx(tx: &rusqlite::Transaction<'_>, span: &MessageSpan) -> Result<()> {
    let msg_ids_json = serde_json::to_string(&span.message_ids).unwrap_or_else(|_| "[]".into());
    let domains_json = serde_json::to_string(&span.extracted_domains).unwrap_or_else(|_| "[]".into());
    let people_json = serde_json::to_string(&span.extracted_people).unwrap_or_else(|_| "[]".into());
    let files_json = serde_json::to_string(&span.extracted_files).unwrap_or_else(|_| "[]".into());
    let prop_json = span
        .proposed_channel
        .as_ref()
        .and_then(|p| serde_json::to_string(p).ok());
    let cands_json = serde_json::to_string(&span.candidate_channels).unwrap_or_else(|_| "[]".into());

    tx.execute(
        "INSERT OR REPLACE INTO message_spans(
            span_id, channel_id, session_id, session_title, visibility_lane,
            start_ts, end_ts, message_ids_json, message_count, topic_headline,
            extracted_domains_json, extracted_people_json, extracted_files_json,
            has_call_boundary, confidence, bind_reason, proposed_channel_json,
            candidate_channels_json, manually_locked, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)",
        params![
            span.span_id,
            span.channel_id,
            span.session_id,
            span.session_title,
            span.visibility_lane.as_str(),
            span.start_ts,
            span.end_ts,
            msg_ids_json,
            span.message_count as i64,
            span.topic_headline,
            domains_json,
            people_json,
            files_json,
            i32::from(span.has_call_boundary),
            span.confidence,
            span.bind_reason,
            prop_json,
            cands_json,
            i32::from(span.manually_locked),
            span.updated_at,
        ],
    )?;
    for mid in &span.message_ids {
        tx.execute(
            "INSERT OR REPLACE INTO span_messages(message_id, span_id, channel_id, session_id, timestamp)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![mid, span.span_id, span.channel_id, span.session_id, span.end_ts],
        )?;
    }
    Ok(())
}

fn map_virtual_channel_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<VirtualChannel> {
    let kind_raw: String = r.get(3)?;
    let circle_raw: String = r.get(4)?;
    Ok(VirtualChannel {
        channel_id: r.get(0)?,
        slug: r.get(1)?,
        display_name: r.get(2)?,
        kind: ChannelKind::from_str_lossy(&kind_raw),
        circle: CircleTier::from_str_lossy(&circle_raw),
        primary_domain: r.get(5)?,
        crm_account_hint: r.get(6)?,
        summary_snapshot: r.get(7)?,
        pinned: r.get::<_, i32>(8)? != 0,
        archived: r.get::<_, i32>(9)? != 0,
        unread_span_count: r.get::<_, i64>(10)?.max(0) as usize,
        last_active_ts: r.get(11)?,
        created_at: r.get(12)?,
        updated_at: r.get(13)?,
        span_count: r.get::<_, i64>(14)?.max(0) as usize,
        anchors: Vec::new(),
    })
}

fn map_channel_anchor_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ChannelAnchor> {
    let atype_raw: String = r.get(2)?;
    Ok(ChannelAnchor {
        anchor_id: r.get(0)?,
        channel_id: r.get(1)?,
        anchor_type: AnchorType::from_str_lossy(&atype_raw),
        anchor_value: r.get(3)?,
        normalized_value: r.get(4)?,
        weight: r.get(5)?,
        is_mutex: r.get::<_, i32>(6)? != 0,
        source: r.get(7)?,
        hit_count: r.get::<_, i64>(8)?.max(0) as usize,
        created_at: r.get(9)?,
    })
}

fn map_message_span_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<MessageSpan> {
    let lane_raw: String = r.get(4)?;
    let ids_raw: String = r.get(7)?;
    let dom_raw: String = r.get(10)?;
    let ppl_raw: String = r.get(11)?;
    let files_raw: String = r.get(12)?;
    let prop_raw: Option<String> = r.get(16)?;
    let cands_raw: String = r.get(17)?;
    let proposed_channel = prop_raw.and_then(|s| serde_json::from_str::<ProposedChannelDraft>(&s).ok());
    Ok(MessageSpan {
        span_id: r.get(0)?,
        channel_id: r.get(1)?,
        session_id: r.get(2)?,
        session_title: r.get(3)?,
        visibility_lane: VisibilityLane::from_str_lossy(&lane_raw),
        start_ts: r.get(5)?,
        end_ts: r.get(6)?,
        message_ids: parse_json_vec(&ids_raw),
        message_count: r.get::<_, i64>(8)?.max(0) as usize,
        topic_headline: r.get(9)?,
        preview_lines: Vec::new(),
        messages: Vec::new(),
        extracted_domains: parse_json_vec(&dom_raw),
        extracted_people: parse_json_vec(&ppl_raw),
        extracted_files: parse_json_vec(&files_raw),
        has_call_boundary: r.get::<_, i32>(13)? != 0,
        confidence: r.get(14)?,
        bind_reason: r.get(15)?,
        proposed_channel,
        candidate_channels: parse_json_vec::<CandidateChannelHint>(&cands_raw),
        manually_locked: r.get::<_, i32>(18)? != 0,
        updated_at: r.get(19)?,
    })
}

fn map_channel_bind_op_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ChannelBindOp> {
    let anchors_raw: String = r.get(7)?;
    Ok(ChannelBindOp {
        op_id: r.get(0)?,
        op_kind: r.get(1)?,
        span_id: r.get(2)?,
        prev_channel_id: r.get(3)?,
        new_channel_id: r.get(4)?,
        created_channel_id: r.get(5)?,
        prev_manually_locked: r.get::<_, i32>(6)? != 0,
        learned_anchor_ids: serde_json::from_str(&anchors_raw).unwrap_or_default(),
        split_child_span_id: r.get(8)?,
        created_at: r.get(9)?,
    })
}

fn map_session_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ChatSession> {
    let circle_raw: String = r.get(9)?;
    let routing_raw: String = r.get(11)?;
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
        circle: CircleTier::from_str_lossy(&circle_raw),
        proactive_muted: r.get::<_, i32>(10)? != 0,
        routing_mode: SessionRoutingMode::from_str_lossy(&routing_raw),
        bound_channel_id: r.get(12)?,
        agent_paused_until: r.get(13)?,
        pause_reason: r.get(14)?,
    })
}

fn map_material_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<MaterialAsset> {
    let kind_raw: String = r.get(2)?;
    Ok(MaterialAsset {
        asset_id: r.get(0)?,
        title: r.get(1)?,
        kind: MaterialKind::from_str_lossy(&kind_raw),
        file_path: r.get(3)?,
        content_or_url: r.get(4)?,
        tags: r.get(5)?,
        use_count: r.get::<_, i64>(6)? as usize,
        last_used_ts: r.get(7)?,
        updated_at: r.get(8)?,
    })
}

fn map_proactive_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<(ProactiveItem, Vec<String>)> {
    let kind_raw: String = r.get(2)?;
    let circle_raw: String = r.get(3)?;
    let prio_raw: String = r.get(4)?;
    let status_raw: String = r.get(5)?;
    let asset_ids_raw: String = r.get(12)?;
    let asset_ids: Vec<String> = parse_json_vec(&asset_ids_raw);
    let item = ProactiveItem {
        item_id: r.get(0)?,
        dedup_key: r.get(1)?,
        kind: ProactiveKind::from_str_lossy(&kind_raw),
        circle: CircleTier::from_str_lossy(&circle_raw),
        priority: ProactivePriority::from_str_lossy(&prio_raw),
        status: ProactiveStatus::from_str_lossy(&status_raw),
        session_id: r.get(6)?,
        session_title: r.get(7)?,
        title: r.get(8)?,
        summary: r.get(9)?,
        evidence_excerpt: r.get(10)?,
        suggested_reply: r.get(11)?,
        matched_materials: Vec::new(),
        subscription_id: r.get(13)?,
        due_at_ts: r.get(14)?,
        remind_at_ts: r.get(15)?,
        notified_at_ts: r.get(16)?,
        created_at_ts: r.get(17)?,
        updated_at_ts: r.get(18)?,
        waiting_on: r.get(19)?,
    };
    Ok((item, asset_ids))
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

impl HybridStore {
    /// 读取某会话在指定 rowid 之后的原始消息（带消息类型与发送人），供交付圈层聚合扫描使用。
    #[allow(clippy::type_complexity)]
    pub fn list_session_messages_after_rowid(
        &self,
        session_id: &str,
        after_rowid: i64,
        limit: usize,
    ) -> Result<Vec<(i64, String, String, String, i64, String, String)>> {
        let mut stmt = self.conn.prepare(
            "SELECT m.rowid, m.message_id, m.sender_id, m.sender_name,
                    m.timestamp, m.msg_type, m.display_text
             FROM messages m
             JOIN sessions s ON s.session_id = m.session_id
             WHERE m.session_id = ?1 AND s.whitelisted = 1 AND s.blacklisted = 0 AND m.rowid > ?2
             ORDER BY m.rowid ASC
             LIMIT ?3",
        )?;
        let rows = stmt.query_map(
            params![session_id, after_rowid, limit.clamp(1, 500) as i64],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                ))
            },
        )?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// 查找指定时间戳之前的最新 rowid，用于首次启用交付防抖游标时不回放陈旧历史。
    pub fn latest_session_rowid_before_ts(&self, session_id: &str, cutoff_ts: i64) -> Result<i64> {
        let rowid: i64 = self
            .conn
            .query_row(
                "SELECT COALESCE(MAX(rowid), 0)
                 FROM messages
                 WHERE session_id = ?1 AND timestamp < ?2",
                params![session_id, cutoff_ts],
                |r| r.get(0),
            )
            .unwrap_or(0);
        Ok(rowid)
    }

    /// 白名单会话中按 rowid 游标增量读取消息，供事件扫描器使用。
    #[allow(clippy::type_complexity)]
    pub fn list_whitelisted_messages_after_rowid(
        &self,
        after_rowid: i64,
        limit: usize,
    ) -> Result<Vec<(i64, String, String, String, String, i64, String)>> {
        let mut stmt = self.conn.prepare(
            "SELECT m.rowid, m.message_id, m.session_id, m.session_title,
                    m.sender_name, m.timestamp, m.display_text
             FROM messages m
             JOIN sessions s ON s.session_id = m.session_id
             WHERE s.whitelisted = 1 AND s.blacklisted = 0 AND m.rowid > ?
             ORDER BY m.rowid ASC
             LIMIT ?",
        )?;
        let rows = stmt.query_map(
            params![after_rowid, limit.clamp(1, 500) as i64],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                ))
            },
        )?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn insert_agent_task(&self, task: &AgentTask) -> Result<()> {
        let ids_json = serde_json::to_string(&task.source_message_ids)
            .unwrap_or_else(|_| "[]".to_string());
        self.conn.execute(
            "INSERT OR IGNORE INTO agent_tasks
             (task_id, created_ts, updated_ts, source_session_id, source_session_title,
              source_message_ids_json, title, trigger_text, status, plan, result, agent_id, run_pid)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                task.task_id,
                task.created_ts,
                task.updated_ts,
                task.source_session_id,
                task.source_session_title,
                ids_json,
                task.title,
                task.trigger_text,
                task.status,
                task.plan,
                task.result,
                task.agent_id,
                task.run_pid
            ],
        )?;
        Ok(())
    }

    /// 批量忽略「已经不该被处理」的旧提案，返回清理条数。
    ///
    /// 只清理 `proposed`（从不动 running / needs_confirmation），三类：
    /// 1. 超过 24 小时的陈旧提案——旧版本扫描器把我方发言、群广播也算成了待办；
    /// 2. 该会话在那条消息之后又有新消息（说明已经有人回过了）；
    /// 3. 未绑定客户工作区的群聊提案——现行规则不会再为这类群建单，
    ///    留着只会让「广告群/课程群广播」继续占据待办位。
    pub fn prune_stale_agent_proposals(&self, now_ts: i64, stale_after_secs: i64) -> Result<usize> {
        let cutoff = now_ts - stale_after_secs.max(3600);
        let stale = self.conn.execute(
            "UPDATE agent_tasks SET status = 'dismissed', updated_ts = ?1
             WHERE status = 'proposed' AND created_ts < ?2",
            params![now_ts, cutoff],
        )?;
        let answered = self.conn.execute(
            "UPDATE agent_tasks SET status = 'dismissed', updated_ts = ?1
             WHERE status = 'proposed' AND EXISTS (
                 SELECT 1 FROM messages m
                 WHERE m.session_id = agent_tasks.source_session_id
                   AND m.timestamp > agent_tasks.created_ts
             )",
            params![now_ts],
        )?;
        let unbound_group = self.dismiss_unbound_group_proposals(now_ts)?;
        let broadcast = self.dismiss_broadcast_only_proposals(now_ts)?;
        let cleared = stale + answered + unbound_group + broadcast;
        if cleared > 0 {
            let _ = self.bump_proactive_rev();
        }
        Ok(cleared)
    }

    /// 用与建单相同的内容判据回头清理旧提案：整段只有单向播报/客套的，一律忽略。
    fn dismiss_broadcast_only_proposals(&self, now_ts: i64) -> Result<usize> {
        let mut stmt = self.conn.prepare(
            "SELECT task_id, trigger_text FROM agent_tasks
             WHERE status = 'proposed' AND task_id LIKE 'agt-burst-%'",
        )?;
        let candidates: Vec<(String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        drop(stmt);
        let mut cleared = 0usize;
        for (task_id, trigger_text) in candidates {
            if crate::agent_tasks::task_text_is_actionable(&trigger_text) {
                continue;
            }
            self.conn.execute(
                "UPDATE agent_tasks SET status = 'dismissed', updated_ts = ?2 WHERE task_id = ?1",
                params![task_id, now_ts],
            )?;
            cleared += 1;
        }
        Ok(cleared)
    }

    /// 未绑定客户工作区的群聊提案一律忽略（返回条数）。绑定信息来自仓库外的客户台账。
    fn dismiss_unbound_group_proposals(&self, now_ts: i64) -> Result<usize> {
        let mut stmt = self.conn.prepare(
            "SELECT t.task_id, t.source_session_id, t.source_session_title
             FROM agent_tasks t
             JOIN sessions s ON s.session_id = t.source_session_id
             WHERE t.status = 'proposed' AND s.is_group = 1",
        )?;
        let candidates: Vec<(String, String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        drop(stmt);
        let mut cleared = 0usize;
        for (task_id, session_id, session_title) in candidates {
            if crate::workspace_binding::find_binding_for_session(&session_id, &session_title)
                .is_some()
            {
                continue;
            }
            self.conn.execute(
                "UPDATE agent_tasks SET status = 'dismissed', updated_ts = ?2 WHERE task_id = ?1",
                params![task_id, now_ts],
            )?;
            cleared += 1;
        }
        Ok(cleared)
    }

    pub fn list_agent_tasks(&self, limit: usize) -> Result<Vec<AgentTask>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT task_id, created_ts, updated_ts, source_session_id, source_session_title,
                    source_message_ids_json, title, trigger_text, status, plan, result, agent_id, run_pid
             FROM agent_tasks
             WHERE status != 'dismissed'
             ORDER BY CASE status WHEN 'needs_confirmation' THEN 0 WHEN 'running' THEN 1
                                 WHEN 'proposed' THEN 2 ELSE 3 END ASC,
                      CASE WHEN plan != '' THEN 0 ELSE 1 END ASC,
                      updated_ts DESC,
                      created_ts DESC
             LIMIT ?",
        )?;
        let rows = stmt.query_map(params![limit.clamp(1, 100) as i64], map_agent_task_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn get_agent_task(&self, task_id: &str) -> Result<Option<AgentTask>> {
        let task = self
            .conn
            .query_row(
                "SELECT task_id, created_ts, updated_ts, source_session_id, source_session_title,
                        source_message_ids_json, title, trigger_text, status, plan, result, agent_id, run_pid
                 FROM agent_tasks WHERE task_id = ?1",
                params![task_id],
                map_agent_task_row,
            )
            .optional()?;
        Ok(task)
    }

    pub fn update_agent_task_status(
        &self,
        task_id: &str,
        status: &str,
        result: Option<&str>,
        run_pid: Option<i32>,
        updated_ts: i64,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE agent_tasks
             SET status = ?2,
                 result = COALESCE(?3, result),
                 run_pid = COALESCE(?4, run_pid),
                 updated_ts = ?5
             WHERE task_id = ?1",
            params![task_id, status, result, run_pid, updated_ts],
        )?;
        Ok(())
    }

    pub fn archive_stale_proactive_items(&self, cutoff_ts: i64) -> Result<usize> {
        let now_ts = chrono::Utc::now().timestamp();
        let changed = self.conn.execute(
            "UPDATE proactive_items SET status = 'dismissed', updated_at_ts = ?1
             WHERE created_at_ts < ?2 AND status IN ('pending', 'notified', 'snoozed')
               AND dedup_key NOT LIKE 'company-run:%' AND dedup_key NOT LIKE 'cloud-approval:%' AND dedup_key NOT LIKE 'decision-ledger:%'",
            params![now_ts, cutoff_ts],
        )?;
        Ok(changed)
    }

    pub fn list_running_agent_tasks(&self) -> Result<Vec<AgentTask>> {
        let mut stmt = self.conn.prepare(
            "SELECT task_id, created_ts, updated_ts, source_session_id, source_session_title,
                    source_message_ids_json, title, trigger_text, status, plan, result, agent_id, run_pid
             FROM agent_tasks WHERE status = 'running'",
        )?;
        let rows = stmt.query_map([], map_agent_task_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn list_open_agent_tasks_for_session(
        &self,
        session_id: &str,
        since_ts: i64,
    ) -> Result<Vec<AgentTask>> {
        let mut stmt = self.conn.prepare(
            "SELECT task_id, created_ts, updated_ts, source_session_id, source_session_title,
                    source_message_ids_json, title, trigger_text, status, plan, result, agent_id, run_pid
             FROM agent_tasks
             WHERE source_session_id = ?1 AND created_ts >= ?2
               AND status IN ('proposed', 'running', 'needs_confirmation')",
        )?;
        let rows = stmt.query_map(params![session_id, since_ts], map_agent_task_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn dismiss_proactive_items_for_session(&self, session_id: &str) -> Result<usize> {
        let now_ts = chrono::Utc::now().timestamp();
        let changed = self.conn.execute(
            "UPDATE proactive_items SET status = 'dismissed', updated_at_ts = ?1
             WHERE session_id = ?2 AND status IN ('pending', 'notified', 'snoozed')",
            params![now_ts, session_id],
        )?;
        if changed > 0 {
            let _ = self.bump_proactive_rev();
        }
        Ok(changed)
    }

    pub fn set_agent_task_agent(&self, task_id: &str, agent_id: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE agent_tasks SET agent_id = ?2 WHERE task_id = ?1",
            params![task_id, agent_id],
        )?;
        Ok(())
    }

    pub fn agent_task_exists_for_message(&self, message_id: &str) -> Result<bool> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM agent_tasks WHERE source_message_ids_json LIKE ?1",
            params![format!("%\"{}\"%", message_id.replace('%', "").replace('_', ""))],
            |r| r.get(0),
        )?;
        Ok(count > 0)
    }

    pub fn insert_agent_chat(&self, chat: &AgentChat) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO agent_chats
             (chat_id, title, session_id, session_title, channel_id, agent_id, session_ref,
              status, last_preview, turn_count, created_ts, updated_ts)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                chat.chat_id,
                chat.title,
                chat.session_id,
                chat.session_title,
                chat.channel_id,
                chat.agent_id,
                chat.session_ref,
                chat.status,
                chat.last_preview,
                chat.turn_count as i64,
                chat.created_ts,
                chat.updated_ts
            ],
        )?;
        Ok(())
    }

    pub fn update_agent_chat(
        &self,
        chat_id: &str,
        status: Option<&str>,
        agent_id: Option<&str>,
        session_ref: Option<&str>,
        last_preview: Option<&str>,
        updated_ts: i64,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE agent_chats
             SET status = COALESCE(?2, status),
                 agent_id = COALESCE(?3, agent_id),
                 session_ref = COALESCE(?4, session_ref),
                 last_preview = COALESCE(?5, last_preview),
                 updated_ts = ?6
             WHERE chat_id = ?1",
            params![chat_id, status, agent_id, session_ref, last_preview, updated_ts],
        )?;
        Ok(())
    }

    pub fn list_agent_chats(&self, limit: usize) -> Result<Vec<AgentChat>> {
        let mut stmt = self.conn.prepare(
            "SELECT chat_id, title, session_id, session_title, channel_id, agent_id, session_ref,
                    status, last_preview, turn_count, created_ts, updated_ts
             FROM agent_chats
             ORDER BY updated_ts DESC
             LIMIT ?",
        )?;
        let rows = stmt.query_map(params![limit.clamp(1, 100) as i64], map_agent_chat_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn get_agent_chat(&self, chat_id: &str) -> Result<Option<AgentChat>> {
        let chat = self
            .conn
            .query_row(
                "SELECT chat_id, title, session_id, session_title, channel_id, agent_id, session_ref,
                        status, last_preview, turn_count, created_ts, updated_ts
                 FROM agent_chats WHERE chat_id = ?1",
                params![chat_id],
                map_agent_chat_row,
            )
            .optional()?;
        Ok(chat)
    }

    /// 追加一条对话轮次并原子维护 chat 的 turn_count。
    pub fn append_agent_turn(
        &self,
        chat_id: &str,
        role: &str,
        agent_id: &str,
        content: &str,
        status: &str,
        context_refs: &[AgentContextRef],
        run_pid: Option<i32>,
        now_ts: i64,
    ) -> Result<AgentChatTurn> {
        let seq: i64 = self
            .conn
            .query_row(
                "SELECT COALESCE(MAX(seq), 0) + 1 FROM agent_chat_turns WHERE chat_id = ?1",
                params![chat_id],
                |r| r.get(0),
            )
            .unwrap_or(1);
        let refs_json = serde_json::to_string(context_refs).unwrap_or_else(|_| "[]".to_string());
        let turn = AgentChatTurn {
            turn_id: format!("turn-{}-{}", chat_id, seq),
            chat_id: chat_id.to_string(),
            seq,
            role: role.to_string(),
            agent_id: agent_id.to_string(),
            content: content.to_string(),
            status: status.to_string(),
            context_refs: context_refs.to_vec(),
            run_pid,
            created_ts: now_ts,
            updated_ts: now_ts,
        };
        self.conn.execute(
            "INSERT INTO agent_chat_turns
             (turn_id, chat_id, seq, role, agent_id, content, status, context_refs_json, run_pid,
              created_ts, updated_ts)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                turn.turn_id,
                turn.chat_id,
                turn.seq,
                turn.role,
                turn.agent_id,
                turn.content,
                turn.status,
                refs_json,
                turn.run_pid,
                turn.created_ts,
                turn.updated_ts
            ],
        )?;
        self.conn.execute(
            "UPDATE agent_chats
             SET turn_count = turn_count + 1, updated_ts = ?2 WHERE chat_id = ?1",
            params![chat_id, now_ts],
        )?;
        Ok(turn)
    }

    pub fn list_agent_turns(&self, chat_id: &str, limit: usize) -> Result<Vec<AgentChatTurn>> {
        let mut stmt = self.conn.prepare(
            "SELECT turn_id, chat_id, seq, role, agent_id, content, status, context_refs_json,
                    run_pid, created_ts, updated_ts
             FROM agent_chat_turns
             WHERE chat_id = ?1
             ORDER BY seq DESC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![chat_id, limit.clamp(1, 200) as i64], map_agent_turn_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        out.reverse();
        Ok(out)
    }

    pub fn clear_agent_chat_turns(&self, chat_id: &str) -> Result<usize> {
        let deleted = self.conn.execute(
            "DELETE FROM agent_chat_turns WHERE chat_id = ?1",
            params![chat_id],
        )?;
        Ok(deleted)
    }

    pub fn list_pending_agent_turns(&self) -> Result<Vec<AgentChatTurn>> {
        let mut stmt = self.conn.prepare(
            "SELECT turn_id, chat_id, seq, role, agent_id, content, status, context_refs_json,
                    run_pid, created_ts, updated_ts
             FROM agent_chat_turns
             WHERE role = 'agent' AND status = 'running'",
        )?;
        let rows = stmt.query_map([], map_agent_turn_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn update_agent_turn(
        &self,
        turn_id: &str,
        status: &str,
        content: Option<&str>,
        run_pid: Option<i32>,
        updated_ts: i64,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE agent_chat_turns
             SET status = ?2, content = COALESCE(?3, content), run_pid = COALESCE(?4, run_pid),
                 updated_ts = ?5
             WHERE turn_id = ?1",
            params![turn_id, status, content, run_pid, updated_ts],
        )?;
        Ok(())
    }

    pub fn get_message_by_id(&self, message_id: &str) -> Result<Option<NormalizedMessage>> {
        let row = self
            .conn
            .query_row(
                "SELECT message_id, session_id, session_title, sender_id, sender_name,
                        timestamp, msg_type, display_text, segmented_terms, degradation, source_channel
                 FROM messages WHERE message_id = ?1 LIMIT 1",
                params![message_id],
                map_message_row,
            )
            .optional()?;
        Ok(row)
    }

    pub fn get_voice_transcript(&self, message_id: &str) -> Result<Option<VoiceTranscriptRecord>> {
        let row = self
            .conn
            .query_row(
                "SELECT message_id, session_id, duration_ms, wav_path, transcript, engine, created_ts
                 FROM voice_transcripts WHERE message_id = ?1 LIMIT 1",
                params![message_id],
                |r| {
                    Ok(VoiceTranscriptRecord {
                        message_id: r.get(0)?,
                        session_id: r.get(1)?,
                        duration_ms: r.get::<_, i64>(2)? as u64,
                        wav_path: r.get(3)?,
                        transcript: r.get(4)?,
                        engine: r.get(5)?,
                        created_ts: r.get(6)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    pub fn upsert_voice_transcript(&self, rec: &VoiceTranscriptRecord) -> Result<()> {
        self.conn.execute(
            "INSERT INTO voice_transcripts(message_id, session_id, duration_ms, wav_path, transcript, engine, created_ts)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(message_id) DO UPDATE SET
                duration_ms = excluded.duration_ms,
                wav_path = excluded.wav_path,
                transcript = excluded.transcript,
                engine = excluded.engine,
                created_ts = excluded.created_ts",
            params![
                rec.message_id,
                rec.session_id,
                rec.duration_ms as i64,
                rec.wav_path,
                rec.transcript,
                rec.engine,
                rec.created_ts
            ],
        )?;

        let existing: Option<(i64, String, String, String, String)> = self
            .conn
            .query_row(
                "SELECT rowid, segmented_terms, display_text, sender_name, session_title
                 FROM messages WHERE message_id = ?1 LIMIT 1",
                params![rec.message_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;

        if let Some((rowid, old_seg, old_disp, sender_name, session_title)) = existing {
            let new_disp = format!("[语音转文字] {}", rec.transcript.trim());
            let new_seg = segment_for_fts(&new_disp);
            let dim = self.locked_embedding_dim().unwrap_or(64);
            let emb = encode_f32_blob(&compute_local_embedding(&new_disp, dim));
            let _ = self.conn.execute(
                "INSERT INTO messages_fts(messages_fts, rowid, segmented_terms, display_text, sender_name, session_title)
                 VALUES ('delete', ?1, ?2, ?3, ?4, ?5)",
                params![rowid, old_seg, old_disp, sender_name, session_title],
            );
            self.conn.execute(
                "UPDATE messages
                 SET display_text = ?2, segmented_terms = ?3, degradation = 'none', embedding_blob = ?4
                 WHERE rowid = ?1",
                params![rowid, new_disp, new_seg, emb],
            )?;
            self.conn.execute(
                "INSERT INTO messages_fts(rowid, segmented_terms, display_text, sender_name, session_title)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![rowid, new_seg, new_disp, sender_name, session_title],
            )?;
            self.bump_vector_rev();
            let _ = self.bump_proactive_rev();
        }
        Ok(())
    }

    pub fn list_untranscribed_voice_messages(
        &self,
        session_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<NormalizedMessage>> {
        let lim = limit.clamp(1, 50) as i64;
        let mut out = Vec::new();
        if let Some(sid) = session_id.filter(|s| !s.trim().is_empty()) {
            let mut stmt = self.conn.prepare(
                "SELECT m.message_id, m.session_id, m.session_title, m.sender_id, m.sender_name,
                        m.timestamp, m.msg_type, m.display_text, m.segmented_terms, m.degradation, m.source_channel
                 FROM messages m
                 JOIN sessions s ON s.session_id = m.session_id
                 WHERE s.whitelisted = 1 AND s.blacklisted = 0
                   AND m.session_id = ?1
                   AND m.msg_type IN ('voice', 'audio')
                   AND m.degradation = 'voice_untranscribed'
                 ORDER BY m.timestamp DESC LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![sid, lim], map_message_row)?;
            for row in rows {
                out.push(row?);
            }
        } else {
            let mut stmt = self.conn.prepare(
                "SELECT m.message_id, m.session_id, m.session_title, m.sender_id, m.sender_name,
                        m.timestamp, m.msg_type, m.display_text, m.segmented_terms, m.degradation, m.source_channel
                 FROM messages m
                 JOIN sessions s ON s.session_id = m.session_id
                 WHERE s.whitelisted = 1 AND s.blacklisted = 0
                   AND m.msg_type IN ('voice', 'audio')
                   AND m.degradation = 'voice_untranscribed'
                 ORDER BY m.timestamp DESC LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![lim], map_message_row)?;
            for row in rows {
                out.push(row?);
            }
        }
        Ok(out)
    }

    pub fn get_image_ocr_record(&self, message_id: &str) -> Result<Option<ImageOcrRecord>> {
        let row = self
            .conn
            .query_row(
                "SELECT message_id, session_id, image_path, extracted_text, engine, created_ts
                 FROM image_ocr_records WHERE message_id = ?1 LIMIT 1",
                params![message_id],
                |r| {
                    Ok(ImageOcrRecord {
                        message_id: r.get(0)?,
                        session_id: r.get(1)?,
                        image_path: r.get(2)?,
                        extracted_text: r.get(3)?,
                        engine: r.get(4)?,
                        created_ts: r.get(5)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    pub fn upsert_image_ocr_record(&self, rec: &ImageOcrRecord) -> Result<()> {
        self.conn.execute(
            "INSERT INTO image_ocr_records(message_id, session_id, image_path, extracted_text, engine, created_ts)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(message_id) DO UPDATE SET
                image_path = excluded.image_path,
                extracted_text = excluded.extracted_text,
                engine = excluded.engine,
                created_ts = excluded.created_ts",
            params![
                rec.message_id,
                rec.session_id,
                rec.image_path,
                rec.extracted_text,
                rec.engine,
                rec.created_ts
            ],
        )?;

        let existing: Option<(i64, String, String, String, String)> = self
            .conn
            .query_row(
                "SELECT rowid, segmented_terms, display_text, sender_name, session_title
                 FROM messages WHERE message_id = ?1 LIMIT 1",
                params![rec.message_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;

        if let Some((rowid, old_seg, old_disp, sender_name, session_title)) = existing {
            let new_disp = format!("[图片文字] {}", rec.extracted_text.trim());
            let new_seg = segment_for_fts(&new_disp);
            let dim = self.locked_embedding_dim().unwrap_or(64);
            let emb = encode_f32_blob(&compute_local_embedding(&new_disp, dim));
            let _ = self.conn.execute(
                "INSERT INTO messages_fts(messages_fts, rowid, segmented_terms, display_text, sender_name, session_title)
                 VALUES ('delete', ?1, ?2, ?3, ?4, ?5)",
                params![rowid, old_seg, old_disp, sender_name, session_title],
            );
            self.conn.execute(
                "UPDATE messages
                 SET display_text = ?2, segmented_terms = ?3, degradation = 'none', embedding_blob = ?4
                 WHERE rowid = ?1",
                params![rowid, new_disp, new_seg, emb],
            )?;
            self.conn.execute(
                "INSERT INTO messages_fts(rowid, segmented_terms, display_text, sender_name, session_title)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![rowid, new_seg, new_disp, sender_name, session_title],
            )?;
            self.bump_vector_rev();
            let _ = self.bump_proactive_rev();
        }
        Ok(())
    }

    pub fn upsert_contact_moment(&self, item: &ContactMomentItem) -> Result<()> {
        if item.circle == CircleTier::FamilyInner {
            return Err(WeSlackError::InvalidInput(
                "「家人与至亲」圈层受本机隐私硬锁保护，禁止写入业务朋友圈信号表".to_string(),
            ));
        }
        let links_json = serde_json::to_string(&item.links).unwrap_or_else(|_| "[]".into());
        self.conn.execute(
            "INSERT INTO contact_moments(tid, contact_id, contact_name, circle, timestamp, time_str, content, links_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(tid) DO UPDATE SET
                contact_name = excluded.contact_name,
                circle = excluded.circle,
                timestamp = excluded.timestamp,
                time_str = excluded.time_str,
                content = excluded.content,
                links_json = excluded.links_json",
            params![
                item.tid,
                item.contact_id,
                item.contact_name,
                item.circle.as_str(),
                item.timestamp,
                item.time_str,
                item.content,
                links_json
            ],
        )?;
        Ok(())
    }

    pub fn list_contact_moments(
        &self,
        contact_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ContactMomentItem>> {
        let lim = limit.clamp(1, 100) as i64;
        let mut out = Vec::new();
        if let Some(cid) = contact_id.filter(|s| !s.trim().is_empty()) {
            let mut stmt = self.conn.prepare(
                "SELECT tid, contact_id, contact_name, circle, timestamp, time_str, content, links_json
                 FROM contact_moments
                 WHERE contact_id = ?1 AND circle != 'family_inner'
                 ORDER BY timestamp DESC LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![cid, lim], |r| {
                let circle_raw: String = r.get(3)?;
                let links_raw: String = r.get(7)?;
                Ok(ContactMomentItem {
                    tid: r.get(0)?,
                    contact_id: r.get(1)?,
                    contact_name: r.get(2)?,
                    circle: CircleTier::from_str_lossy(&circle_raw),
                    timestamp: r.get(4)?,
                    time_str: r.get(5)?,
                    content: r.get(6)?,
                    links: serde_json::from_str(&links_raw).unwrap_or_default(),
                })
            })?;
            for row in rows {
                out.push(row?);
            }
        } else {
            let mut stmt = self.conn.prepare(
                "SELECT tid, contact_id, contact_name, circle, timestamp, time_str, content, links_json
                 FROM contact_moments
                 WHERE circle != 'family_inner'
                 ORDER BY timestamp DESC LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![lim], |r| {
                let circle_raw: String = r.get(3)?;
                let links_raw: String = r.get(7)?;
                Ok(ContactMomentItem {
                    tid: r.get(0)?,
                    contact_id: r.get(1)?,
                    contact_name: r.get(2)?,
                    circle: CircleTier::from_str_lossy(&circle_raw),
                    timestamp: r.get(4)?,
                    time_str: r.get(5)?,
                    content: r.get(6)?,
                    links: serde_json::from_str(&links_raw).unwrap_or_default(),
                })
            })?;
            for row in rows {
                out.push(row?);
            }
        }
        Ok(out)
    }

    /// 批量拉取多个非家人联系人的近期朋友圈动态，按 contact_id 分组并各自截断至 per_contact_limit。
    pub fn list_contact_moments_for_contacts(
        &self,
        contact_ids: &[String],
        per_contact_limit: usize,
    ) -> Result<HashMap<String, Vec<ContactMomentItem>>> {
        let mut grouped: HashMap<String, Vec<ContactMomentItem>> = HashMap::new();
        if contact_ids.is_empty() {
            return Ok(grouped);
        }
        let per_cap = per_contact_limit.clamp(1, 20);
        for chunk in contact_ids.chunks(500) {
            let placeholders = vec!["?"; chunk.len()].join(",");
            let sql = format!(
                "SELECT tid, contact_id, contact_name, circle, timestamp, time_str, content, links_json
                 FROM contact_moments
                 WHERE contact_id IN ({placeholders}) AND circle != 'family_inner'
                 ORDER BY timestamp DESC"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(chunk.iter()), |r| {
                let circle_raw: String = r.get(3)?;
                let links_raw: String = r.get(7)?;
                Ok(ContactMomentItem {
                    tid: r.get(0)?,
                    contact_id: r.get(1)?,
                    contact_name: r.get(2)?,
                    circle: CircleTier::from_str_lossy(&circle_raw),
                    timestamp: r.get(4)?,
                    time_str: r.get(5)?,
                    content: r.get(6)?,
                    links: serde_json::from_str(&links_raw).unwrap_or_default(),
                })
            })?;
            for item in rows.flatten() {
                let entry = grouped.entry(item.contact_id.clone()).or_default();
                if entry.len() < per_cap {
                    entry.push(item);
                }
            }
        }
        Ok(grouped)
    }

    pub fn load_agent_persona(&self) -> Result<PersonalAgentPersona> {
        match self.engine_get("personal_agent_persona_v1")? {
            Some(raw) => Ok(serde_json::from_str(&raw).unwrap_or_default()),
            None => Ok(PersonalAgentPersona::default()),
        }
    }

    pub fn save_agent_persona(&self, persona: &PersonalAgentPersona) -> Result<PersonalAgentPersona> {
        let mut next = persona.clone();
        if next.updated_ts <= 0 {
            next.updated_ts = chrono::Utc::now().timestamp();
        }
        let raw = serde_json::to_string(&next)
            .map_err(|e| WeSlackError::StorageIo(format!("序列化分身人设失败: {}", e)))?;
        self.engine_set("personal_agent_persona_v1", &raw)?;
        Ok(next)
    }

    pub fn get_memory_profile(&self, memory_id: &str) -> Result<Option<MemoryProfile>> {
        let row = self
            .conn
            .query_row(
                "SELECT memory_id, kind, title, subtitle, circle, summary,
                        key_facts_json, commitments_json, preferences_json,
                        linked_session_ids_json, linked_channel_id, workspace_path,
                        recent_files_json, pinned, manual_notes, source_count, updated_ts
                 FROM memory_profiles WHERE memory_id = ?1 LIMIT 1",
                params![memory_id],
                map_memory_profile_row,
            )
            .optional()?;
        Ok(row)
    }

    pub fn upsert_memory_profile(
        &self,
        incoming: &MemoryProfile,
        preserve_manual: bool,
    ) -> Result<MemoryProfile> {
        let mut merged = incoming.clone();
        if preserve_manual {
            if let Some(prev) = self.get_memory_profile(&incoming.memory_id)? {
                merged.pinned = prev.pinned || incoming.pinned;
                if !prev.manual_notes.trim().is_empty() && incoming.manual_notes.trim().is_empty() {
                    merged.manual_notes = prev.manual_notes;
                }
                for pref in prev.preferences {
                    if !pref.trim().is_empty() && !merged.preferences.iter().any(|p| p == &pref) {
                        merged.preferences.push(pref);
                    }
                }
                for fact in prev.key_facts {
                    if !fact.trim().is_empty()
                        && merged.key_facts.len() < 16
                        && !merged.key_facts.iter().any(|f| f == &fact)
                    {
                        merged.key_facts.push(fact);
                    }
                }
                if prev.circle == CircleTier::FamilyInner {
                    merged.circle = CircleTier::FamilyInner;
                }
            }
        }

        let key_facts_json = serde_json::to_string(&merged.key_facts).unwrap_or_else(|_| "[]".into());
        let commitments_json =
            serde_json::to_string(&merged.commitments).unwrap_or_else(|_| "[]".into());
        let preferences_json =
            serde_json::to_string(&merged.preferences).unwrap_or_else(|_| "[]".into());
        let sessions_json =
            serde_json::to_string(&merged.linked_session_ids).unwrap_or_else(|_| "[]".into());
        let files_json =
            serde_json::to_string(&merged.recent_files).unwrap_or_else(|_| "[]".into());

        self.conn.execute(
            "INSERT INTO memory_profiles(
                memory_id, kind, title, subtitle, circle, summary,
                key_facts_json, commitments_json, preferences_json,
                linked_session_ids_json, linked_channel_id, workspace_path,
                recent_files_json, pinned, manual_notes, source_count, updated_ts
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
             ON CONFLICT(memory_id) DO UPDATE SET
                kind = excluded.kind,
                title = excluded.title,
                subtitle = excluded.subtitle,
                circle = excluded.circle,
                summary = excluded.summary,
                key_facts_json = excluded.key_facts_json,
                commitments_json = excluded.commitments_json,
                preferences_json = excluded.preferences_json,
                linked_session_ids_json = excluded.linked_session_ids_json,
                linked_channel_id = excluded.linked_channel_id,
                workspace_path = excluded.workspace_path,
                recent_files_json = excluded.recent_files_json,
                pinned = excluded.pinned,
                manual_notes = excluded.manual_notes,
                source_count = excluded.source_count,
                updated_ts = excluded.updated_ts",
            params![
                merged.memory_id,
                merged.kind.as_str(),
                merged.title,
                merged.subtitle,
                merged.circle.as_str(),
                merged.summary,
                key_facts_json,
                commitments_json,
                preferences_json,
                sessions_json,
                merged.linked_channel_id,
                merged.workspace_path,
                files_json,
                i32::from(merged.pinned),
                merged.manual_notes,
                merged.source_count as i64,
                merged.updated_ts
            ],
        )?;
        Ok(merged)
    }

    pub fn list_memory_profiles(
        &self,
        kind: Option<MemoryEntityKind>,
        query: &str,
        include_family: bool,
        limit: usize,
    ) -> Result<Vec<MemoryProfile>> {
        let lim = limit.clamp(1, 5000) as i64;
        let q = query.trim().to_lowercase();
        let terms: Vec<&str> = q.split_whitespace().collect();
        let mut collected: Vec<MemoryProfile> = Vec::new();
        if let Some(k) = kind {
            let mut stmt = self.conn.prepare_cached(
                "SELECT memory_id, kind, title, subtitle, circle, summary,
                        key_facts_json, commitments_json, preferences_json,
                        linked_session_ids_json, linked_channel_id, workspace_path,
                        recent_files_json, pinned, manual_notes, source_count, updated_ts
                 FROM memory_profiles
                 WHERE kind = ?1
                 ORDER BY pinned DESC, updated_ts DESC
                 LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![k.as_str(), lim * 3], map_memory_profile_row)?;
            for row in rows {
                collected.push(row?);
            }
        } else {
            let mut stmt = self.conn.prepare_cached(
                "SELECT memory_id, kind, title, subtitle, circle, summary,
                        key_facts_json, commitments_json, preferences_json,
                        linked_session_ids_json, linked_channel_id, workspace_path,
                        recent_files_json, pinned, manual_notes, source_count, updated_ts
                 FROM memory_profiles
                 ORDER BY pinned DESC, updated_ts DESC
                 LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![lim * 3], map_memory_profile_row)?;
            for row in rows {
                collected.push(row?);
            }
        }
        let mut out = Vec::new();
        for item in collected {
            if !include_family && item.circle == CircleTier::FamilyInner {
                continue;
            }
            if !terms.is_empty() {
                let haystack = format!(
                    "{} {} {} {} {} {} {}",
                    item.title,
                    item.subtitle,
                    item.summary,
                    item.manual_notes,
                    item.key_facts.join(" "),
                    item.commitments.join(" "),
                    item.preferences.join(" ")
                )
                .to_lowercase();
                if !terms.iter().all(|t| haystack.contains(t)) {
                    continue;
                }
            }
            out.push(item);
            if out.len() >= limit.clamp(1, 200) {
                break;
            }
        }
        Ok(out)
    }

    pub fn delete_memory_profile(&self, memory_id: &str) -> Result<bool> {
        let _ = self.conn.execute(
            "DELETE FROM memory_facts WHERE memory_id = ?1",
            params![memory_id],
        );
        let changed = self.conn.execute(
            "DELETE FROM memory_profiles WHERE memory_id = ?1",
            params![memory_id],
        )?;
        Ok(changed > 0)
    }

    /// 幂等写入带来源溯源与状态标记的记忆事实条目。
    pub fn upsert_memory_fact(&self, fact: &MemoryFactClaim) -> Result<()> {
        self.conn.execute(
            "INSERT INTO memory_facts(
                fact_id, memory_id, category, claim_text, normalized_val,
                source_msg_id, source_session_id, source_ts, status, superseded_by, updated_at_ts
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(fact_id) DO UPDATE SET
                claim_text = excluded.claim_text,
                normalized_val = excluded.normalized_val,
                status = CASE
                    WHEN memory_facts.status = 'superseded' AND excluded.status = 'active' THEN 'superseded'
                    ELSE excluded.status
                END,
                superseded_by = COALESCE(memory_facts.superseded_by, excluded.superseded_by),
                updated_at_ts = excluded.updated_at_ts",
            params![
                fact.fact_id,
                fact.memory_id,
                fact.category,
                fact.claim_text,
                fact.normalized_val,
                fact.source_msg_id,
                fact.source_session_id,
                fact.source_ts,
                fact.status,
                fact.superseded_by,
                fact.updated_at_ts
            ],
        )?;
        Ok(())
    }

    pub fn list_memory_facts(
        &self,
        memory_id: &str,
        include_superseded: bool,
    ) -> Result<Vec<MemoryFactClaim>> {
        let sql = if include_superseded {
            "SELECT fact_id, memory_id, category, claim_text, normalized_val,
                    source_msg_id, source_session_id, source_ts, status, superseded_by, updated_at_ts
             FROM memory_facts
             WHERE memory_id = ?1
             ORDER BY source_ts DESC, updated_at_ts DESC
             LIMIT 100"
        } else {
            "SELECT fact_id, memory_id, category, claim_text, normalized_val,
                    source_msg_id, source_session_id, source_ts, status, superseded_by, updated_at_ts
             FROM memory_facts
             WHERE memory_id = ?1 AND status != 'superseded'
             ORDER BY source_ts DESC, updated_at_ts DESC
             LIMIT 100"
        };
        let mut stmt = self.conn.prepare(sql)?;
        let rows = stmt.query_map(params![memory_id], |r| {
            Ok(MemoryFactClaim {
                fact_id: r.get(0)?,
                memory_id: r.get(1)?,
                category: r.get(2)?,
                claim_text: r.get(3)?,
                normalized_val: r.get(4)?,
                source_msg_id: r.get(5)?,
                source_session_id: r.get(6)?,
                source_ts: r.get(7)?,
                status: r.get(8)?,
                superseded_by: r.get(9)?,
                updated_at_ts: r.get(10)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// 将同一档案与类别下的旧事实标记为 `superseded`（时间更新或用户拍板裁决）。
    pub fn supersede_memory_facts_in_category(
        &self,
        memory_id: &str,
        category: &str,
        keep_fact_id: &str,
        newer_ts_limit: Option<i64>,
        now_ts: i64,
    ) -> Result<usize> {
        let changed = match newer_ts_limit {
            Some(max_ts) => self.conn.execute(
                "UPDATE memory_facts
                 SET status = 'superseded', superseded_by = ?1, updated_at_ts = ?2
                 WHERE memory_id = ?3 AND category = ?4 AND fact_id != ?1
                   AND status != 'superseded' AND source_ts <= ?5",
                params![keep_fact_id, now_ts, memory_id, category, max_ts],
            )?,
            None => self.conn.execute(
                "UPDATE memory_facts
                 SET status = 'superseded', superseded_by = ?1, updated_at_ts = ?2
                 WHERE memory_id = ?3 AND category = ?4 AND fact_id != ?1
                   AND status != 'superseded'",
                params![keep_fact_id, now_ts, memory_id, category],
            )?,
        };
        Ok(changed)
    }

    pub fn update_memory_conflict_alerts(
        &self,
        memory_id: &str,
        alerts: &[String],
    ) -> Result<()> {
        let raw = serde_json::to_string(alerts).unwrap_or_else(|_| "[]".to_string());
        self.conn.execute(
            "UPDATE memory_profiles SET conflict_alerts_json = ?1 WHERE memory_id = ?2",
            params![raw, memory_id],
        )?;
        Ok(())
    }

    pub fn get_memory_conflict_alerts_stored(&self, memory_id: &str) -> Result<Vec<String>> {
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT conflict_alerts_json FROM memory_profiles WHERE memory_id = ?1 LIMIT 1",
                params![memory_id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(raw
            .as_deref()
            .and_then(|s| serde_json::from_str::<Vec<String>>(s).ok())
            .unwrap_or_default())
    }

    pub fn get_cached_daily_brief(
        &self,
        date_key: &str,
        mode: &str,
    ) -> Result<Option<(u64, String, i64)>> {
        let row = self
            .conn
            .query_row(
                "SELECT proactive_rev, payload_json, generated_at_ts
                 FROM daily_briefs
                 WHERE date_key = ?1 AND mode = ?2
                 LIMIT 1",
                params![date_key, mode],
                |r| Ok((r.get::<_, i64>(0)? as u64, r.get::<_, String>(1)?, r.get::<_, i64>(2)?)),
            )
            .optional()?;
        Ok(row)
    }

    pub fn save_daily_brief(
        &self,
        brief_id: &str,
        date_key: &str,
        mode: &str,
        proactive_rev: u64,
        payload_json: &str,
        generated_at_ts: i64,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO daily_briefs(brief_id, date_key, mode, proactive_rev, payload_json, generated_at_ts)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(date_key, mode) DO UPDATE SET
                brief_id = excluded.brief_id,
                proactive_rev = excluded.proactive_rev,
                payload_json = excluded.payload_json,
                generated_at_ts = excluded.generated_at_ts",
            params![
                brief_id,
                date_key,
                mode,
                proactive_rev as i64,
                payload_json,
                generated_at_ts
            ],
        )?;
        Ok(())
    }

    /// 生成今日新晨/晚报前，自动把历史未关的旧 `daily-brief` 卡片归档为 `auto_resolved`，杜绝简报堆积。
    pub fn auto_resolve_open_daily_briefs(
        &self,
        keep_dedup_key: &str,
        now_ts: i64,
    ) -> Result<usize> {
        let changed = self.conn.execute(
            "UPDATE proactive_items
             SET status = 'auto_resolved', updated_at_ts = ?1
             WHERE session_id = 'daily-brief'
               AND status IN ('pending', 'notified', 'snoozed')
               AND dedup_key != ?2",
            params![now_ts, keep_dedup_key],
        )?;
        if changed > 0 {
            let _ = self.bump_proactive_rev();
        }
        Ok(changed)
    }

    /// 检测库中是否存在真实 `wechat_vault` 同步来的消息（区分真实主理人库与合成单元测试夹具库）。
    pub fn has_real_vault_messages(&self) -> Result<bool> {
        let exists: Option<i64> = self
            .conn
            .prepare_cached(
                "SELECT 1 FROM messages WHERE source_channel = 'wechat_vault' AND message_id LIKE 'vault-%' LIMIT 1",
            )?
            .query_row([], |r| r.get(0))
            .optional()?;
        Ok(exists.is_some())
    }

    /// 提取主理人最近发出的纯文本样本（用于习得本人真实微信说话口吻）。
    pub fn list_recent_owner_messages(
        &self,
        owner_identities: &std::collections::HashSet<String>,
        limit: usize,
    ) -> Result<Vec<String>> {
        if owner_identities.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = self.conn.prepare(
            "SELECT m.sender_id, m.sender_name, m.display_text
             FROM messages m
             JOIN sessions s ON s.session_id = m.session_id
             WHERE s.whitelisted = 1
               AND s.blacklisted = 0
               AND s.circle != 'family_inner'
               AND m.msg_type = 'text'
               AND m.degradation = 'none'
               AND m.session_id != 'filehelper'
               AND m.session_id != 'paste-archive'
             ORDER BY m.timestamp DESC
             LIMIT 400",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows.flatten() {
            let (sid, sname, text) = row;
            let sid_l = sid.trim().to_lowercase();
            let sname_l = sname.trim().to_lowercase();
            if !owner_identities.contains(&sid_l) && !owner_identities.contains(&sname_l) {
                continue;
            }
            let cleaned = text.trim();
            let len = cleaned.chars().count();
            if !(4..=96).contains(&len) {
                continue;
            }
            if cleaned.starts_with('[')
                || cleaned.contains("http://")
                || cleaned.contains("https://")
                || cleaned.contains("引用 @")
                || cleaned.contains("```")
            {
                continue;
            }
            out.push(cleaned.to_string());
            if out.len() >= limit.clamp(1, 50) {
                break;
            }
        }
        Ok(out)
    }

    /// 统计单个会话在指定时间窗内的「主理人发言数」与「去重发言人数」。
    pub fn session_activity_stats(
        &self,
        session_id: &str,
        owner_identities: &std::collections::HashSet<String>,
        since_ts: i64,
    ) -> Result<(usize, usize)> {
        let mut stmt = self.conn.prepare(
            "SELECT sender_id, sender_name FROM messages
             WHERE session_id = ?1 AND timestamp >= ?2
             ORDER BY timestamp DESC LIMIT 200",
        )?;
        let rows = stmt.query_map(params![session_id, since_ts], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        let mut owner_msgs = 0usize;
        let mut senders = std::collections::HashSet::new();
        for (sid, sname) in rows.flatten() {
            let sid_l = sid.trim().to_lowercase();
            let sname_l = sname.trim().to_lowercase();
            if owner_identities.contains(&sid_l) || owner_identities.contains(&sname_l) {
                owner_msgs += 1;
            }
            let key = if !sname_l.is_empty() && sname_l != "群成员" {
                sname_l
            } else {
                sid_l
            };
            if !key.is_empty() {
                senders.insert(key);
            }
        }
        Ok((owner_msgs, senders.len()))
    }

    fn media_backoff_clause(&self, modality: &str) -> Option<String> {
        let exists: bool = self
            .conn
            .query_row(
                "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'media_perception_attempts' LIMIT 1",
                [],
                |_| Ok(true),
            )
            .optional()
            .ok()
            .flatten()
            .unwrap_or(false);
        if !exists {
            return None;
        }
        let mut cols = HashSet::new();
        if let Ok(mut stmt) = self.conn.prepare("PRAGMA table_info(media_perception_attempts)") {
            if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(1)) {
                for name in rows.flatten() {
                    cols.insert(name);
                }
            }
        }
        if !cols.contains("message_id") {
            return None;
        }
        let mod_filter = if cols.contains("modality") {
            format!("AND mpa.modality = '{modality}'")
        } else if cols.contains("kind") {
            format!("AND mpa.kind = '{modality}'")
        } else {
            String::new()
        };
        let mut active_conds = Vec::new();
        if cols.contains("status") && cols.contains("next_retry_ts") {
            active_conds.push(
                "(mpa.status IN ('done', 'no_text', 'permanent_failed', 'permanent_skip', 'skipped') OR (mpa.status = 'retry' AND mpa.next_retry_ts > ?3))",
            );
        } else {
            if cols.contains("next_retry_ts") {
                active_conds.push("mpa.next_retry_ts > ?3");
            }
            if cols.contains("status") {
                active_conds.push(
                    "mpa.status IN ('permanent_skip', 'no_text', 'done', 'skipped', 'permanent_failed')",
                );
            }
        }
        if cols.contains("permanent") {
            active_conds.push("mpa.permanent != 0");
        }
        if active_conds.is_empty() {
            return None;
        }
        Some(format!(
            "AND NOT EXISTS (
                SELECT 1 FROM media_perception_attempts mpa
                WHERE mpa.message_id = m.message_id {mod_filter}
                  AND ({})
            )",
            active_conds.join(" OR ")
        ))
    }

    /// 拉取近窗内优先会话（1:1 私聊、filehelper、家人、活跃交付群、商机跟进）尚未转写的语音消息，自动跳过退避期内的毒丸。
    pub fn list_recent_priority_untranscribed_voices(
        &self,
        since_ts: i64,
        limit: usize,
    ) -> Result<Vec<NormalizedMessage>> {
        let lim = limit.clamp(1, 20) as i64;
        let now_ts = chrono::Utc::now().timestamp();
        let backoff = self.media_backoff_clause("voice");
        let sql = format!(
            "SELECT m.message_id, m.session_id, m.session_title, m.sender_id, m.sender_name,
                    m.timestamp, m.msg_type, m.display_text, m.segmented_terms, m.degradation, m.source_channel
             FROM messages m
             JOIN sessions s ON s.session_id = m.session_id
             WHERE s.whitelisted = 1 AND s.blacklisted = 0
               AND (s.is_group = 0 OR s.session_id = 'filehelper' OR s.circle IN ('family_inner', 'customer_delivery', 'prospect_followup'))
               AND m.timestamp >= ?1
               AND (m.msg_type IN ('voice', 'audio') OR m.display_text LIKE '[语音%')
               AND (m.degradation = 'voice_untranscribed' OR m.display_text LIKE '%暂未转写%')
               AND NOT EXISTS (SELECT 1 FROM voice_transcripts vt WHERE vt.message_id = m.message_id)
               {}
             ORDER BY m.timestamp DESC LIMIT ?2",
            backoff.as_deref().unwrap_or("")
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let mut out = Vec::new();
        if backoff.as_deref().map(|s| s.contains("?3")).unwrap_or(false) {
            let rows = stmt.query_map(params![since_ts, lim, now_ts], map_message_row)?;
            for row in rows {
                out.push(row?);
            }
        } else {
            let rows = stmt.query_map(params![since_ts, lim], map_message_row)?;
            for row in rows {
                out.push(row?);
            }
        }
        Ok(out)
    }

    /// 拉取近窗内优先会话（含 `prospect_followup`）尚未执行端侧 OCR 的图片消息，自动跳过退避期内的毒丸。
    pub fn list_recent_unocrd_image_messages(
        &self,
        since_ts: i64,
        limit: usize,
    ) -> Result<Vec<NormalizedMessage>> {
        let lim = limit.clamp(1, 20) as i64;
        let now_ts = chrono::Utc::now().timestamp();
        let backoff = self.media_backoff_clause("ocr");
        let sql = format!(
            "SELECT m.message_id, m.session_id, m.session_title, m.sender_id, m.sender_name,
                    m.timestamp, m.msg_type, m.display_text, m.segmented_terms, m.degradation, m.source_channel
             FROM messages m
             JOIN sessions s ON s.session_id = m.session_id
             WHERE s.whitelisted = 1 AND s.blacklisted = 0
               AND (s.is_group = 0 OR s.session_id = 'filehelper' OR s.circle IN ('family_inner', 'customer_delivery', 'prospect_followup'))
               AND m.timestamp >= ?1
               AND m.msg_type = 'image'
               AND NOT EXISTS (SELECT 1 FROM image_ocr_records ocr WHERE ocr.message_id = m.message_id)
               {}
             ORDER BY m.timestamp DESC LIMIT ?2",
            backoff.as_deref().unwrap_or("")
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let mut out = Vec::new();
        if backoff.as_deref().map(|s| s.contains("?3")).unwrap_or(false) {
            let rows = stmt.query_map(params![since_ts, lim, now_ts], map_message_row)?;
            for row in rows {
                out.push(row?);
            }
        } else {
            let rows = stmt.query_map(params![since_ts, lim], map_message_row)?;
            for row in rows {
                out.push(row?);
            }
        }
        Ok(out)
    }

    /// 语音转写或图片 OCR 落地后，顺手刷新引用该消息的未决任务与主动卡片文案。
    pub fn update_open_items_for_transcribed_message(
        &self,
        message_id: &str,
        new_display_text: &str,
    ) -> Result<()> {
        let clean = new_display_text.trim();
        if clean.is_empty() {
            return Ok(());
        }
        let like_pat = format!("%{}%", message_id);
        let short_clean: String = clean.chars().take(120).collect();
        let _ = self.conn.execute(
            "UPDATE agent_tasks
             SET title = CASE
                     WHEN title LIKE '%暂未转写%' OR title LIKE '%未解密%' THEN ?2
                     ELSE title
                 END,
                 trigger_text = CASE
                     WHEN trigger_text LIKE '%暂未转写%' OR trigger_text LIKE '%未解密%' THEN ?3
                     ELSE trigger_text
                 END
             WHERE status IN ('proposed', 'needs_confirmation')
               AND source_message_ids_json LIKE ?1",
            params![like_pat, short_clean, clean],
        );
        let session_id: String = self
            .conn
            .query_row(
                "SELECT session_id FROM messages WHERE message_id = ?1 LIMIT 1",
                params![message_id],
                |r| r.get(0),
            )
            .unwrap_or_default();
        let _ = self.conn.execute(
            "UPDATE proactive_items
             SET title = CASE
                     WHEN title LIKE '%暂未转写%' OR title LIKE '%未解密%' THEN ?2
                     ELSE title
                 END,
                 summary = CASE
                     WHEN summary LIKE '%暂未转写%' OR summary LIKE '%未解密%' THEN ?3
                     ELSE summary
                 END,
                 evidence_excerpt = CASE
                     WHEN evidence_excerpt LIKE '%暂未转写%' OR evidence_excerpt LIKE '%未解密%' THEN ?3
                     ELSE evidence_excerpt
                 END
             WHERE status IN ('pending', 'notified', 'snoozed')
               AND (
                   item_id LIKE ?1
                   OR dedup_key LIKE ?1
                   OR (
                       ?4 != ''
                       AND session_id = ?4
                       AND (
                           title LIKE '%暂未转写%'
                           OR summary LIKE '%暂未转写%'
                           OR evidence_excerpt LIKE '%暂未转写%'
                           OR title LIKE '%未解密%'
                           OR summary LIKE '%未解密%'
                           OR evidence_excerpt LIKE '%未解密%'
                       )
                   )
               )",
            params![like_pat, short_clean, clean, session_id],
        );
        let _ = self.bump_proactive_rev();
        Ok(())
    }

    /// 清理非置顶、非内建、无人工锁定话轮的冗余噪声虚拟频道。
    pub fn delete_non_pinned_virtual_channel(&self, channel_id: &str) -> Result<bool> {
        if channel_id == TRIAGE_INBOX_CHANNEL_ID || channel_id == crate::models::FAMILY_PRIVATE_CHANNEL_ID {
            return Ok(false);
        }
        let locked_cnt: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM message_spans WHERE channel_id = ?1 AND manually_locked = 1",
            params![channel_id],
            |r| r.get(0),
        )?;
        if locked_cnt > 0 {
            return Ok(false);
        }
        let _ = self.conn.execute(
            "DELETE FROM span_messages WHERE span_id IN (SELECT span_id FROM message_spans WHERE channel_id = ?1)",
            params![channel_id],
        );
        let _ = self.conn.execute(
            "DELETE FROM message_spans WHERE channel_id = ?1",
            params![channel_id],
        );
        let _ = self.conn.execute(
            "DELETE FROM channel_anchors WHERE channel_id = ?1",
            params![channel_id],
        );
        let changed = self.conn.execute(
            "DELETE FROM virtual_channels WHERE channel_id = ?1 AND pinned = 0",
            params![channel_id],
        )?;
        Ok(changed > 0)
    }

    /// 批量更新待办任务计划与预查结果（用于泛个人事务自动预办至待拍板态）。
    pub fn update_agent_task_prepared(
        &self,
        task_id: &str,
        title: &str,
        plan: &str,
        result: &str,
        status: &str,
        updated_ts: i64,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE agent_tasks
             SET title = ?2, plan = ?3, result = ?4, status = ?5, updated_ts = ?6
             WHERE task_id = ?1",
            params![task_id, title, plan, result, status, updated_ts],
        )?;
        let _ = self.bump_proactive_rev();
        Ok(())
    }

    /// 拉取指定会话最近一次主理人发言时间戳。
    pub fn latest_owner_reply_ts(
        &self,
        session_id: &str,
        owner_identities: &std::collections::HashSet<String>,
    ) -> Result<Option<i64>> {
        let mut stmt = self.conn.prepare(
            "SELECT sender_id, sender_name, timestamp FROM messages
             WHERE session_id = ?1 ORDER BY timestamp DESC LIMIT 40",
        )?;
        let rows = stmt.query_map(params![session_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        for (sid, sname, ts) in rows.flatten() {
            let sid_l = sid.trim().to_lowercase();
            let sname_l = sname.trim().to_lowercase();
            if owner_identities.contains(&sid_l) || owner_identities.contains(&sname_l) {
                return Ok(Some(ts));
            }
        }
        Ok(None)
    }
}

fn map_memory_profile_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<MemoryProfile> {
    let kind_raw: String = r.get(1)?;
    let circle_raw: String = r.get(4)?;
    let key_facts_raw: String = r.get(6)?;
    let commitments_raw: String = r.get(7)?;
    let preferences_raw: String = r.get(8)?;
    let sessions_raw: String = r.get(9)?;
    let files_raw: String = r.get(12)?;
    Ok(MemoryProfile {
        memory_id: r.get(0)?,
        kind: MemoryEntityKind::parse(&kind_raw),
        title: r.get(2)?,
        subtitle: r.get(3)?,
        circle: CircleTier::from_str_lossy(&circle_raw),
        summary: r.get(5)?,
        key_facts: parse_json_vec(&key_facts_raw),
        commitments: parse_json_vec(&commitments_raw),
        preferences: parse_json_vec(&preferences_raw),
        linked_session_ids: parse_json_vec(&sessions_raw),
        linked_channel_id: r.get(10)?,
        workspace_path: r.get(11)?,
        recent_files: parse_json_vec(&files_raw),
        pinned: r.get::<_, i64>(13)? != 0,
        manual_notes: r.get(14)?,
        source_count: r.get::<_, i64>(15)? as usize,
        updated_ts: r.get(16)?,
    })
}

fn map_agent_chat_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<AgentChat> {
    Ok(AgentChat {
        chat_id: r.get(0)?,
        title: r.get(1)?,
        session_id: r.get(2)?,
        session_title: r.get(3)?,
        channel_id: r.get(4)?,
        agent_id: r.get(5)?,
        session_ref: r.get(6)?,
        status: r.get(7)?,
        last_preview: r.get(8)?,
        turn_count: r.get::<_, i64>(9)? as usize,
        created_ts: r.get(10)?,
        updated_ts: r.get(11)?,
    })
}

fn map_agent_turn_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<AgentChatTurn> {
    let refs_raw: String = r.get(7)?;
    Ok(AgentChatTurn {
        turn_id: r.get(0)?,
        chat_id: r.get(1)?,
        seq: r.get(2)?,
        role: r.get(3)?,
        agent_id: r.get(4)?,
        content: r.get(5)?,
        status: r.get(6)?,
        context_refs: serde_json::from_str(&refs_raw).unwrap_or_default(),
        run_pid: r.get(8)?,
        created_ts: r.get(9)?,
        updated_ts: r.get(10)?,
    })
}

#[allow(clippy::type_complexity)]
fn map_agent_task_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<AgentTask> {
    let ids_raw: String = r.get(5)?;
    let source_message_ids: Vec<String> = serde_json::from_str(&ids_raw).unwrap_or_default();
    Ok(AgentTask {
        task_id: r.get(0)?,
        created_ts: r.get(1)?,
        updated_ts: r.get(2)?,
        source_session_id: r.get(3)?,
        source_session_title: r.get(4)?,
        source_message_ids,
        title: r.get(6)?,
        trigger_text: r.get(7)?,
        status: r.get(8)?,
        plan: r.get(9)?,
        result: r.get(10)?,
        agent_id: r.get(11)?,
        run_pid: r.get(12)?,
    })
}
