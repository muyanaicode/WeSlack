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

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum CircleTier {
    FamilyInner,
    CustomerDelivery,
    ProspectFollowup,
    NetworkNurture,
    CommunityRadar,
}

impl Default for CircleTier {
    fn default() -> Self {
        Self::CustomerDelivery
    }
}

impl CircleTier {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::FamilyInner => "family_inner",
            Self::CustomerDelivery => "customer_delivery",
            Self::ProspectFollowup => "prospect_followup",
            Self::NetworkNurture => "network_nurture",
            Self::CommunityRadar => "community_radar",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "family_inner" | "family" => Self::FamilyInner,
            "customer_delivery" | "customer" | "delivery" => Self::CustomerDelivery,
            "prospect_followup" | "prospect" | "followup" => Self::ProspectFollowup,
            "network_nurture" | "network" | "friend" => Self::NetworkNurture,
            "community_radar" | "community" | "radar" => Self::CommunityRadar,
            _ => Self::CustomerDelivery,
        }
    }

    pub fn display_label(&self) -> &'static str {
        match self {
            Self::FamilyInner => "家人与至亲",
            Self::CustomerDelivery => "接单与客户服务",
            Self::ProspectFollowup => "商机跟进",
            Self::NetworkNurture => "好友人脉维护",
            Self::CommunityRadar => "社群机会雷达",
        }
    }

    pub fn allows_external_business_sync(&self) -> bool {
        !matches!(self, Self::FamilyInner)
    }

    pub fn infer_from_session(title: &str, is_group: bool, participant_count: usize) -> Self {
        let lower = title.to_lowercase();
        let family_hints = [
            "一家人", "家人", "家族", "爸", "妈", "老婆", "老公", "媳妇", "宝贝", "亲友",
            "相亲相爱", "family", "mom", "dad", "wife", "husband",
        ];
        if family_hints.iter().any(|k| lower.contains(k)) {
            return Self::FamilyInner;
        }
        let delivery_hints = [
            "交付", "项目", "服务", "售后", "跟单", "vip", "订单", "接单", "客户", "对接",
            "执行", "实施", "支持",
        ];
        if delivery_hints.iter().any(|k| lower.contains(k)) {
            return Self::CustomerDelivery;
        }
        let prospect_hints = [
            "报价", "咨询", "评估", "商务", "洽谈", "方案", "意向", "寻访", "采购", "合作",
        ];
        if prospect_hints.iter().any(|k| lower.contains(k)) {
            return Self::ProspectFollowup;
        }
        let community_hints = [
            "社群", "交流群", "交流", "开源", "社区", "答疑", "课程", "学习", "联盟", "协会",
            "俱乐部", "出海群", "创业群", "资源群", "大会", "行业群", "同城", "羽毛球", "约球",
            "community", "水果", "团购", "福利", "出口", "汽车", "训练营", "讲座", "生活笔记",
            "粉丝", "读者",
        ];
        if is_group && (participant_count >= 15 || community_hints.iter().any(|k| lower.contains(k)))
        {
            return Self::CommunityRadar;
        }
        if !is_group {
            return Self::NetworkNurture;
        }
        Self::CustomerDelivery
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum SessionRoutingMode {
    Auto,
    Dedicated,
    MultiplexedHub,
    RadarPool,
    FamilyLocked,
}

impl Default for SessionRoutingMode {
    fn default() -> Self {
        Self::Auto
    }
}

impl SessionRoutingMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Dedicated => "dedicated",
            Self::MultiplexedHub => "multiplexed_hub",
            Self::RadarPool => "radar_pool",
            Self::FamilyLocked => "family_locked",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "dedicated" => Self::Dedicated,
            "multiplexed_hub" | "hub" => Self::MultiplexedHub,
            "radar_pool" | "radar" => Self::RadarPool,
            "family_locked" | "family" => Self::FamilyLocked,
            _ => Self::Auto,
        }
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
    #[serde(default)]
    pub circle: CircleTier,
    #[serde(default)]
    pub proactive_muted: bool,
    #[serde(default)]
    pub routing_mode: SessionRoutingMode,
    #[serde(default)]
    pub bound_channel_id: Option<String>,
    #[serde(default)]
    pub agent_paused_until: i64,
    #[serde(default)]
    pub pause_reason: String,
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
    #[serde(default)]
    pub target_title: Option<String>,
    #[serde(default)]
    pub wechat_frontmost: bool,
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
    #[serde(default)]
    pub wecom_webhook_url: String,
    #[serde(default)]
    pub dingtalk_webhook_url: String,
    pub always_on_top: bool,
    pub auto_snap_wechat: bool,
    #[serde(default = "default_true")]
    pub snap_to_wechat_right: bool,
    #[serde(default)]
    pub product_catalog_dir: String,
    #[serde(default)]
    pub quote_template_dir: String,
    #[serde(default = "default_export_output_dir")]
    pub export_output_dir: String,
    #[serde(default)]
    pub usd_cny_rate: Option<f64>,
    #[serde(default)]
    pub daily_token_limit: Option<u64>,
    pub current_user_aliases: Vec<String>,
}

fn default_export_output_dir() -> String {
    "~/Downloads/WeSlack-Exports".to_string()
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
            wecom_webhook_url: String::new(),
            dingtalk_webhook_url: String::new(),
            always_on_top: true,
            auto_snap_wechat: true,
            snap_to_wechat_right: true,
            product_catalog_dir: String::new(),
            quote_template_dir: String::new(),
            export_output_dir: default_export_output_dir(),
            usd_cny_rate: None,
            daily_token_limit: None,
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
    LocalAgent,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ApiProtocolMode {
    #[default]
    ChatCompletions,
    Responses,
}

/// 面向浏览器与前端的脱敏模型槽位配置：结构体不含 api_key 字段，从类型层面阻断密钥回传。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PublicProviderSlot {
    pub provider_type: ProviderProtocol,
    pub base_url: String,
    pub model: String,
    pub api_key_env: String,
    #[serde(default)]
    pub api_protocol: ApiProtocolMode,
    #[serde(default)]
    pub vision_enabled: bool,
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

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MaterialKind {
    File,
    Link,
    Snippet,
}

impl Default for MaterialKind {
    fn default() -> Self {
        Self::Snippet
    }
}

impl MaterialKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Link => "link",
            Self::Snippet => "snippet",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "file" => Self::File,
            "link" | "url" => Self::Link,
            _ => Self::Snippet,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MaterialAsset {
    pub asset_id: String,
    pub title: String,
    pub kind: MaterialKind,
    pub file_path: String,
    pub content_or_url: String,
    pub tags: String,
    pub use_count: usize,
    pub last_used_ts: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WatchSubscription {
    pub sub_id: String,
    pub name: String,
    pub intent_query: String,
    pub exclude_keywords: String,
    pub scope_circles: Vec<CircleTier>,
    pub notify_level: String,
    pub enabled: bool,
    pub hit_count: usize,
    pub created_at: i64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProactiveKind {
    FamilyCare,
    OrderOrService,
    OpportunityRadar,
    FollowupNudge,
    FriendNurture,
    ScheduledReminder,
    FactConflict,
    DailyBrief,
}

impl ProactiveKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::FamilyCare => "family_care",
            Self::OrderOrService => "order_or_service",
            Self::OpportunityRadar => "opportunity_radar",
            Self::FollowupNudge => "followup_nudge",
            Self::FriendNurture => "friend_nurture",
            Self::ScheduledReminder => "scheduled_reminder",
            Self::FactConflict => "fact_conflict",
            Self::DailyBrief => "daily_brief",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "family_care" => Self::FamilyCare,
            "order_or_service" => Self::OrderOrService,
            "opportunity_radar" => Self::OpportunityRadar,
            "followup_nudge" => Self::FollowupNudge,
            "friend_nurture" => Self::FriendNurture,
            "scheduled_reminder" => Self::ScheduledReminder,
            "fact_conflict" => Self::FactConflict,
            "daily_brief" => Self::DailyBrief,
            _ => Self::OrderOrService,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProactivePriority {
    P0Urgent,
    P1Important,
    P2Digest,
}

impl ProactivePriority {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::P0Urgent => "p0_urgent",
            Self::P1Important => "p1_important",
            Self::P2Digest => "p2_digest",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "p0_urgent" | "p0" => Self::P0Urgent,
            "p2_digest" | "p2" => Self::P2Digest,
            _ => Self::P1Important,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProactiveStatus {
    Pending,
    Notified,
    Snoozed,
    Done,
    AutoResolved,
    Dismissed,
}

impl ProactiveStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Notified => "notified",
            Self::Snoozed => "snoozed",
            Self::Done => "done",
            Self::AutoResolved => "auto_resolved",
            Self::Dismissed => "dismissed",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "pending" => Self::Pending,
            "notified" => Self::Notified,
            "snoozed" => Self::Snoozed,
            "done" => Self::Done,
            "auto_resolved" => Self::AutoResolved,
            "dismissed" => Self::Dismissed,
            _ => Self::Pending,
        }
    }

    pub fn is_open(&self) -> bool {
        matches!(self, Self::Pending | Self::Notified | Self::Snoozed)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProactiveItem {
    pub item_id: String,
    pub dedup_key: String,
    pub kind: ProactiveKind,
    pub circle: CircleTier,
    pub priority: ProactivePriority,
    pub status: ProactiveStatus,
    pub session_id: String,
    pub session_title: String,
    pub title: String,
    pub summary: String,
    pub evidence_excerpt: String,
    pub suggested_reply: String,
    #[serde(default)]
    pub matched_materials: Vec<MaterialAsset>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscription_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_at_ts: Option<i64>,
    #[serde(default)]
    pub remind_at_ts: Option<i64>,
    #[serde(default)]
    pub notified_at_ts: Option<i64>,
    pub created_at_ts: i64,
    pub updated_at_ts: i64,
    #[serde(default = "default_waiting_on_owner")]
    pub waiting_on: String,
}

fn default_waiting_on_owner() -> String {
    "owner".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProactiveSettings {
    #[serde(default = "default_true")]
    pub daemon_enabled: bool,
    #[serde(default = "default_true")]
    pub auto_dispatch_delivery: bool,
    #[serde(default = "default_true")]
    pub desktop_notifications: bool,
    #[serde(default)]
    pub autostart_enabled: bool,
    #[serde(default = "default_quiet_start")]
    pub quiet_hours_start: String,
    #[serde(default = "default_quiet_end")]
    pub quiet_hours_end: String,
    #[serde(default = "default_true")]
    pub family_bypass_quiet_hours: bool,
    #[serde(default = "default_customer_sla")]
    pub customer_sla_minutes: u32,
    #[serde(default = "default_prospect_hours")]
    pub prospect_followup_hours: u32,
    #[serde(default = "default_friend_days")]
    pub friend_nurture_days: u32,
    #[serde(default = "default_cooldown_min")]
    pub session_cooldown_minutes: u32,
    #[serde(default = "default_morning_brief")]
    pub morning_brief_time: String,
    #[serde(default = "default_evening_brief")]
    pub evening_brief_time: String,
    #[serde(default)]
    pub mobile_alert_webhook_url: String,
    #[serde(default = "default_owner_takeover_pause_hours")]
    pub owner_takeover_pause_hours: u32,
    #[serde(default = "default_max_mobile_alerts_per_hour")]
    pub max_mobile_alerts_per_hour: u32,
}

fn default_owner_takeover_pause_hours() -> u32 {
    6
}
fn default_max_mobile_alerts_per_hour() -> u32 {
    8
}

fn default_true() -> bool {
    true
}
fn default_quiet_start() -> String {
    "22:30".to_string()
}
fn default_quiet_end() -> String {
    "08:30".to_string()
}
fn default_customer_sla() -> u32 {
    30
}
fn default_prospect_hours() -> u32 {
    48
}
fn default_friend_days() -> u32 {
    30
}
fn default_cooldown_min() -> u32 {
    30
}
fn default_morning_brief() -> String {
    "08:45".to_string()
}
fn default_evening_brief() -> String {
    "18:30".to_string()
}

impl Default for ProactiveSettings {
    fn default() -> Self {
        Self {
            daemon_enabled: true,
            auto_dispatch_delivery: true,
            desktop_notifications: true,
            autostart_enabled: false,
            quiet_hours_start: default_quiet_start(),
            quiet_hours_end: default_quiet_end(),
            family_bypass_quiet_hours: true,
            customer_sla_minutes: default_customer_sla(),
            prospect_followup_hours: default_prospect_hours(),
            friend_nurture_days: default_friend_days(),
            session_cooldown_minutes: default_cooldown_min(),
            morning_brief_time: default_morning_brief(),
            evening_brief_time: default_evening_brief(),
            mobile_alert_webhook_url: String::new(),
            owner_takeover_pause_hours: default_owner_takeover_pause_hours(),
            max_mobile_alerts_per_hour: default_max_mobile_alerts_per_hour(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DaemonRuntimeStatus {
    pub running: bool,
    pub pid: Option<u32>,
    pub last_tick_ts: i64,
    pub last_cdc_ts: i64,
    pub proactive_rev: u64,
    pub pending_p0_count: usize,
    pub pending_total_count: usize,
    pub autostart_installed: bool,
    pub mode_label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_sync_error: Option<String>,
}

pub const TRIAGE_INBOX_CHANNEL_ID: &str = "ch-inbox-triage";
pub const FAMILY_PRIVATE_CHANNEL_ID: &str = "ch-family-private";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ChannelKind {
    TriageInbox,
    CustomerDeal,
    PartnerOps,
    TopicRadar,
    FamilyPrivate,
}

impl Default for ChannelKind {
    fn default() -> Self {
        Self::CustomerDeal
    }
}

impl ChannelKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::TriageInbox => "triage_inbox",
            Self::CustomerDeal => "customer_deal",
            Self::PartnerOps => "partner_ops",
            Self::TopicRadar => "topic_radar",
            Self::FamilyPrivate => "family_private",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "triage_inbox" | "triage" | "inbox" => Self::TriageInbox,
            "partner_ops" | "partner" => Self::PartnerOps,
            "topic_radar" | "radar" => Self::TopicRadar,
            "family_private" | "family" => Self::FamilyPrivate,
            _ => Self::CustomerDeal,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum AnchorType {
    Domain,
    CompanyName,
    ExternalPerson,
    FilePrefix,
    KeywordPhrase,
}

impl AnchorType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Domain => "domain",
            Self::CompanyName => "company_name",
            Self::ExternalPerson => "external_person",
            Self::FilePrefix => "file_prefix",
            Self::KeywordPhrase => "keyword_phrase",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "domain" => Self::Domain,
            "external_person" | "person" => Self::ExternalPerson,
            "file_prefix" | "file" => Self::FilePrefix,
            "keyword_phrase" | "keyword" => Self::KeywordPhrase,
            _ => Self::CompanyName,
        }
    }

    pub fn default_weight(&self) -> f32 {
        match self {
            Self::Domain => 1.0,
            Self::CompanyName => 0.95,
            Self::ExternalPerson => 0.90,
            Self::FilePrefix => 0.90,
            Self::KeywordPhrase => 0.55,
        }
    }

    pub fn default_is_mutex(&self) -> bool {
        !matches!(self, Self::KeywordPhrase)
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum VisibilityLane {
    CustomerFacing,
    InternalBackchannel,
    RadarSignal,
}

impl Default for VisibilityLane {
    fn default() -> Self {
        Self::CustomerFacing
    }
}

impl VisibilityLane {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::CustomerFacing => "customer_facing",
            Self::InternalBackchannel => "internal_backchannel",
            Self::RadarSignal => "radar_signal",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "internal_backchannel" | "backchannel" | "internal" => Self::InternalBackchannel,
            "radar_signal" | "radar" => Self::RadarSignal,
            _ => Self::CustomerFacing,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChannelAnchor {
    pub anchor_id: String,
    pub channel_id: String,
    pub anchor_type: AnchorType,
    pub anchor_value: String,
    pub normalized_value: String,
    pub weight: f32,
    pub is_mutex: bool,
    pub source: String,
    pub hit_count: usize,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VirtualChannel {
    pub channel_id: String,
    pub slug: String,
    pub display_name: String,
    pub kind: ChannelKind,
    pub circle: CircleTier,
    pub primary_domain: Option<String>,
    pub crm_account_hint: Option<String>,
    pub summary_snapshot: String,
    pub pinned: bool,
    pub archived: bool,
    pub span_count: usize,
    pub unread_span_count: usize,
    pub last_active_ts: i64,
    #[serde(default)]
    pub anchors: Vec<ChannelAnchor>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProposedChannelDraft {
    pub suggested_name: String,
    pub primary_domain: String,
    #[serde(default)]
    pub candidate_people: Vec<String>,
    #[serde(default)]
    pub candidate_files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CandidateChannelHint {
    pub channel_id: String,
    pub display_name: String,
    pub score: f32,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessageSpan {
    pub span_id: String,
    pub channel_id: String,
    pub session_id: String,
    pub session_title: String,
    pub visibility_lane: VisibilityLane,
    pub start_ts: i64,
    pub end_ts: i64,
    pub message_ids: Vec<String>,
    pub message_count: usize,
    pub topic_headline: String,
    #[serde(default)]
    pub preview_lines: Vec<String>,
    #[serde(default)]
    pub messages: Vec<NormalizedMessage>,
    #[serde(default)]
    pub extracted_domains: Vec<String>,
    #[serde(default)]
    pub extracted_people: Vec<String>,
    #[serde(default)]
    pub extracted_files: Vec<String>,
    pub has_call_boundary: bool,
    pub confidence: f32,
    pub bind_reason: String,
    #[serde(default)]
    pub proposed_channel: Option<ProposedChannelDraft>,
    #[serde(default)]
    pub candidate_channels: Vec<CandidateChannelHint>,
    pub manually_locked: bool,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChannelBindOp {
    pub op_id: i64,
    pub op_kind: String,
    pub span_id: String,
    pub prev_channel_id: String,
    pub new_channel_id: String,
    pub created_channel_id: Option<String>,
    pub prev_manually_locked: bool,
    pub learned_anchor_ids: Vec<String>,
    pub split_child_span_id: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentTask {
    pub task_id: String,
    pub created_ts: i64,
    pub updated_ts: i64,
    pub source_session_id: String,
    pub source_session_title: String,
    pub source_message_ids: Vec<String>,
    pub title: String,
    pub trigger_text: String,
    pub status: String,
    pub plan: String,
    pub result: String,
    pub agent_id: String,
    pub run_pid: Option<i32>,
}

/// 一条随对话发送给本机智能体的上下文引用（微信会话、话轮、附件绝对路径）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentContextRef {
    pub kind: String,
    pub label: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub message_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentChatTurn {
    pub turn_id: String,
    pub chat_id: String,
    pub seq: i64,
    pub role: String,
    pub agent_id: String,
    pub content: String,
    pub status: String,
    #[serde(default)]
    pub context_refs: Vec<AgentContextRef>,
    pub run_pid: Option<i32>,
    pub created_ts: i64,
    pub updated_ts: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentChat {
    pub chat_id: String,
    pub title: String,
    pub session_id: String,
    pub session_title: String,
    pub channel_id: String,
    pub agent_id: String,
    /// 执行器侧会话标识（ACP sessionId），用于多轮续接。
    pub session_ref: String,
    pub status: String,
    pub last_preview: String,
    pub turn_count: usize,
    pub created_ts: i64,
    pub updated_ts: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceTranscriptRecord {
    pub message_id: String,
    pub session_id: String,
    pub duration_ms: u64,
    pub wav_path: String,
    pub transcript: String,
    pub engine: String,
    pub created_ts: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryEntityKind {
    Person,
    Matter,
}

impl MemoryEntityKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Person => "person",
            Self::Matter => "matter",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "matter" | "project" | "topic" => Self::Matter,
            _ => Self::Person,
        }
    }
}

/// 持久「人物 & 事项」长期记忆档案（本地优先，家人圈层启用本机硬隐私锁）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryProfile {
    pub memory_id: String,
    pub kind: MemoryEntityKind,
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    #[serde(default)]
    pub circle: CircleTier,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub key_facts: Vec<String>,
    #[serde(default)]
    pub commitments: Vec<String>,
    #[serde(default)]
    pub preferences: Vec<String>,
    #[serde(default)]
    pub linked_session_ids: Vec<String>,
    #[serde(default)]
    pub linked_channel_id: Option<String>,
    #[serde(default)]
    pub workspace_path: Option<String>,
    #[serde(default)]
    pub recent_files: Vec<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub manual_notes: String,
    #[serde(default)]
    pub source_count: usize,
    pub updated_ts: i64,
}

/// 端侧离线图片文字提取记录（100% 本地识别，同步入库混合检索）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImageOcrRecord {
    pub message_id: String,
    pub session_id: String,
    pub image_path: String,
    pub extracted_text: String,
    pub engine: String,
    pub created_ts: i64,
}

/// 已授权白名单联系人的朋友圈动态信号（非家人私密圈层，仅作商机与人脉破冰参考）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ContactMomentItem {
    pub tid: String,
    pub contact_id: String,
    pub contact_name: String,
    #[serde(default)]
    pub circle: CircleTier,
    pub timestamp: i64,
    #[serde(default)]
    pub time_str: String,
    pub content: String,
    #[serde(default)]
    pub links: Vec<String>,
}

/// 2026 中国及本机主流大模型一键预设项（绝不含任何密钥字段）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProviderPresetItem {
    pub preset_id: String,
    pub slot: ProviderSlotId,
    pub label: String,
    pub region_tag: String,
    pub provider_type: ProviderProtocol,
    pub base_url: String,
    pub default_model: String,
    #[serde(default)]
    pub recommended_models: Vec<String>,
    pub env_var_hint: String,
}

/// 分身主理人自我人设与回复边界档案（自动注入每次智能体对话与后台任务）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PersonalAgentPersona {
    #[serde(default)]
    pub owner_name: String,
    #[serde(default)]
    pub role_title: String,
    #[serde(default)]
    pub organization: String,
    #[serde(default)]
    pub reply_style: String,
    #[serde(default)]
    pub taboo_redlines: String,
    #[serde(default)]
    pub focus_priorities: String,
    #[serde(default)]
    pub updated_ts: i64,
}

impl Default for PersonalAgentPersona {
    fn default() -> Self {
        Self {
            owner_name: "我".to_string(),
            role_title: "业务负责人".to_string(),
            organization: String::new(),
            reply_style: "简练直接、自然真人微信口吻、先给结论再列关键点、绝不用客服套话".to_string(),
            taboo_redlines: "涉及报价折扣、合同签署、税务申报、付款转账一律停在待确认步，绝不擅自承诺".to_string(),
            focus_priorities: "高优客户交付、商机跟进、重要承诺不漏单".to_string(),
            updated_ts: 0,
        }
    }
}

/// 今日分身晨晚报结构化摘要（外发摘要强制过滤家人私密圈层）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PersonalBriefReport {
    pub generated_at: String,
    pub headline: String,
    #[serde(default)]
    pub pending_confirmations: Vec<String>,
    #[serde(default)]
    pub urgent_commitments: Vec<String>,
    #[serde(default)]
    pub relationship_signals: Vec<String>,
    #[serde(default)]
    pub conflict_warnings: Vec<String>,
    pub markdown_digest: String,
}

/// 本机已发现的智能体技能摘要（只读扫描 SKILL.md，不暴露敏感内容）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentSkillSummary {
    pub skill_id: String,
    pub name: String,
    pub category: String,
    pub description: String,
    pub skill_md_path: String,
}

/// 从智能体执行输出中抽取的 2 秒微信回传包（纯人话建议回复 + 本地产出文件 + 人工确认提示）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AgentDeliverables {
    pub suggested_reply: String,
    #[serde(default)]
    pub artifact_paths: Vec<String>,
    #[serde(default)]
    pub confirmation_note: Option<String>,
}

/// 唯一持久主分身对话固定 ID。
pub const CHIEF_OF_STAFF_CHAT_ID: &str = "chat-chief-of-staff";

/// 从主理人真实微信历史中习得的本人回复语感画像（仅本机使用，不含隐私凭据）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct OwnerVoiceProfile {
    pub detected_owner_name: String,
    #[serde(default)]
    pub owner_aliases: Vec<String>,
    pub uses_space_clauses: bool,
    pub avg_chars: usize,
    pub sample_count: usize,
    #[serde(default)]
    pub sample_utterances: Vec<String>,
    pub style_summary: String,
}

/// 实库自我身份对齐与真降噪洗库结果汇总。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PersonalHygieneReport {
    pub reclassified_sessions: usize,
    pub resolved_proactive_items: usize,
    pub dismissed_noise_tasks: usize,
    pub purged_garbage_memories: usize,
    pub pruned_noise_channels: usize,
    pub remaining_open_proactive: usize,
    pub remaining_open_tasks: usize,
    pub remaining_memories: usize,
    pub detected_owner_name: String,
}

/// 微信「文件传输助手（filehelper）」随身遥控指令执行回执。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct FilehelperCommandReceipt {
    pub message_id: String,
    pub command_text: String,
    pub chief_chat_id: String,
    pub reply_preview: String,
    pub mobile_notified: bool,
    /// true = 已写入 AI Native 公司 auto-queue（ws-filehelper-*），等待 company_daemon 消费执行。
    pub company_queued: bool,
    pub processed_at: i64,
}

/// 从用户显式/隐式反馈中习得的可查看、可一键重置规则（绝不存储 FamilyInner 明文）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct LearnedPreferenceRule {
    pub rule_id: String,
    pub rule_kind: String,
    pub session_id: String,
    pub proactive_kind: String,
    pub sender_key: String,
    pub pattern_text: String,
    pub action_mode: String,
    pub trigger_count: i64,
    pub human_summary: String,
    pub enabled: bool,
    pub updated_at_ts: i64,
}

/// 带来源溯源与时间替代状态的长期记忆事实条目（`memory_facts` 表投影）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryFactClaim {
    pub fact_id: String,
    pub memory_id: String,
    pub category: String,
    pub claim_text: String,
    pub normalized_val: String,
    pub source_msg_id: String,
    pub source_session_id: String,
    pub source_ts: i64,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<String>,
    pub updated_at_ts: i64,
}

/// 晨晚节奏简报中的可点击行动条目（前端可一键跳转对应会话/档案/承诺）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct BriefActionItem {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub priority: String,
    pub kind: String,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub session_title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_at_ts: Option<i64>,
    #[serde(default)]
    pub waiting_on: String,
}

/// 主分身每日晨报 / 晚间复盘结构化节奏简报（`get_daily_rhythm_brief` 权威契约）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DailyRhythmBrief {
    pub brief_id: String,
    pub date_key: String,
    pub mode: String,
    pub generated_at_ts: i64,
    pub headline: String,
    #[serde(default)]
    pub must_decide: Vec<BriefActionItem>,
    #[serde(default)]
    pub agenda_slots: Vec<crate::temporal::ScheduleSlot>,
    #[serde(default)]
    pub conflicts: Vec<crate::temporal::ScheduleConflictItem>,
    #[serde(default)]
    pub waiting_nudges: Vec<BriefActionItem>,
    #[serde(default)]
    pub fact_conflicts: Vec<BriefActionItem>,
    #[serde(default)]
    pub closed_today: Vec<String>,
    #[serde(default)]
    pub slipped_today: Vec<BriefActionItem>,
    #[serde(default)]
    pub family_care_local: Vec<BriefActionItem>,
}

/// 活体 Markdown 大脑单个文件视图（`SOUL.md` / `USER.md` / `MEMORY.md` / `RULES.md` / `ROUTINES.md`）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct LivingBrainFile {
    pub key: String,
    pub filename: String,
    pub title: String,
    pub content: String,
    pub read_only: bool,
    pub char_count: usize,
    pub char_budget: usize,
    pub updated_at_ts: i64,
    #[serde(default)]
    pub provenance_summary: String,
    #[serde(default)]
    pub file_path: String,
}

/// 活体大脑历史版本摘要（支持一键撤销回滚）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct BrainRevisionSummary {
    pub revision_id: String,
    pub file_key: String,
    pub diff_summary: String,
    pub actor: String,
    pub reason: String,
    pub created_at_ts: i64,
    pub can_undo: bool,
    pub undone: bool,
}

/// 活体大脑写入/自然语言自配置回执（含 1 键撤销 `revision_id`）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct BrainDiffReceipt {
    pub ok: bool,
    pub revision_id: String,
    pub file_key: String,
    pub file_title: String,
    pub diff_summary: String,
    pub char_count: usize,
    pub char_budget: usize,
    pub can_undo: bool,
    pub created_at_ts: i64,
}

/// 主理人通过自然语言或大脑面板建立的条件守望者与例行任务（Watcher / Cron Routine）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentWatcher {
    pub watcher_id: String,
    pub title: String,
    pub kind: String,
    #[serde(default)]
    pub target_session_id: String,
    #[serde(default)]
    pub target_name: String,
    #[serde(default)]
    pub condition_text: String,
    #[serde(default)]
    pub schedule_expr: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_at_ts: Option<i64>,
    pub enabled: bool,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub last_checked_ts: i64,
    #[serde(default)]
    pub last_triggered_ts: i64,
    #[serde(default)]
    pub trigger_count: i64,
    pub created_at_ts: i64,
    pub updated_at_ts: i64,
}

/// 创建或更新守望者 / 例行任务的入参。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct WatcherUpsertInput {
    #[serde(default)]
    pub watcher_id: Option<String>,
    pub title: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub target_session_id: Option<String>,
    #[serde(default)]
    pub target_name: Option<String>,
    #[serde(default)]
    pub condition_text: String,
    #[serde(default)]
    pub schedule_expr: Option<String>,
    #[serde(default)]
    pub due_at_ts: Option<i64>,
    #[serde(default)]
    pub enabled: Option<bool>,
}

/// 静默心跳巡检结果（无事返回 `status = "HEARTBEAT_OK"`，零骚扰）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct HeartbeatEvalResult {
    pub status: String,
    pub checked_watchers: usize,
    pub triggered_count: usize,
    #[serde(default)]
    pub triggered_watcher_ids: Vec<String>,
    #[serde(default)]
    pub created_item_ids: Vec<String>,
    pub checked_at_ts: i64,
}

/// 闲时睡眠反思算力（Sleep-Time Compute）运行汇总。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SleepTimeReport {
    pub ok: bool,
    pub skipped: bool,
    pub commitments_mined: usize,
    pub commitments_fulfilled: usize,
    pub facts_consolidated: usize,
    pub edges_soft_expired: usize,
    pub memory_chars: usize,
    pub memory_budget: usize,
    pub pulse_ready: usize,
    pub summary: String,
    pub ran_at_ts: i64,
}

/// 活体大脑完整快照（`get_living_brain` RPC 权威契约）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct LivingBrainSnapshot {
    pub files: Vec<LivingBrainFile>,
    pub watchers: Vec<AgentWatcher>,
    pub last_sleep_compute_ts: i64,
    pub last_heartbeat_ts: i64,
    pub heartbeat_status: String,
    pub recent_revisions: Vec<BrainRevisionSummary>,
    pub brain_dir: String,
}

/// 每日有限精选 Pulse 卡片（严格 <= 5 张「已办好等你一拍板」高杠杆个人事项）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DailyPulseCard {
    pub card_id: String,
    pub source_kind: String,
    pub source_id: String,
    pub priority: String,
    pub badge: String,
    pub session_id: String,
    pub session_title: String,
    #[serde(default)]
    pub contact_name: String,
    pub verdict: String,
    #[serde(default)]
    pub evidence_excerpt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_reply: Option<String>,
    #[serde(default)]
    pub action_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_at_ts: Option<i64>,
    pub timestamp: i64,
    #[serde(default)]
    pub circle: CircleTier,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proactive_item_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commitment_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watcher_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dual_reply_bundle: Option<DualStrategyReplyBundle>,
}

/// 会话内带连续 `#1..#N` 编号与不可见降级标记的聊天条目（用于拟复上下文与反幻觉透传）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NumberedTranscriptItem {
    pub seq_no: usize,
    pub message_id: String,
    pub timestamp: i64,
    pub sender_name: String,
    pub is_owner: bool,
    pub display_text: String,
    pub degradation: DegradationKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invisible_notice: Option<String>,
}

/// 不可见引用 / 未读取图片 / 未转写语音的结构化反幻觉警告。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UnseenReferenceNotice {
    pub seq_no: usize,
    pub message_id: String,
    pub kind: DegradationKind,
    pub notice: String,
}

/// 跨消息报价或数字矛盾预警（如 `#21(2w、4w)` vs `#22(4万、20万)`）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PriceConflictAlert {
    pub seq_a: usize,
    pub seq_b: usize,
    pub amounts_a: Vec<String>,
    pub amounts_b: Vec<String>,
    pub summary: String,
}

/// 回复草稿中的软硬承诺风控红警条目。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CommitmentWarning {
    pub trigger_phrase: String,
    pub kind: String,
    pub warning_text: String,
}

/// 双策略回复中的单条正交策略卡（含外贸双语「中文意思」与承诺风控红警）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReplyStrategyOption {
    pub strategy_id: String,
    pub title: String,
    pub premise: String,
    pub reply: String,
    pub chinese_meaning: String,
    #[serde(default)]
    pub commitment_warnings: Vec<CommitmentWarning>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_commitment_note: Option<String>,
}

/// 长窗口 6 维履约欠账单维摘要。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FulfillmentDebtItem {
    pub dimension: String,
    pub dimension_label: String,
    #[serde(default)]
    pub seq_nos: Vec<usize>,
    pub summary: String,
    pub severity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guidance: Option<String>,
}

/// 双策略分层回复包（向后兼容原 `suggested_reply: Option<String>`，并扩展正交策略卡、元决策与风险预警）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DualStrategyReplyBundle {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_reply: Option<String>,
    #[serde(default)]
    pub strategies: Vec<ReplyStrategyOption>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta_recommendation: Option<String>,
    #[serde(default)]
    pub price_conflicts: Vec<PriceConflictAlert>,
    #[serde(default)]
    pub unseen_references: Vec<UnseenReferenceNotice>,
    #[serde(default)]
    pub fulfillment_debts: Vec<FulfillmentDebtItem>,
    #[serde(default)]
    pub scanned_messages: usize,
    #[serde(default)]
    pub sources: Vec<String>,
    #[serde(default)]
    pub source_kind: String,
}

/// 每日有限精选 Pulse 报告（`get_daily_pulse` RPC 权威契约）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DailyPulseReport {
    pub cards: Vec<DailyPulseCard>,
    pub total_filtered_noise: usize,
    pub company_pending_count: usize,
    pub heartbeat_status: String,
    pub last_heartbeat_ts: i64,
    pub zero_state_message: String,
    pub mode: String,
    pub generated_at_ts: i64,
}

/// 真 Personal Agent 统一单输入框对话轮次结果（`personal_agent_turn` RPC 权威契约）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersonalTurnResult {
    pub turn_id: String,
    pub route: String,
    pub reply_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_receipt: Option<BrainDiffReceipt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub investigation: Option<crate::intel_reasoner::EvidenceReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegated_chat_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dual_reply_bundle: Option<DualStrategyReplyBundle>,
    pub pulse_refresh_needed: bool,
    pub created_at_ts: i64,
}
