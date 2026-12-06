use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum IngestionMode {
    WechatVault,
    VisualOcr,
    LocalStaging,
    ExternalMcp,
    BeeperLocal,
}

impl Default for IngestionMode {
    fn default() -> Self {
        Self::WechatVault
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VaultDatabaseItem {
    pub path: String,
    pub available: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VaultStatusReport {
    pub cli_installed: bool,
    pub vault_ready: bool,
    pub available_db_count: usize,
    pub total_db_count: usize,
    pub databases: Vec<VaultDatabaseItem>,
    pub mode_label: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DegradationKind {
    None,
    VoiceUntranscribed,
    QuoteCollapsed,
    ForwardSummary,
    ImageEncrypted,
}

impl Default for DegradationKind {
    fn default() -> Self {
        Self::None
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatSession {
    pub session_id: String,
    pub title: String,
    pub is_group: bool,
    pub participant_count: usize,
    pub whitelisted: bool,
    pub blacklisted: bool,
    pub last_message_preview: String,
    pub last_active_ts: i64,
    pub message_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContactEntry {
    pub contact_id: String,
    pub display_name: String,
    pub organization_hint: Option<String>,
    pub role_hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawChatMessage {
    pub message_id: String,
    pub session_id: String,
    pub session_title: String,
    pub sender_id: String,
    pub sender_name: String,
    pub timestamp: i64,
    pub msg_type: String,
    pub content: String,
    pub quoted_sender: Option<String>,
    pub quoted_preview: Option<String>,
    pub transcript: Option<String>,
    pub source_channel: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NormalizedMessage {
    pub message_id: String,
    pub session_id: String,
    pub session_title: String,
    pub sender_id: String,
    pub sender_name: String,
    pub timestamp: i64,
    pub msg_type: String,
    pub display_text: String,
    pub segmented_terms: String,
    pub degradation: DegradationKind,
    pub source_channel: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThreadClusterCard {
    pub cluster_id: String,
    pub session_id: String,
    pub topic_title: String,
    pub conclusion: String,
    pub participants: Vec<String>,
    pub pending_decisions: Vec<String>,
    pub message_ids: Vec<String>,
    pub start_ts: i64,
    pub end_ts: i64,
    pub engine_source: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TodoCategory {
    Quote,
    Deadline,
    Commitment,
    MentionMe,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionTodo {
    pub todo_id: String,
    pub session_id: String,
    pub session_title: String,
    pub title: String,
    pub category: TodoCategory,
    pub due_hint: Option<String>,
    pub amount_hint: Option<String>,
    pub owner_name: String,
    pub completed: bool,
    pub source_message_id: String,
    pub source_excerpt: String,
    pub pushed_targets: Vec<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HybridSearchHit {
    pub message: NormalizedMessage,
    pub bm25_rank: Option<usize>,
    pub vector_rank: Option<usize>,
    pub rrf_score: f64,
    pub matched_snippet: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HybridSearchResponse {
    pub query: String,
    pub segmented_query: String,
    pub total_indexed: usize,
    pub elapsed_ms: f64,
    pub hits: Vec<HybridSearchHit>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SidecarSnapPlan {
    pub target_detected: bool,
    pub target_visible: bool,
    pub should_show_sidecar: bool,
    pub snapped_edge: String,
    pub sidecar_rect: Rect,
    pub target_rect: Option<Rect>,
    pub uipi_mismatch: bool,
    pub platform_driver: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub ingestion_mode: IngestionMode,
    #[serde(default = "default_vault_cli_path")]
    pub vault_cli_path: String,
    #[serde(default)]
    pub windows_snapshot_dir: String,
    pub staging_dir: String,
    #[serde(default)]
    pub external_mcp_command: String,
    #[serde(default = "default_beeper_api_base")]
    pub beeper_api_base: String,
    #[serde(default = "default_beeper_token_env")]
    pub beeper_token_env: String,
    pub llm_base_url: String,
    pub llm_model: String,
    pub llm_api_key_env: String,
    pub embedding_dim: usize,
    pub feishu_webhook_url: String,
    pub notion_webhook_url: String,
    pub always_on_top: bool,
    pub auto_snap_wechat: bool,
    pub current_user_aliases: Vec<String>,
}

fn default_vault_cli_path() -> String {
    "~/.local/bin/wechat-vault".to_string()
}

fn default_beeper_api_base() -> String {
    "http://127.0.0.1:23373/v1".to_string()
}

fn default_beeper_token_env() -> String {
    "WESLACK_BEEPER_TOKEN".to_string()
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            ingestion_mode: IngestionMode::WechatVault,
            vault_cli_path: default_vault_cli_path(),
            windows_snapshot_dir: String::new(),
            staging_dir: ".weslack-data/staging".to_string(),
            external_mcp_command: String::new(),
            beeper_api_base: default_beeper_api_base(),
            beeper_token_env: default_beeper_token_env(),
            llm_base_url: "https://api.deepseek.com/v1".to_string(),
            llm_model: "deepseek-chat".to_string(),
            llm_api_key_env: "DEEPSEEK_API_KEY".to_string(),
            embedding_dim: 64,
            feishu_webhook_url: String::new(),
            notion_webhook_url: String::new(),
            always_on_top: true,
            auto_snap_wechat: true,
            current_user_aliases: vec!["@我".to_string(), "@负责人".to_string(), "@业务跟单".to_string()],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebhookDeliveryReceipt {
    pub target: String,
    pub status_code: u16,
    pub delivered_at: String,
    pub mapped_payload: serde_json::Value,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderSlotId {
    Local,
    Byok,
    Cloud,
}

impl Default for ProviderSlotId {
    fn default() -> Self {
        Self::Local
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderProtocol {
    Ollama,
    Openai,
}

/// 面向浏览器与前端的脱敏模型槽位配置：结构体不含 api_key 字段，从类型层面阻断密钥回传。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PublicProviderSlot {
    pub provider_type: ProviderProtocol,
    pub base_url: String,
    pub model: String,
    pub api_key_env: String,
    pub has_key: bool,
    pub has_saved_key: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PublicProviderMap {
    pub local: PublicProviderSlot,
    pub byok: PublicProviderSlot,
    pub cloud: PublicProviderSlot,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PublicCrmConnectorSettings {
    #[serde(default)]
    pub endpoint_url: String,
    #[serde(default)]
    pub tenant_id: String,
    #[serde(default)]
    pub auth_env: String,
    #[serde(default)]
    pub has_auth: bool,
    #[serde(default)]
    pub has_saved_auth: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PublicProviderSettings {
    pub active: ProviderSlotId,
    pub leaves_computer: bool,
    pub destination_host: Option<String>,
    pub active_model: String,
    pub providers: PublicProviderMap,
    #[serde(default)]
    pub crm_connector: PublicCrmConnectorSettings,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CrmQuoteSummary {
    pub quote_no: String,
    pub currency: String,
    pub final_total: f64,
    pub infrastructure_and_service_total: f64,
    pub ad_budget_total: f64,
    pub no_discount: bool,
    pub crm_synced: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crm_lead_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crm_record_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quotes_url: Option<String>,
    pub delivered_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CrmQuoteDeliveryReceipt {
    pub target: String,
    pub status_code: u16,
    pub delivered_at: String,
    pub mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<CrmQuoteSummary>,
    pub mapped_payload: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AnalysisTodoItem {
    pub task: String,
    pub who: String,
    pub due: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReplyDraftItem {
    pub tone: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PersonRolePair {
    pub name: String,
    pub role: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IssueCausePair {
    pub issue: String,
    pub cause: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DecisionReasonPair {
    pub decision: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeepBreakdown {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub key_points: Vec<String>,
    #[serde(default)]
    pub people: Vec<PersonRolePair>,
    #[serde(default)]
    pub problems: Vec<IssueCausePair>,
    #[serde(default)]
    pub decisions: Vec<DecisionReasonPair>,
    #[serde(default)]
    pub facts: Vec<String>,
    #[serde(default)]
    pub takeaways: Vec<String>,
    #[serde(default)]
    pub risks: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AnalysisEntry {
    pub id: i64,
    pub chat: String,
    pub created_at: String,
    pub raw: String,
    pub summary: String,
    pub todos: Vec<AnalysisTodoItem>,
    pub drafts: Vec<ReplyDraftItem>,
    pub deep: DeepBreakdown,
    pub engine_source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crm_quote: Option<CrmQuoteSummary>,
}
