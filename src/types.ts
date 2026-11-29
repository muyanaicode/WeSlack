export type IngestionMode =
  | "wechat_vault"
  | "visual_ocr"
  | "local_staging"
  | "external_mcp"
  | "beeper_local";

export interface VaultDatabaseItem {
  path: string;
  available: boolean;
}

export interface VaultStatusReport {
  cli_installed: boolean;
  vault_ready: boolean;
  available_db_count: number;
  total_db_count: number;
  databases: VaultDatabaseItem[];
  mode_label: string;
}

export type DegradationKind =
  | "none"
  | "voice_untranscribed"
  | "quote_collapsed"
  | "forward_summary"
  | "image_encrypted";

export type TodoCategory = "quote" | "deadline" | "commitment" | "mention_me";

export interface SelfHealingError {
  error_code: string;
  message: string;
  hint: string;
}

export interface ChatSession {
  session_id: string;
  title: string;
  is_group: boolean;
  participant_count: number;
  whitelisted: boolean;
  blacklisted: boolean;
  last_message_preview: string;
  last_active_ts: number;
  message_count: number;
}

export interface NormalizedMessage {
  message_id: string;
  session_id: string;
  session_title: string;
  sender_id: string;
  sender_name: string;
  timestamp: number;
  msg_type: string;
  display_text: string;
  segmented_terms: string;
  degradation: DegradationKind;
  source_channel: string;
}

export interface ThreadClusterCard {
  cluster_id: string;
  session_id: string;
  topic_title: string;
  conclusion: string;
  participants: string[];
  pending_decisions: string[];
  message_ids: string[];
  start_ts: number;
  end_ts: number;
  engine_source: string;
}

export interface ActionTodo {
  todo_id: string;
  session_id: string;
  session_title: string;
  title: string;
  category: TodoCategory;
  due_hint: string | null;
  amount_hint: string | null;
  owner_name: string;
  completed: boolean;
  source_message_id: string;
  source_excerpt: string;
  pushed_targets: string[];
  created_at: number;
}

export interface HybridSearchHit {
  message: NormalizedMessage;
  bm25_rank: number | null;
  vector_rank: number | null;
  rrf_score: number;
  matched_snippet: string;
}

export interface HybridSearchResponse {
  query: string;
  segmented_query: string;
  total_indexed: number;
  elapsed_ms: number;
  hits: HybridSearchHit[];
}

export interface Rect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface SidecarSnapPlan {
  target_detected: boolean;
  target_visible: boolean;
  should_show_sidecar: boolean;
  snapped_edge: string;
  sidecar_rect: Rect;
  target_rect: Rect | null;
  uipi_mismatch: boolean;
  platform_driver: string;
}

export interface AppSettings {
  ingestion_mode: IngestionMode;
  vault_cli_path: string;
  windows_snapshot_dir: string;
  staging_dir: string;
  external_mcp_command: string;
  beeper_api_base: string;
  beeper_token_env: string;
  llm_base_url: string;
  llm_model: string;
  llm_api_key_env: string;
  embedding_dim: number;
  feishu_webhook_url: string;
  notion_webhook_url: string;
  always_on_top: boolean;
  auto_snap_wechat: boolean;
  current_user_aliases: string[];
}

export interface BootstrapPayload {
  sessions: ChatSession[];
  active_session_id: string | null;
  clusters: ThreadClusterCard[];
  messages: NormalizedMessage[];
  todos: ActionTodo[];
  settings: AppSettings;
  snap: SidecarSnapPlan;
  vault_status: VaultStatusReport;
  total_indexed: number;
}

export interface WebhookReceipt {
  target: string;
  status_code: number;
  delivered_at: string;
  mapped_payload: Record<string, unknown>;
  mode?: string;
}

export type RpcEnvelope<T> =
  | { ok: true; data: T }
  | { ok: false; error: SelfHealingError };

export interface CloudScenarioOption {
  value: string;
  label: string;
}

export interface CloudPlanItem {
  id: string;
  name: string;
  badge: string;
  price_label: string;
  billing_unit: string;
  annual_note: string;
  quota_note: string;
  target_audience: string;
  highlights: string[];
  cta_label: string;
  cta_mode: "active_oss" | "waitlist";
}

export interface CloudCatalog {
  catalog_version: string;
  brand: string;
  repo_url: string;
  waitlist: {
    endpoint: string;
    github_issue_url: string;
    issue_label: string;
  };
  compliance_pledge: string;
  scenarios: CloudScenarioOption[];
  plans: CloudPlanItem[];
}
