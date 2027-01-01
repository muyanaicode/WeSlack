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

export type CircleTier =
  | "family_inner"
  | "customer_delivery"
  | "prospect_followup"
  | "network_nurture"
  | "community_radar";

export type SessionRoutingMode =
  | "auto"
  | "dedicated"
  | "multiplexed_hub"
  | "radar_pool"
  | "family_locked";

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
  circle: CircleTier;
  proactive_muted: boolean;
  routing_mode?: SessionRoutingMode;
  bound_channel_id?: string | null;
  agent_paused_until?: number;
  pause_reason?: string;
}

export type ChannelKind =
  | "triage_inbox"
  | "customer_deal"
  | "partner_ops"
  | "topic_radar"
  | "family_private";

export type AnchorType =
  | "domain"
  | "company_name"
  | "external_person"
  | "file_prefix"
  | "keyword_phrase";

export type VisibilityLane =
  | "customer_facing"
  | "internal_backchannel"
  | "radar_signal";

export interface ChannelAnchor {
  anchor_id: string;
  channel_id: string;
  anchor_type: AnchorType;
  anchor_value: string;
  normalized_value: string;
  weight: number;
  is_mutex: boolean;
  source: string;
  hit_count: number;
  created_at: number;
}

export interface VirtualChannel {
  channel_id: string;
  slug: string;
  display_name: string;
  kind: ChannelKind;
  circle: CircleTier;
  primary_domain: string | null;
  crm_account_hint: string | null;
  summary_snapshot: string;
  pinned: boolean;
  archived: boolean;
  span_count: number;
  unread_span_count: number;
  last_active_ts: number;
  anchors: ChannelAnchor[];
  created_at: number;
  updated_at: number;
}

export interface ProposedChannelDraft {
  suggested_name: string;
  primary_domain: string;
  candidate_people: string[];
  candidate_files: string[];
}

export interface CandidateChannelHint {
  channel_id: string;
  display_name: string;
  score: number;
  reason: string;
}

export interface MessageSpan {
  span_id: string;
  channel_id: string;
  session_id: string;
  session_title: string;
  visibility_lane: VisibilityLane;
  start_ts: number;
  end_ts: number;
  message_ids: string[];
  message_count: number;
  topic_headline: string;
  preview_lines: string[];
  messages: NormalizedMessage[];
  extracted_domains: string[];
  extracted_people: string[];
  extracted_files: string[];
  has_call_boundary: boolean;
  confidence: number;
  bind_reason: string;
  proposed_channel: ProposedChannelDraft | null;
  candidate_channels: CandidateChannelHint[];
  manually_locked: boolean;
  updated_at: number;
}

export interface ChannelBindOp {
  op_id: number;
  op_kind: string;
  span_id: string;
  prev_channel_id: string;
  new_channel_id: string;
  created_channel_id: string | null;
  prev_manually_locked: boolean;
  learned_anchor_ids: string[];
  split_child_span_id: string | null;
  created_at: number;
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
  target_title?: string | null;
  wechat_frontmost?: boolean;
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
  wecom_webhook_url?: string;
  dingtalk_webhook_url?: string;
  always_on_top: boolean;
  auto_snap_wechat: boolean;
  snap_to_wechat_right?: boolean;
  product_catalog_dir?: string;
  quote_template_dir?: string;
  export_output_dir?: string;
  usd_cny_rate?: number | null;
  daily_token_limit?: number | null;
  current_user_aliases: string[];
}

export type ProviderSlotId = "local" | "byok" | "cloud";
export type ProviderProtocol = "ollama" | "openai" | "local_agent";
export type ApiProtocolMode = "chat_completions" | "responses";

export interface DailyTokenMeter {
  today_tokens_used: number;
  daily_token_limit: number | null;
  usage_ratio: number;
  warning_level: "normal" | "amber_80" | "blocked_100";
  cloud_blocked: boolean;
  date_key: string;
}

export interface PublicProviderSlot {
  provider_type: ProviderProtocol;
  base_url: string;
  model: string;
  api_key_env: string;
  api_protocol?: ApiProtocolMode;
  vision_enabled?: boolean;
  has_key: boolean;
  has_saved_key: boolean;
}

export interface PublicProviderMap {
  local: PublicProviderSlot;
  byok: PublicProviderSlot;
  cloud: PublicProviderSlot;
}

export interface PublicCrmConnectorSettings {
  endpoint_url: string;
  tenant_id: string;
  auth_env: string;
  has_auth: boolean;
  has_saved_auth: boolean;
}

export interface PublicProviderSettings {
  active: ProviderSlotId;
  leaves_computer: boolean;
  destination_host: string | null;
  active_model: string;
  providers: PublicProviderMap;
  crm_connector: PublicCrmConnectorSettings;
}

export interface CrmQuoteSummary {
  quote_no: string;
  currency: string;
  final_total: number;
  infrastructure_and_service_total: number;
  ad_budget_total: number;
  no_discount: boolean;
  crm_synced: boolean;
  crm_lead_id?: string | null;
  crm_record_url?: string | null;
  quotes_url?: string | null;
  delivered_at: string;
}

export interface CrmQuoteDeliveryReceipt {
  target: string;
  status_code: number;
  delivered_at: string;
  mode: string;
  quote?: CrmQuoteSummary | null;
  mapped_payload: Record<string, unknown>;
}

export interface AnalysisTodoItem {
  task: string;
  who: string;
  due: string;
}

export interface ReplyDraftItem {
  tone: string;
  text: string;
}

export interface PersonRolePair {
  name: string;
  role: string;
}

export interface IssueCausePair {
  issue: string;
  cause: string;
}

export interface DecisionReasonPair {
  decision: string;
  reason: string;
}

export interface DeepBreakdown {
  kind: string;
  key_points: string[];
  people: PersonRolePair[];
  problems: IssueCausePair[];
  decisions: DecisionReasonPair[];
  facts: string[];
  takeaways: string[];
  risks: string[];
  tags: string[];
}

export interface AnalysisEntry {
  id: number;
  chat: string;
  created_at: string;
  raw: string;
  summary: string;
  todos: AnalysisTodoItem[];
  drafts: ReplyDraftItem[];
  deep: DeepBreakdown;
  engine_source: string;
  warning?: string | null;
  crm_quote?: CrmQuoteSummary | null;
}

export type MaterialKind = "file" | "link" | "snippet";

export interface MaterialAsset {
  asset_id: string;
  title: string;
  kind: MaterialKind;
  file_path: string;
  content_or_url: string;
  tags: string;
  use_count: number;
  last_used_ts: number;
  updated_at: number;
}

export interface WatchSubscription {
  sub_id: string;
  name: string;
  intent_query: string;
  exclude_keywords: string;
  scope_circles: CircleTier[];
  notify_level: string;
  enabled: boolean;
  hit_count: number;
  created_at: number;
}

export type ProactiveKind =
  | "family_care"
  | "order_or_service"
  | "opportunity_radar"
  | "followup_nudge"
  | "friend_nurture"
  | "scheduled_reminder"
  | "fact_conflict"
  | "daily_brief";

export type ProactivePriority = "p0_urgent" | "p1_important" | "p2_digest";

export type ProactiveStatus =
  | "pending"
  | "notified"
  | "snoozed"
  | "done"
  | "auto_resolved"
  | "dismissed";

export interface ProactiveItem {
  item_id: string;
  dedup_key: string;
  kind: ProactiveKind;
  circle: CircleTier;
  priority: ProactivePriority;
  status: ProactiveStatus;
  session_id: string;
  session_title: string;
  title: string;
  summary: string;
  evidence_excerpt: string;
  suggested_reply: string;
  matched_materials: MaterialAsset[];
  subscription_id?: string | null;
  due_at_ts?: number | null;
  remind_at_ts?: number | null;
  notified_at_ts?: number | null;
  waiting_on?: string;
  created_at_ts: number;
  updated_at_ts: number;
}

export interface ProactiveSettings {
  daemon_enabled: boolean;
  auto_dispatch_delivery?: boolean;
  desktop_notifications: boolean;
  autostart_enabled: boolean;
  quiet_hours_start: string;
  quiet_hours_end: string;
  family_bypass_quiet_hours: boolean;
  customer_sla_minutes: number;
  prospect_followup_hours: number;
  friend_nurture_days: number;
  session_cooldown_minutes: number;
  morning_brief_time: string;
  evening_brief_time: string;
  mobile_alert_webhook_url: string;
  owner_takeover_pause_hours?: number;
  max_mobile_alerts_per_hour?: number;
}

export interface DaemonRuntimeStatus {
  running: boolean;
  pid: number | null;
  last_tick_ts: number;
  last_cdc_ts: number;
  proactive_rev: number;
  pending_p0_count: number;
  pending_total_count: number;
  autostart_installed: boolean;
  mode_label: string;
  last_sync_error?: string | null;
}

export interface MaterialStageResult {
  asset: MaterialAsset;
  mode: string;
  staged_text: string;
  native_applied: boolean;
  hint: string;
}

export interface BootstrapPayload {
  sessions: ChatSession[];
  channels?: VirtualChannel[];
  active_channel_id?: string | null;
  channel_spans?: MessageSpan[];
  last_channel_op?: ChannelBindOp | null;
  active_session_id: string | null;
  clusters: ThreadClusterCard[];
  messages: NormalizedMessage[];
  todos: ActionTodo[];
  settings: AppSettings;
  provider_settings: PublicProviderSettings;
  provider_presets?: ProviderPresetItem[];
  agent_persona?: PersonalAgentPersona;
  entries: AnalysisEntry[];
  proactive_items?: ProactiveItem[];
  subscriptions?: WatchSubscription[];
  materials?: MaterialAsset[];
  proactive_settings?: ProactiveSettings;
  daemon_status?: DaemonRuntimeStatus;
  agent_tasks?: AgentTask[];
  agent_chats?: AgentChat[];
  chief_chat_id?: string;
  chief_turns?: AgentChatTurn[];
  owner_voice_profile?: OwnerVoiceProfile;
  memory_profiles?: MemoryProfile[];
  agent_skills?: AgentSkillSummary[];
  local_runtime?: LocalRuntimeStatus;
  hardware_pod?: HardwarePodStatus;
  unified_counters?: UnifiedCounters;
  daily_token_meter?: DailyTokenMeter;
  living_brain?: LivingBrainSnapshot;
  daily_pulse?: DailyPulseReport;
  proactive_rev?: number;
  snap: SidecarSnapPlan;
  vault_status: VaultStatusReport;
  total_indexed: number;
}

export interface AgentTask {
  task_id: string;
  created_ts: number;
  updated_ts: number;
  source_session_id: string;
  source_session_title: string;
  source_message_ids: string[];
  title: string;
  trigger_text: string;
  status: "proposed" | "running" | "needs_confirmation" | "done" | "failed" | "dismissed";
  plan: string;
  result: string;
  agent_id: string;
  run_pid?: number | null;
}

export interface AgentExecutor {
  id: string;
  label: string;
  available: boolean;
}

export interface AgentContextRef {
  kind: "session" | "attachment" | string;
  label: string;
  detail: string;
  path?: string | null;
  message_id?: string | null;
}

export interface AgentChatTurn {
  turn_id: string;
  chat_id: string;
  seq: number;
  role: "user" | "agent" | string;
  agent_id: string;
  content: string;
  status: "running" | "done" | "failed" | "needs_permission" | "needs_confirmation" | string;
  context_refs: AgentContextRef[];
  run_pid?: number | null;
  created_ts: number;
  updated_ts: number;
}

export interface AgentChat {
  chat_id: string;
  title: string;
  session_id: string;
  session_title: string;
  channel_id: string;
  agent_id: string;
  session_ref: string;
  status: string;
  last_preview: string;
  turn_count: number;
  created_ts: number;
  updated_ts: number;
}

export type MemoryEntityKind = "person" | "matter";

export interface MemoryProfile {
  memory_id: string;
  kind: MemoryEntityKind;
  title: string;
  subtitle: string;
  circle: CircleTier;
  summary: string;
  key_facts: string[];
  commitments: string[];
  preferences: string[];
  linked_session_ids: string[];
  linked_channel_id?: string | null;
  workspace_path?: string | null;
  recent_files: string[];
  pinned: boolean;
  manual_notes: string;
  conflict_alerts?: string[];
  recent_moments?: string[];
  source_count: number;
  updated_ts: number;
}

export interface ImageOcrRecord {
  message_id: string;
  session_id: string;
  image_path: string;
  extracted_text: string;
  engine: string;
  created_ts: number;
}

export interface ContactMomentItem {
  tid: string;
  contact_id: string;
  contact_name: string;
  circle: CircleTier;
  timestamp: number;
  time_str: string;
  content: string;
  links: string[];
}

export interface ProviderPresetItem {
  preset_id: string;
  slot: ProviderSlotId;
  label: string;
  region_tag: string;
  provider_type: ProviderProtocol;
  base_url: string;
  default_model: string;
  recommended_models: string[];
  env_var_hint: string;
}

export interface PersonalAgentPersona {
  owner_name: string;
  role_title: string;
  organization: string;
  reply_style: string;
  taboo_redlines: string;
  focus_priorities: string;
  updated_ts: number;
}

export interface PersonalBriefReport {
  generated_at: string;
  headline: string;
  pending_confirmations: string[];
  urgent_commitments: string[];
  relationship_signals: string[];
  conflict_warnings: string[];
  markdown_digest: string;
}

export interface AgentSkillSummary {
  skill_id: string;
  name: string;
  category: string;
  description: string;
  skill_md_path: string;
}

export interface AgentDeliverables {
  suggested_reply: string;
  artifact_paths: string[];
  confirmation_note?: string | null;
}

export interface VoiceTranscriptRecord {
  message_id: string;
  session_id: string;
  duration_ms: number;
  wav_path: string;
  transcript: string;
  engine: string;
  created_ts: number;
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

export interface LocalGgufModelItem {
  name: string;
  path: string;
  size_mb: number;
}

export interface LocalRuntimeStatus {
  platform: string;
  arch: string;
  active_slot: ProviderSlotId;
  local_protocol: ProviderProtocol;
  llama_server_installed: boolean;
  llama_server_bin?: string | null;
  models_dir: string;
  gguf_models: LocalGgufModelItem[];
  managed_running: boolean;
  managed_pid?: number | null;
  managed_port: number;
  managed_model?: string | null;
  loopback_alive: boolean;
  loopback_url: string;
  recommended_cli: string;
  ready_agent_count: number;
  local_agents: AgentExecutor[];
}

export interface VisualInterlockReport {
  passed: boolean;
  expected_title: string;
  observed_title: string;
  ocr_engine: string;
  window_rect?: Rect | null;
  reason: string;
  checked_at: number;
}

export interface HumanizedHidStep {
  step: string;
  chord?: string | null;
  dwell_ms: number;
  after_wait_ms: number;
}

export interface PodRehearsalReceipt {
  receipt_id: string;
  protocol: string;
  session_id: string;
  session_title: string;
  transport: string;
  usb_dispatched: boolean;
  serial_port?: string | null;
  clipboard_staged: boolean;
  interlock: VisualInterlockReport;
  reading_delay_ms: number;
  hid_steps: HumanizedHidStep[];
  hmac_sha256: string;
  expires_at: number;
  hourly_used: number;
  hourly_limit: number;
  created_at: number;
}

export interface HardwarePodStatus {
  protocol: string;
  mode: "virtual_sandbox" | "usb_ready";
  usb_ports: string[];
  hourly_used: number;
  hourly_limit: number;
  firmware_sketch: string;
  recent_receipts: PodRehearsalReceipt[];
}

export interface OwnerVoiceProfile {
  detected_owner_name: string;
  owner_aliases: string[];
  uses_space_clauses: boolean;
  avg_chars: number;
  sample_count: number;
  sample_utterances: string[];
  style_summary: string;
}

export interface PersonalHygieneReport {
  reclassified_sessions: number;
  resolved_proactive_items: number;
  dismissed_noise_tasks: number;
  purged_garbage_memories: number;
  pruned_noise_channels: number;
  remaining_open_proactive: number;
  remaining_open_tasks: number;
  remaining_memories: number;
  detected_owner_name: string;
}

export interface FilehelperCommandReceipt {
  message_id: string;
  command_text: string;
  chief_chat_id: string;
  reply_preview: string;
  mobile_notified: boolean;
  processed_at: number;
}

export interface UnifiedCounters {
  as_of_ts: number;
  today_start_ts: number;
  today_end_ts: number;
  proactive_p0: number;
  proactive_actionable: number;
  proactive_family_local: number;
  proactive_company: number;
  proactive_cloud: number;
  proactive_ledger: number;
  tasks_proposed: number;
  tasks_running: number;
  tasks_needs_confirmation: number;
  awaiting_reply_sessions: number;
  paused_sessions: number;
  active_commitments: number;
  triage_inbox_spans: number;
  messages_today: number;
  memory_profiles: number;
}

export interface StandingCommitment {
  commitment_id: string;
  scope_kind: string;
  scope_id: string;
  circle: string;
  kind: string;
  text: string;
  status: string;
  waiting_on: string;
  source_msg_id: string;
  evidence_excerpt: string;
  close_reason: string;
  due_at_ts?: number | null;
  author: string;
  pinned: boolean;
  created_at_ts: number;
  updated_at_ts: number;
}

export interface AuditEventRecord {
  seq: number;
  ts: number;
  actor: string;
  action: string;
  entity_type: string;
  entity_id: string;
  before_json: string;
  after_json: string;
  detail_json: string;
  prev_hash: string;
  hash: string;
}

export interface JourneyEventItem {
  kind: string;
  timestamp: number;
  row_order: number;
  source_id: string;
  session_id: string;
  title: string;
  detail: string;
  actor: string;
  is_owner: boolean;
}

export interface JourneyStallItem {
  kind: string;
  severity: string;
  since_ts: number;
  message_id: string;
  summary: string;
}

export interface SampledResponseStat {
  sample_size: number;
  avg_minutes: number;
  reliable: boolean;
  caveat?: string | null;
}

export interface EntityJourneyReport {
  resolved_entity: Record<string, unknown>;
  events: JourneyEventItem[];
  stalls: JourneyStallItem[];
  response_stats?: SampledResponseStat | null;
  intent_hits: Array<Record<string, unknown>>;
  missing: string[];
}

export interface GraphNodeDto {
  id: string;
  kind: string;
  label: string;
  summary: string;
  circle: string;
  audience_scope: string;
  ref_table: string;
  ref_id: string;
  degree: number;
  meta_json: string;
  updated_ts: number;
}

export interface GraphEdgeDto {
  id: string;
  src: string;
  dst: string;
  rel: string;
  rel_label: string;
  weight: number;
  circle: string;
  audience_scope: string;
  evidence_ref: string;
  evidence_text: string;
  updated_ts: number;
}

export interface GraphNeighborhood {
  nodes: GraphNodeDto[];
  edges: GraphEdgeDto[];
  seed_node_ids: string[];
  hops: number;
  truncated: boolean;
}

export interface EvidenceLayers {
  found: string[];
  calculated: string[];
  inferred: string[];
  hypotheses: string[];
  missing: string[];
}

export interface MsgCitation {
  session_id: string;
  session_title: string;
  message_id: string;
  sender_name: string;
  timestamp: number;
  excerpt: string;
}

export interface EvidenceReport {
  query: string;
  effective_query: string;
  answer: string;
  layers: EvidenceLayers;
  citations: MsgCitation[];
  tools_used: string[];
  rounds: number;
  elapsed_ms: number;
  stopped_reason: string;
}

export interface AiUsageSummary {
  days?: number;
  totals_by_currency?: Record<string, { cost_micro: number; input_tokens: number; output_tokens: number; events: number }>;
  by_provider_model?: Array<Record<string, unknown>>;
  context_breakdown_avg?: Record<string, number>;
  budget_status?: Array<Record<string, unknown>>;
  waste_alerts?: Array<Record<string, unknown>>;
  [key: string]: unknown;
}

export interface AgendaSlot {
  start_ts: number;
  end_ts: number;
  label: string;
}

export interface SessionDraftRecord {
  session_id: string;
  draft_text: string;
  source_kind: string;
  updated_at_ts: number;
  copied_at_ts?: number | null;
}

export interface SnapshotInfo {
  filename: string;
  path: string;
  bytes: number;
  integrity_ok: boolean;
}

export interface CommitmentsRadarCounts {
  i_owe: number;
  waiting_on: number;
  overdue: number;
  fulfilled_today: number;
}

export interface CommitmentsRadarReport {
  i_owe: StandingCommitment[];
  waiting_on: StandingCommitment[];
  overdue: StandingCommitment[];
  fulfilled_today: StandingCommitment[];
  counts: CommitmentsRadarCounts;
}

export interface BriefActionItem {
  item_id?: string;
  session_id?: string;
  session_title?: string;
  title: string;
  summary?: string;
  priority?: string;
  due_at_ts?: number | null;
  suggested_reply?: string | null;
}

export interface AgendaConflict {
  item_id?: string;
  title: string;
  start_ts: number;
  end_ts?: number;
  source_kind?: string;
  session_id?: string;
}

export interface DailyRhythmBrief {
  brief_id: string;
  date_key: string;
  mode: "auto" | "morning" | "evening" | string;
  generated_at_ts: number;
  headline: string;
  must_decide: BriefActionItem[];
  agenda_slots: AgendaSlot[];
  conflicts: AgendaConflict[];
  waiting_nudges: BriefActionItem[];
  fact_conflicts: BriefActionItem[];
  closed_today: string[];
  slipped_today: BriefActionItem[];
  family_care_local: BriefActionItem[];
}

export interface ContactDossierReport {
  profile: MemoryProfile | null;
  commitments_i_owe: StandingCommitment[];
  commitments_waiting_on: StandingCommitment[];
  recent_stalls: JourneyStallItem[];
  kg_neighbors: GraphNodeDto[];
  fact_conflicts: string[];
  agenda_free_slots: AgendaSlot[];
  suggested_draft: string;
  sources: string[];
}

export interface LearnedPreferenceRule {
  rule_id: string;
  scope_kind?: string;
  scope_id?: string;
  session_id?: string;
  session_title?: string;
  kind?: string;
  rule_type?: string;
  reason?: string;
  description?: string;
  dismiss_count?: number;
  created_at_ts?: number;
  updated_at_ts?: number;
  active?: boolean;
}

export interface LearnedRulesReport {
  rules: LearnedPreferenceRule[];
  total_feedback_events: number;
  style_summary: string;
}

export interface AuditVerifyReport {
  ok: boolean;
  checked_count?: number;
  broken_seq?: number | null;
  reason?: string;
}

export interface TrustAndUsageState {
  auditEvents: AuditEventRecord[];
  auditVerified: AuditVerifyReport | null;
  aiUsage: AiUsageSummary | null;
  learnedRules: LearnedPreferenceRule[];
  totalFeedbackEvents: number;
  styleSummary: string;
  lastSnapshotPath: string | null;
  loading: boolean;
}

export interface PriceConflictAlert {
  seq_a: number;
  seq_b: number;
  amounts_a: string[];
  amounts_b: string[];
  summary: string;
}

export interface UnseenReferenceNotice {
  seq_no: number;
  message_id: string;
  kind: string;
  notice: string;
}

export interface CommitmentWarning {
  trigger_phrase: string;
  kind: string;
  warning_text: string;
}

export interface ReplyStrategyOption {
  strategy_id: string;
  title: string;
  premise: string;
  reply: string;
  chinese_meaning: string;
  commitment_warnings: CommitmentWarning[];
  no_commitment_note?: string | null;
}

export interface FulfillmentDebtItem {
  dimension: string;
  dimension_label: string;
  seq_nos: number[];
  summary: string;
  severity: string;
  guidance?: string | null;
}

export interface DualStrategyReplyBundle {
  suggested_reply?: string | null;
  strategies: ReplyStrategyOption[];
  meta_recommendation?: string | null;
  price_conflicts: PriceConflictAlert[];
  unseen_references: UnseenReferenceNotice[];
  fulfillment_debts: FulfillmentDebtItem[];
  scanned_messages: number;
  sources: string[];
  source_kind: string;
}

export interface SessionDraftStateEntry {
  text: string;
  sources: string[];
  sourceKind?: string;
  updatedAtTs?: number;
  bundle?: DualStrategyReplyBundle | null;
}

export interface ResolvedSessionMediaItem {
  message_id: string;
  path: string;
  ext: string;
  duration_ms?: number;
  audio_url?: string;
  preview_url?: string;
}

export type MemorySheetTarget =
  | MemoryProfile
  | { sessionId?: string; memoryId?: string; title?: string };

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

export type LivingBrainFileKey = "soul" | "user" | "memory" | "rules" | "routines";
export type WritableLivingBrainFileKey = "user" | "memory" | "rules" | "routines";

export interface LivingBrainFile {
  key: LivingBrainFileKey;
  filename: string;
  title: string;
  content: string;
  read_only: boolean;
  char_count: number;
  char_budget: number;
  updated_at_ts: number;
  provenance_summary?: string;
}

export interface BrainRevisionSummary {
  revision_id: string;
  file_key: LivingBrainFileKey | string;
  diff_summary: string;
  actor: string;
  reason: string;
  created_at_ts: number;
  can_undo?: boolean;
}

export interface BrainDiffReceipt {
  revision_id: string;
  file_key: LivingBrainFileKey | string;
  file_title?: string;
  diff_summary: string;
  char_count?: number;
  char_budget?: number;
  created_at_ts?: number;
  can_undo?: boolean;
}

export type AgentWatcherKind =
  | "no_reply_by"
  | "keyword_watch"
  | "cron_brief"
  | "deadline_nudge";

export interface AgentWatcher {
  watcher_id: string;
  title: string;
  kind: AgentWatcherKind | string;
  target_session_id?: string | null;
  target_name?: string | null;
  condition_text: string;
  schedule_expr?: string | null;
  due_at_ts?: number | null;
  enabled: boolean;
  last_checked_ts?: number | null;
  last_triggered_ts?: number | null;
  trigger_count?: number;
  created_at_ts: number;
  updated_at_ts: number;
}

export interface WatcherUpsertInput {
  watcher_id?: string;
  title: string;
  kind: AgentWatcherKind;
  target_session_id?: string;
  target_name?: string;
  condition_text: string;
  schedule_expr?: string;
  due_at_ts?: number;
  enabled?: boolean;
}

export interface LivingBrainSnapshot {
  files: LivingBrainFile[];
  watchers: AgentWatcher[];
  last_sleep_compute_ts: number;
  last_heartbeat_ts: number;
  heartbeat_status: string;
  recent_revisions: BrainRevisionSummary[];
}

export interface SleepTimeReport {
  ok: boolean;
  commitments_mined: number;
  facts_consolidated: number;
  memory_chars: number;
  pulse_ready: number;
  summary: string;
}

export interface DailyPulseCard {
  card_id: string;
  source_kind: "proactive" | "watcher" | "commitment" | "agent_task" | string;
  source_id?: string;
  priority: ProactivePriority | string;
  badge: string;
  session_id: string;
  session_title: string;
  contact_name?: string;
  verdict: string;
  evidence_excerpt?: string;
  suggested_reply?: string | null;
  action_kind?: "copy_reply" | "approve_task" | "complete" | string;
  due_at_ts?: number | null;
  timestamp: number;
  circle?: CircleTier;
  task_id?: string | null;
  proactive_item_id?: string | null;
  commitment_id?: string | null;
  watcher_id?: string | null;
  dual_reply_bundle?: DualStrategyReplyBundle | null;
}

export interface DailyPulseReport {
  cards: DailyPulseCard[];
  total_filtered_noise: number;
  company_pending_count: number;
  heartbeat_status: string;
  last_heartbeat_ts: number;
  zero_state_message: string;
  mode: "morning" | "midday" | "evening" | string;
}

export type PersonalTurnRoute = "nl_config" | "grounded_qa" | "deep_delegate";

export interface PersonalTurnResult {
  turn_id: string;
  route: PersonalTurnRoute | string;
  reply_text: string;
  diff_receipt?: BrainDiffReceipt | null;
  investigation?: EvidenceReport | null;
  delegated_chat_id?: string | null;
  dual_reply_bundle?: DualStrategyReplyBundle | null;
  pulse_refresh_needed: boolean;
}

export interface LivingThreadTurn {
  turn_id: string;
  role: "user" | "agent";
  text: string;
  created_ts: number;
  route?: PersonalTurnRoute | string;
  status: "running" | "done" | "failed" | "needs_permission";
  diff_receipt?: BrainDiffReceipt | null;
  investigation?: EvidenceReport | null;
  delegated_chat_id?: string | null;
  dual_reply_bundle?: DualStrategyReplyBundle | null;
  suggested_reply?: string | null;
  undone?: boolean;
}

export interface WatermarkDeliverableReceipt {
  ok: boolean;
  source_path: string;
  output_path: string;
  export_dir: string;
  format: string;
  watermark_text: string;
  source_sha256_before: string;
  source_sha256_after: string;
  original_untouched: boolean;
  source_unchanged?: boolean;
  output_sha256: string;
  output_bytes: number;
  backend: string;
  pages?: number | null;
}

export interface QuoteLineItemInput {
  name: string;
  qty: number;
  unit_price: number;
  note?: string;
}

export interface FormulaQuoteExportReceipt {
  ok: boolean;
  output_path: string;
  export_dir: string;
  customer_name: string;
  currency: string;
  usd_cny_rate?: number | null;
  item_count: number;
  subtotal: number;
  tax_amount: number;
  grand_total: number;
  converted_currency?: string | null;
  converted_total?: number | null;
  formula_count: number;
  template_used?: string | null;
  template_untouched: boolean;
  template_mode?: "built_in" | "template_placeholder_fill" | "template_sheet_append";
  preserved_sheet_count?: number;
  output_bytes: number;
}
