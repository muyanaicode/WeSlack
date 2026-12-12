import {
  useEffect,
  useId,
  useRef,
  useState,
  type FormEvent,
  type KeyboardEvent,
  type ReactElement,
} from "react";
import {
  BrandLogoMark,
  IconAlert,
  IconBell,
  IconChevronDown,
  IconClose,
  IconCopy,
  IconFolder,
  IconHash,
  IconHelp,
  IconLock,
  IconPlus,
  IconRefresh,
  IconSearch,
  IconSendExternal,
  IconSettings,
  IconUndo,
} from "./components/Icons";
import cloudCatalogJson from "./catalog/plans.json";
import { HELP_BUNDLES } from "./i18n/helpContent";
import { callBackendRpc, subscribeProactiveEvents } from "./lib/bridge";
import { attachDialogEnhancements, initFormValidationAriaSync } from "./lib/modernWebEnhancements";
import type {
  ActionTodo,
  AgentChat,
  AgentChatTurn,
  AgentContextRef,
  AgentDeliverables,
  AgentExecutor,
  AgentSkillSummary,
  AgentTask,
  AnalysisEntry,
  AnchorType,
  AppSettings,
  BootstrapPayload,
  ChannelBindOp,
  ChannelKind,
  ChatSession,
  CircleTier,
  CloudCatalog,
  ContactMomentItem,
  CrmQuoteDeliveryReceipt,
  DaemonRuntimeStatus,
  DegradationKind,
  HybridSearchResponse,
  ImageOcrRecord,
  MaterialAsset,
  MaterialKind,
  MaterialStageResult,
  MemoryEntityKind,
  MemoryProfile,
  MessageSpan,
  NormalizedMessage,
  PersonalAgentPersona,
  PersonalBriefReport,
  ProactiveItem,
  ProactiveKind,
  ProactiveSettings,
  ProviderPresetItem,
  ProviderProtocol,
  ProviderSlotId,
  PublicProviderSettings,
  SelfHealingError,
  SessionRoutingMode,
  SidecarSnapPlan,
  ThreadClusterCard,
  VaultStatusReport,
  VirtualChannel,
  VisibilityLane,
  VoiceTranscriptRecord,
  WatchSubscription,
  WebhookReceipt,
} from "./types";

const CLOUD_CATALOG: CloudCatalog = cloudCatalogJson as CloudCatalog;
const TRIAGE_INBOX_CHANNEL_ID = "ch-inbox-triage";

type ActiveTab = "agent" | "channels" | "memory";
type AgentSubView = "inbox" | "chat";
type ChannelSubView = "stream" | "todos" | "clusters";
type MemorySubView = "profiles" | "materials" | "deep" | "search";

const CIRCLE_META: Record<CircleTier, { label: string; badge: string; hint: string }> = {
  family_inner: {
    label: "家人与至亲",
    badge: "家人至亲",
    hint: "高优温情关怀，启用本机隐私锁，严禁外发任何业务系统",
  },
  customer_delivery: {
    label: "接单与客户服务",
    badge: "客户接单",
    hint: "盯防未回提问、资料索要与交付承诺，回复后自动消警",
  },
  prospect_followup: {
    label: "商机推进跟进",
    badge: "商机跟进",
    hint: "识别报价意向、自动配资料并按节律提醒回访",
  },
  network_nurture: {
    label: "好友与人脉维护",
    badge: "好友人脉",
    hint: "记住口头约定，长久未联系时温和提醒保温问候",
  },
  community_radar: {
    label: "行业社群机会雷达",
    badge: "机会雷达",
    hint: "默认静默零打扰，仅命中关注订阅或合作机会时浮出",
  },
};

function proactiveKindLabel(kind: ProactiveKind): string {
  switch (kind) {
    case "family_care":
      return "家人关怀";
    case "order_or_service":
      return "接单与服务";
    case "opportunity_radar":
      return "合作机会";
    case "followup_nudge":
      return "跟进窗口";
    case "friend_nurture":
      return "好友保温";
    case "scheduled_reminder":
      return "定时提醒";
    case "fact_conflict":
      return "口径冲突";
    case "daily_brief":
      return "每日简报";
  }
}

function formatDateTimeShort(unixSeconds: number): string {
  const d = new Date(unixSeconds * 1000);
  return d.toLocaleString("zh-CN", {
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
  });
}

interface ProviderDraftState {
  active: ProviderSlotId;
  providers: Record<
    ProviderSlotId,
    {
      type: ProviderProtocol;
      base_url: string;
      model: string;
      api_key_env: string;
      api_key: string;
      clear_key: boolean;
    }
  >;
  crm_connector: {
    endpoint_url: string;
    tenant_id: string;
    auth_env: string;
    auth_credential: string;
    clear_auth: boolean;
  };
}

function richCardBadgeLabel(displayText: string): string | null {
  if (displayText.startsWith("[小程序")) return "微信小程序";
  if (displayText.startsWith("[公众号链接") || displayText.startsWith("[链接]")) return "公众号 / 链接";
  if (displayText.startsWith("[视频号")) return "微信视频号";
  if (displayText.startsWith("[微信转账")) return "微信转账";
  if (displayText.startsWith("[位置]")) return "位置信息";
  if (displayText.startsWith("[名片推荐]")) return "名片推荐";
  if (displayText.startsWith("[图片文字]")) return "端侧图文字";
  if (displayText.startsWith("[合并转发展开")) return "合并转发已展开";
  if (displayText.startsWith("[语音转文字]")) return "端侧语音转写";
  return null;
}

const PROVIDER_META: Record<
  ProviderSlotId,
  { title: string; hint: string; urlPlaceholder: string; modelPlaceholder: string }
> = {
  local: {
    title: "本机离线处理（默认推荐）",
    hint: "留空地址即运行内置确定性规则引擎，数据不出本机；也支持 LM Studio、llama.cpp、vLLM、Magpie 等本机回环端点。",
    urlPlaceholder: "留空使用内置规则引擎，或填 http://127.0.0.1:1234/v1",
    modelPlaceholder: "local-rule-v2",
  },
  byok: {
    title: "自有模型接口（BYO-Key）",
    hint: "内置 DeepSeek、阿里云百炼通义千问、Moonshot Kimi、火山方舟豆包、智谱 GLM、硅基流动等中国主流模型一键预设；出站前自动脱敏手机号、卡号与密钥。",
    urlPlaceholder: "https://api.deepseek.com/v1",
    modelPlaceholder: "deepseek-chat",
  },
  cloud: {
    title: "WeSlack Cloud（托管网关）",
    hint: "免折腾模型配置，指向托管推理网关地址与访问令牌；本地脱敏后流式推理，服务端零留存。",
    urlPlaceholder: "https://cloud.weslack.example/v1",
    modelPlaceholder: "weslack-cloud-pro",
  },
};

function toProviderDraft(ps: PublicProviderSettings): ProviderDraftState {
  return {
    active: ps.active,
    providers: {
      local: {
        type: ps.providers.local.provider_type ?? "ollama",
        base_url: ps.providers.local.base_url,
        model: ps.providers.local.model,
        api_key_env: ps.providers.local.api_key_env,
        api_key: "",
        clear_key: false,
      },
      byok: {
        type: ps.providers.byok.provider_type ?? "openai",
        base_url: ps.providers.byok.base_url,
        model: ps.providers.byok.model,
        api_key_env: ps.providers.byok.api_key_env,
        api_key: "",
        clear_key: false,
      },
      cloud: {
        type: ps.providers.cloud.provider_type ?? "openai",
        base_url: ps.providers.cloud.base_url,
        model: ps.providers.cloud.model,
        api_key_env: ps.providers.cloud.api_key_env,
        api_key: "",
        clear_key: false,
      },
    },
    crm_connector: {
      endpoint_url: ps.crm_connector?.endpoint_url ?? "",
      tenant_id: ps.crm_connector?.tenant_id ?? "",
      auth_env: ps.crm_connector?.auth_env || "WESLACK_CRM_TOKEN",
      auth_credential: "",
      clear_auth: false,
    },
  };
}

function describeDataDestination(ps: PublicProviderSettings | null): {
  shortText: string;
  text: string;
  remote: boolean;
} {
  if (!ps || ps.active === "local") {
    const hasLoopback = Boolean(ps?.providers.local.base_url.trim());
    const modelName = ps?.active_model || "local-rule-v2";
    return {
      shortText: hasLoopback
        ? `本机回环 · ${ps?.destination_host ?? "127.0.0.1"}`
        : `本机离线 · ${modelName}`,
      text: hasLoopback
        ? `数据流向：仅在本机回环接口处理（${ps?.destination_host ?? "127.0.0.1"} / ${modelName}），原始文本与微信记录不出本机。`
        : `数据流向：仅在本机离线处理（内置规则引擎 ${modelName}），任何文本与微信记录均不离开本机。`,
      remote: false,
    };
  }
  const slotLabel = ps.active === "cloud" ? "托管网关" : "自有接口";
  const host = ps.destination_host ?? "尚未填写接口地址";
  const modelSuffix = ps.active_model ? `（${ps.active_model}）` : "";
  return {
    shortText: `远程脱敏 · ${host}`,
    text: `数据流向：分析文本经本地脱敏后发送至${slotLabel} ${host}${modelSuffix} 推理，微信原始库仍留存本机。`,
    remote: true,
  };
}

function extractSuggestedReply(resultText: string): string | null {
  const raw = resultText.trim();
  if (!raw) return null;
  const marker = "【建议群回复】";
  const idx = raw.indexOf(marker);
  if (idx >= 0) {
    let body = raw.slice(idx + marker.length).trim();
    const stopIdx = body.indexOf("NEEDS_CONFIRMATION:");
    if (stopIdx >= 0) {
      body = body.slice(0, stopIdx).trim();
    }
    if (body) return body;
  }
  return null;
}

function entryKindLabel(kind: string): string {
  switch (kind) {
    case "chat":
      return "群聊/对话";
    case "notes":
      return "备忘/纪要";
    case "article":
      return "文档/复盘";
    default:
      return "业务记录";
  }
}

function formatClock(unixSeconds: number): string {
  const d = new Date(unixSeconds * 1000);
  return d.toLocaleTimeString("zh-CN", {
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
  });
}

function degradationLabel(kind: DegradationKind): string | null {
  switch (kind) {
    case "voice_untranscribed":
      return "语音未转写降级";
    case "quote_collapsed":
      return "引用层级折叠";
    case "forward_summary":
      return "合并转发外层摘要";
    case "image_encrypted":
      return "图片未解密占位";
    default:
      return null;
  }
}

function categoryLabel(cat: ActionTodo["category"]): string {
  switch (cat) {
    case "quote":
      return "报价核定";
    case "deadline":
      return "时间节点";
    case "mention_me":
      return "点名待办";
    default:
      return "交付承诺";
  }
}

function channelKindLabel(kind: ChannelKind): string {
  switch (kind) {
    case "triage_inbox":
      return "待归属分诊";
    case "customer_deal":
      return "客户与商机";
    case "partner_ops":
      return "伙伴与协同";
    case "topic_radar":
      return "机会雷达";
    case "family_private":
      return "家人私密锁";
  }
}

function laneMeta(lane: VisibilityLane): { label: string; cardClass: string; badgeClass: string } {
  switch (lane) {
    case "customer_facing":
      return { label: "对客台面", cardClass: "span-lane-facing", badgeClass: "tag-accent" };
    case "internal_backchannel":
      return { label: "幕后底牌", cardClass: "span-lane-backchannel", badgeClass: "tag-warning" };
    case "radar_signal":
      return { label: "社群信号", cardClass: "", badgeClass: "" };
  }
}

function anchorTypeLabel(kind: AnchorType): string {
  switch (kind) {
    case "domain":
      return "企业域名";
    case "company_name":
      return "企业简称";
    case "external_person":
      return "外部联系人";
    case "file_prefix":
      return "文件前缀";
    case "keyword_phrase":
      return "业务短语";
  }
}

export function App(): ReactElement {
  const [tab, setTab] = useState<ActiveTab>("agent");
  const [agentSubView, setAgentSubView] = useState<AgentSubView>("inbox");
  const [channelSubView, setChannelSubView] = useState<ChannelSubView>("stream");
  const [memorySubView, setMemorySubView] = useState<MemorySubView>("profiles");
  const [loading, setLoading] = useState<boolean>(true);
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [errorState, setErrorState] = useState<SelfHealingError | null>(null);
  const [noticeBanner, setNoticeBanner] = useState<string | null>(null);

  const [channels, setChannels] = useState<VirtualChannel[]>([]);
  const [activeChannelId, setActiveChannelId] = useState<string>("");
  const [channelSpans, setChannelSpans] = useState<MessageSpan[]>([]);
  const [channelTodos, setChannelTodos] = useState<ActionTodo[]>([]);
  const [lastChannelOp, setLastChannelOp] = useState<ChannelBindOp | null>(null);
  const [expandedSpanIds, setExpandedSpanIds] = useState<Set<string>>(new Set());
  const [proposalNames, setProposalNames] = useState<Record<string, string>>({});
  const [proposalBindPeople, setProposalBindPeople] = useState<Record<string, boolean>>({});
  const [showCreateChannel, setShowCreateChannel] = useState<boolean>(false);
  const [showAddAnchor, setShowAddAnchor] = useState<boolean>(false);
  const [channelFilter, setChannelFilter] = useState<string>("");
  const [newChannelName, setNewChannelName] = useState<string>("");
  const [newChannelDomain, setNewChannelDomain] = useState<string>("");
  const [newAnchorType, setNewAnchorType] = useState<AnchorType>("domain");
  const [newAnchorValue, setNewAnchorValue] = useState<string>("");
  const [searchChannelId, setSearchChannelId] = useState<string>("");

  const [sessions, setSessions] = useState<ChatSession[]>([]);
  const [activeSessionId, setActiveSessionId] = useState<string>("");
  const [clusters, setClusters] = useState<ThreadClusterCard[]>([]);
  const [messages, setMessages] = useState<NormalizedMessage[]>([]);
  const [todos, setTodos] = useState<ActionTodo[]>([]);
  const [settings, setSettings] = useState<AppSettings | null>(null);
  const [providerSettings, setProviderSettings] = useState<PublicProviderSettings | null>(null);
  const [providerDraft, setProviderDraft] = useState<ProviderDraftState | null>(null);
  const [entries, setEntries] = useState<AnalysisEntry[]>([]);
  const [proactiveItems, setProactiveItems] = useState<ProactiveItem[]>([]);
  const [todayEvents, setTodayEvents] = useState<ProactiveItem[]>([]);
  const [agentTasks, setAgentTasks] = useState<AgentTask[]>([]);
  const [agentExecutors, setAgentExecutors] = useState<AgentExecutor[]>([]);
  const [agentChoice, setAgentChoice] = useState("claude");
  const [agentChats, setAgentChats] = useState<AgentChat[]>([]);
  const [activeChatId, setActiveChatId] = useState<string>("");
  const [agentTurns, setAgentTurns] = useState<AgentChatTurn[]>([]);
  const [agentDraft, setAgentDraft] = useState<string>("");
  const [agentContext, setAgentContext] = useState<AgentContextRef[]>([]);
  const [agentAlwaysAllowed, setAgentAlwaysAllowed] = useState<string[]>([]);
  const [agentSkills, setAgentSkills] = useState<AgentSkillSummary[]>([]);
  const [quickCommand, setQuickCommand] = useState<string>("");
  const [taskDeliverables, setTaskDeliverables] = useState<Record<string, AgentDeliverables>>({});
  const [memoryProfiles, setMemoryProfiles] = useState<MemoryProfile[]>([]);
  const [memoryKindFilter, setMemoryKindFilter] = useState<"all" | MemoryEntityKind>("all");
  const [memoryQuery, setMemoryQuery] = useState<string>("");
  const [memoryNoteDrafts, setMemoryNoteDrafts] = useState<Record<string, string>>({});
  const [newMemTitle, setNewMemTitle] = useState<string>("");
  const [newMemKind, setNewMemKind] = useState<MemoryEntityKind>("person");
  const [newMemSubtitle, setNewMemSubtitle] = useState<string>("");
  const [newMemSummary, setNewMemSummary] = useState<string>("");
  const [newMemNotes, setNewMemNotes] = useState<string>("");
  const [providerPresets, setProviderPresets] = useState<ProviderPresetItem[]>([]);
  const [agentPersona, setAgentPersona] = useState<PersonalAgentPersona>({
    owner_name: "我",
    role_title: "业务负责人",
    organization: "",
    reply_style: "简练直接、自然真人微信口吻、先给结论再列关键点、绝不用客服套话",
    taboo_redlines: "涉及报价折扣、合同签署、税务申报、付款转账一律停在待确认步，绝不擅自承诺",
    focus_priorities: "高优客户交付、商机跟进、重要承诺不漏单",
    updated_ts: 0,
  });
  const [personalBrief, setPersonalBrief] = useState<PersonalBriefReport | null>(null);
  const [settingsSessionQuery, setSettingsSessionQuery] = useState("");
  const [subscriptions, setSubscriptions] = useState<WatchSubscription[]>([]);
  const [materials, setMaterials] = useState<MaterialAsset[]>([]);
  const [proactiveSettings, setProactiveSettings] = useState<ProactiveSettings | null>(null);
  const [daemonStatus, setDaemonStatus] = useState<DaemonRuntimeStatus | null>(null);
  const [onboarded, setOnboarded] = useState<boolean>(
    () => window.localStorage.getItem("weslack_onboarded_v1") === "1",
  );
  const [onboardingStep, setOnboardingStep] = useState(0);
  const [onboardingSelected, setOnboardingSelected] = useState<Set<string>>(new Set());
  const [onboardingBusy, setOnboardingBusy] = useState(false);
  const [onboardingResult, setOnboardingResult] = useState<{ channels: number; spans: number } | null>(null);
  const [pulseFilter, setPulseFilter] = useState<"all" | CircleTier | "reminders">("all");
  const [reminderInput, setReminderInput] = useState<string>("");
  const [subName, setSubName] = useState<string>("");
  const [subQuery, setSubQuery] = useState<string>("");
  const [subExclude, setSubExclude] = useState<string>("");
  const [materialQuery, setMaterialQuery] = useState<string>("");
  const [newMatTitle, setNewMatTitle] = useState<string>("");
  const [newMatKind, setNewMatKind] = useState<MaterialKind>("snippet");
  const [newMatFilePath, setNewMatFilePath] = useState<string>("");
  const [newMatContent, setNewMatContent] = useState<string>("");
  const [newMatTags, setNewMatTags] = useState<string>("");
  const [scanDirInput, setScanDirInput] = useState<string>("");
  const [pasteChat, setPasteChat] = useState<string>("");
  const [pasteText, setPasteText] = useState<string>("");
  const [pasteStatus, setPasteStatus] = useState<string>("");
  const [archiveQuery, setArchiveQuery] = useState<string>("");
  const [expandedEntryId, setExpandedEntryId] = useState<number | null>(null);
  const [copiedDraftKey, setCopiedDraftKey] = useState<string | null>(null);
  const [snap, setSnap] = useState<SidecarSnapPlan | null>(null);
  const [vaultStatus, setVaultStatus] = useState<VaultStatusReport | null>(null);
  const [totalIndexed, setTotalIndexed] = useState<number>(0);

  const [selectedClusterId, setSelectedClusterId] = useState<string | null>(null);
  const [contextExpanded, setContextExpanded] = useState<boolean>(false);
  const [highlightedMessageIds, setHighlightedMessageIds] = useState<Set<string>>(new Set());

  const [editingTodoId, setEditingTodoId] = useState<string | null>(null);
  const [editingTodoTitle, setEditingTodoTitle] = useState<string>("");
  const [lastReceipt, setLastReceipt] = useState<WebhookReceipt | null>(null);

  const [searchQuery, setSearchQuery] = useState<string>("宁波港不锈钢铰链FOB报价");
  const [searchResult, setSearchResult] = useState<HybridSearchResponse | null>(null);

  const [helpLang, setHelpLang] = useState<"zh" | "en">("zh");
  const [themePref, setThemePref] = useState<"system" | "light" | "dark">("system");

  const defaultPaidPlan =
    CLOUD_CATALOG.plans.find((p) => p.cta_mode === "waitlist")?.id ?? "cloud_pro";
  const [selectedPlanId, setSelectedPlanId] = useState<string>(defaultPaidPlan);
  const [waitlistEmail, setWaitlistEmail] = useState<string>("");
  const [waitlistScenario, setWaitlistScenario] = useState<string>(
    CLOUD_CATALOG.scenarios[0]?.value ?? "foreign_trade",
  );
  const [waitlistConsent, setWaitlistConsent] = useState<boolean>(false);
  const [waitlistResult, setWaitlistResult] = useState<{
    summary: string;
    githubUrl: string;
  } | null>(null);

  const settingsDialogRef = useRef<HTMLDialogElement | null>(null);
  const helpDialogRef = useRef<HTMLDialogElement | null>(null);
  const cloudDialogRef = useRef<HTMLDialogElement | null>(null);
  const waitlistEmailRef = useRef<HTMLInputElement | null>(null);
  const pasteFormRef = useRef<HTMLFormElement | null>(null);
  const pasteTextRef = useRef<HTMLTextAreaElement | null>(null);
  const providerFieldsetRef = useRef<HTMLFieldSetElement | null>(null);
  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const archiveTimerRef = useRef<number | undefined>(undefined);

  const settingsTitleId = useId();
  const helpTitleId = useId();
  const cloudTitleId = useId();
  const pasteFormTitleId = useId();
  const pasteChatId = useId();
  const pasteTextId = useId();
  const archiveQueryId = useId();
  const feishuInputId = useId();
  const feishuErrId = useId();
  const notionInputId = useId();
  const notionErrId = useId();
  const dimInputId = useId();
  const dimErrId = useId();
  const waitlistEmailId = useId();
  const waitlistEmailErrId = useId();

  useEffect(() => {
    initFormValidationAriaSync();
  }, []);

  useEffect(() => {
    const cleanSettings = attachDialogEnhancements(settingsDialogRef.current);
    const cleanHelp = attachDialogEnhancements(helpDialogRef.current);
    const cleanCloud = attachDialogEnhancements(cloudDialogRef.current);
    return () => {
      cleanSettings();
      cleanHelp();
      cleanCloud();
    };
  }, []);

  useEffect(() => {
    const root = document.documentElement;
    if (themePref === "system") {
      delete root.dataset.theme;
    } else {
      root.dataset.theme = themePref;
    }
  }, [themePref]);

  useEffect(() => {
    const tabOrder: ActiveTab[] = ["agent", "channels", "memory"];
    const onGlobalKeyDown = (ev: globalThis.KeyboardEvent) => {
      if (ev.isComposing || (!ev.metaKey && !ev.ctrlKey) || ev.altKey) return;
      if (
        settingsDialogRef.current?.open ||
        helpDialogRef.current?.open ||
        cloudDialogRef.current?.open
      ) {
        return;
      }
      const key = ev.key.toLowerCase();
      if (key === "k") {
        ev.preventDefault();
        setTab("memory");
        setMemorySubView("search");
        setContextExpanded(false);
        window.setTimeout(() => {
          searchInputRef.current?.focus();
          searchInputRef.current?.select();
        }, 0);
        return;
      }
      const target = ev.target as HTMLElement | null;
      const inEditable =
        target &&
        (target.tagName === "INPUT" ||
          target.tagName === "TEXTAREA" ||
          target.tagName === "SELECT" ||
          target.isContentEditable);
      if (inEditable) return;
      const num = Number(ev.key);
      if (num >= 1 && num <= tabOrder.length) {
        ev.preventDefault();
        const nextTab = tabOrder[num - 1];
        setTab(nextTab);
        setContextExpanded(false);
      }
    };
    window.addEventListener("keydown", onGlobalKeyDown);
    return () => window.removeEventListener("keydown", onGlobalKeyDown);
  }, []);

  const loadBootstrap = async (autoSeed = true) => {
    const params = new URLSearchParams(window.location.search);
    const forcedState = params.get("view_state");
    if (forcedState === "loading") {
      setLoading(true);
      setErrorState(null);
      return;
    }

    setLoading(true);
    setErrorState(null);
    const res = await callBackendRpc<BootstrapPayload>("bootstrap", { auto_seed: autoSeed });
    setLoading(false);

    if (!res.ok) {
      setErrorState(res.error);
      return;
    }

    const d = res.data;
    setSessions(d.sessions);
    setChannels(d.channels ?? []);
    const initialChannelId = d.active_channel_id ?? d.channels?.[0]?.channel_id ?? "";
    setActiveChannelId(initialChannelId);
    setChannelSpans(d.channel_spans ?? []);
    setChannelTodos([]);
    setLastChannelOp(d.last_channel_op ?? null);
    setSettings(d.settings);
    setProviderSettings(d.provider_settings);
    setProviderDraft(toProviderDraft(d.provider_settings));
    setProviderPresets(d.provider_presets ?? []);
    if (d.agent_persona) {
      setAgentPersona(d.agent_persona);
    }
    setEntries(d.entries ?? []);
    if ((d.entries ?? []).length > 0) {
      setExpandedEntryId(d.entries[0].id);
    }
    setProactiveItems(d.proactive_items ?? []);
    setAgentTasks(d.agent_tasks ?? []);
    setAgentChats(d.agent_chats ?? []);
    setMemoryProfiles(d.memory_profiles ?? []);
    setAgentSkills(d.agent_skills ?? []);
    setSubscriptions(d.subscriptions ?? []);
    setMaterials(d.materials ?? []);
    if (d.proactive_settings) {
      setProactiveSettings(d.proactive_settings);
    }
    // 今日事件：从 proactive_items 中筛选 P0/P1 且 24 小时内创建的
    const nowTs = Date.now() / 1000;
    const today = (d.proactive_items ?? [])
      .filter((item) => {
        const isRecent = nowTs - item.created_at_ts < 86400;
        const isUrgent = item.priority === "p0_urgent" || item.priority === "p1_important";
        return isRecent && isUrgent;
      })
      .slice(0, 10);
    setTodayEvents(today);
    if (d.daemon_status) {
      setDaemonStatus(d.daemon_status);
    }
    setSnap(d.snap);
    setVaultStatus(d.vault_status);
    setTotalIndexed(d.total_indexed);

    if (d.snap.uipi_mismatch) {
      setErrorState({
        error_code: "ERR_UIPI_PRIVILEGE_MISMATCH",
        message: "检测到聊天客户端运行在更高管理员权限下，系统拦截了窗口位置跟随事件。",
        hint: "请以标准用户身份重新启动聊天客户端，或保持侧边栏独立置顶继续使用。",
      });
    }

    if (forcedState === "empty") {
      setTab("channels");
      setChannelSubView("clusters");
      setActiveSessionId("");
      setClusters([]);
      setMessages([]);
      setTodos([]);
      setContextExpanded(false);
      return;
    }

    if (forcedState === "error") {
      setTab("channels");
      setChannelSubView("clusters");
      setActiveSessionId("grp-private-03");
      setClusters([]);
      setMessages([]);
      setTodos([]);
      setContextExpanded(false);
      setErrorState({
        error_code: "ERR_SESSION_NOT_WHITELISTED",
        message: "所选会话尚未加入只读监听白名单，已阻断消息读取。",
        hint: "点击下方「授权加入监听白名单」，或打开「设置」勾选该群聊后再刷新聚类。",
      });
      return;
    }

    setActiveSessionId(d.active_session_id ?? "");
    setClusters(d.clusters);
    setMessages(d.messages);
    setTodos(d.todos);
    setContextExpanded(false);
    if (d.clusters.length > 0) {
      setSelectedClusterId(d.clusters[0].cluster_id);
      setHighlightedMessageIds(new Set(d.clusters[0].message_ids));
    }

    if (params.get("modal") === "cloud" && cloudDialogRef.current && !cloudDialogRef.current.open) {
      cloudDialogRef.current.showModal();
    }
  };

  const refreshProactiveFeedSilent = async () => {
    const res = await callBackendRpc<{
      items: ProactiveItem[];
      daemon_status: DaemonRuntimeStatus;
    }>("list_proactive_feed", { include_resolved: false });
    if (res.ok) {
      setProactiveItems(res.data.items);
      setDaemonStatus(res.data.daemon_status);
    }
    const chRes = await callBackendRpc<{
      channels: VirtualChannel[];
      last_channel_op?: ChannelBindOp | null;
    }>("list_channels", {});
    if (chRes.ok) {
      setChannels(chRes.data.channels);
      setLastChannelOp(chRes.data.last_channel_op ?? null);
    }
  };

  const handleSelectChannel = async (channelId: string) => {
    setActiveChannelId(channelId);
    setNoticeBanner(null);
    if (!channelId) {
      setChannelSpans([]);
      setChannelTodos([]);
      return;
    }
    setBusyAction(`ch-select-${channelId}`);
    const res = await callBackendRpc<{
      channel: VirtualChannel;
      spans: MessageSpan[];
      todos: ActionTodo[];
      last_channel_op?: ChannelBindOp | null;
    }>("select_channel", { channel_id: channelId, limit: 80 });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setChannelSpans(res.data.spans);
    setChannelTodos(res.data.todos);
    setLastChannelOp(res.data.last_channel_op ?? null);
    setChannels((prev) =>
      prev.map((c) => (c.channel_id === res.data.channel.channel_id ? res.data.channel : c)),
    );
  };

  const handleCreateChannel = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    const displayName = newChannelName.trim();
    if (!displayName) return;
    setBusyAction("create-channel");
    const res = await callBackendRpc<{
      channel: VirtualChannel;
      channels: VirtualChannel[];
      spans: MessageSpan[];
    }>("create_channel", {
      display_name: displayName,
      kind: "customer_deal",
      primary_domain: newChannelDomain.trim() || undefined,
    });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setChannels(res.data.channels);
    setActiveChannelId(res.data.channel.channel_id);
    setChannelSpans(res.data.spans);
    setChannelTodos([]);
    setNewChannelName("");
    setNewChannelDomain("");
    setShowCreateChannel(false);
    setNoticeBanner(`已新建频道 #${res.data.channel.display_name} 并完成跨会话自动回扫。`);
  };

  const handleConfirmProposedChannel = async (span: MessageSpan) => {
    const proposal = span.proposed_channel;
    if (!proposal) return;
    const chosenName = (proposalNames[span.span_id] ?? proposal.suggested_name).trim();
    if (!chosenName) return;
    const shouldBindPeople = proposalBindPeople[span.span_id] ?? true;
    const peopleToBind = shouldBindPeople ? proposal.candidate_people : [];
    setBusyAction(`confirm-prop-${span.span_id}`);
    const res = await callBackendRpc<{
      channel: VirtualChannel;
      op: ChannelBindOp;
      channels: VirtualChannel[];
      spans: MessageSpan[];
      triage_spans: MessageSpan[];
    }>("confirm_proposed_channel", {
      span_id: span.span_id,
      display_name: chosenName,
      primary_domain: proposal.primary_domain || undefined,
      bind_people: peopleToBind,
    });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setChannels(res.data.channels);
    setLastChannelOp(res.data.op);
    setActiveChannelId(res.data.channel.channel_id);
    setChannelSpans(res.data.spans);
    setChannelTodos([]);
    setNoticeBanner(
      `已建档 #${res.data.channel.display_name}（锚定 ${proposal.primary_domain}${peopleToBind.length > 0 ? ` + ${peopleToBind.join("、")}` : ""}），并自动拉回同主题片段，可随时一键撤销。`,
    );
  };

  const handleAssignSpanChannel = async (
    span: MessageSpan,
    targetChannelId: string,
    learnContext = true,
  ) => {
    if (!targetChannelId || targetChannelId === span.channel_id) return;
    setBusyAction(`assign-${span.span_id}`);
    const res = await callBackendRpc<{
      span: MessageSpan;
      op: ChannelBindOp;
      channels: VirtualChannel[];
      spans: MessageSpan[];
      triage_spans: MessageSpan[];
    }>("assign_span_channel", {
      span_id: span.span_id,
      target_channel_id: targetChannelId,
      learn_people: learnContext ? span.extracted_people : [],
      learn_domains: learnContext ? span.extracted_domains : [],
    });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setChannels(res.data.channels);
    setLastChannelOp(res.data.op);
    if (activeChannelId === TRIAGE_INBOX_CHANNEL_ID) {
      setChannelSpans(res.data.triage_spans);
    } else if (activeChannelId === targetChannelId) {
      setChannelSpans(res.data.spans);
    } else {
      await handleSelectChannel(activeChannelId);
    }
    const targetName =
      res.data.channels.find((c) => c.channel_id === targetChannelId)?.display_name ??
      targetChannelId;
    setNoticeBanner(`已将该段对话归入 #${targetName} 并锁定，支持一键撤销。`);
  };

  const handleSplitSpan = async (spanId: string, splitAtMessageId: string) => {
    setBusyAction(`split-${splitAtMessageId}`);
    const res = await callBackendRpc<{
      head_span: MessageSpan;
      tail_span: MessageSpan;
      op: ChannelBindOp;
      channels: VirtualChannel[];
      spans: MessageSpan[];
    }>("split_message_span", {
      span_id: spanId,
      split_at_message_id: splitAtMessageId,
      target_channel_id: TRIAGE_INBOX_CHANNEL_ID,
    });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setChannels(res.data.channels);
    setLastChannelOp(res.data.op);
    setChannelSpans(res.data.spans);
    setNoticeBanner("已从该句拆出独立话轮并送入 #待归属收件箱，可继续改绑或撤销。");
  };

  const handleAddAnchor = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    if (!activeChannelId || !newAnchorValue.trim()) return;
    setBusyAction("add-anchor");
    const res = await callBackendRpc<{
      channel: VirtualChannel | null;
      channels: VirtualChannel[];
      spans: MessageSpan[];
    }>("upsert_channel_anchor", {
      channel_id: activeChannelId,
      anchor_type: newAnchorType,
      anchor_value: newAnchorValue.trim(),
    });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setNewAnchorValue("");
    setChannels(res.data.channels);
    setChannelSpans(res.data.spans);
    setNoticeBanner("已新增频道识别锚点并重新归位匹配话轮。");
  };

  const handleDeleteAnchor = async (anchorId: string) => {
    setBusyAction(`del-anchor-${anchorId}`);
    const res = await callBackendRpc<{ channels: VirtualChannel[] }>("delete_channel_anchor", {
      anchor_id: anchorId,
    });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setChannels(res.data.channels);
    if (activeChannelId) {
      await handleSelectChannel(activeChannelId);
    }
  };

  const handleSetSessionRouting = async (sessionId: string, mode: SessionRoutingMode) => {
    setBusyAction(`routing-${sessionId}`);
    const res = await callBackendRpc<{
      session: ChatSession;
      sessions: ChatSession[];
      channels: VirtualChannel[];
    }>("set_session_routing", {
      session_id: sessionId,
      routing_mode: mode,
    });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setSessions(res.data.sessions);
    setChannels(res.data.channels);
    if (activeChannelId) {
      await handleSelectChannel(activeChannelId);
    }
    setNoticeBanner(`已更新「${res.data.session.title}」的频道分诊模式并重算频道。`);
  };

  const handleUndoChannelOp = async () => {
    setBusyAction("undo-channel-op");
    const res = await callBackendRpc<{
      active_channel_id: string;
      channels: VirtualChannel[];
      spans: MessageSpan[];
      last_channel_op?: ChannelBindOp | null;
    }>("undo_channel_op", { op_id: lastChannelOp?.op_id });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setChannels(res.data.channels);
    setActiveChannelId(res.data.active_channel_id);
    setChannelSpans(res.data.spans);
    setChannelTodos([]);
    setLastChannelOp(res.data.last_channel_op ?? null);
    setNoticeBanner("已撤销上次频道归位/拆分操作，并自动回滚相关学习锚点。");
  };

  const handleRebuildChannels = async () => {
    setBusyAction("rebuild-channels");
    const res = await callBackendRpc<{
      channels: VirtualChannel[];
      active_channel_id?: string | null;
      spans: MessageSpan[];
    }>("rebuild_channels", { channel_id: activeChannelId || undefined });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setChannels(res.data.channels);
    if (res.data.active_channel_id) {
      setActiveChannelId(res.data.active_channel_id);
    }
    setChannelSpans(res.data.spans);
    setNoticeBanner("已完成全部白名单会话的跨群话题分诊与频道重算。");
  };

  const toggleSpanExpanded = (spanId: string) => {
    setExpandedSpanIds((prev) => {
      const next = new Set(prev);
      if (next.has(spanId)) {
        next.delete(spanId);
      } else {
        next.add(spanId);
      }
      return next;
    });
  };

  useEffect(() => {
    void loadBootstrap(true);
    const unsub = subscribeProactiveEvents(() => {
      void refreshProactiveFeedSilent();
    });
    return () => {
      unsub();
    };
  }, []);

  const handleSelectSession = async (sessionId: string) => {
    setActiveSessionId(sessionId);
    setNoticeBanner(null);
    setLastReceipt(null);
    setContextExpanded(false);
    if (!sessionId) {
      setClusters([]);
      setMessages([]);
      setTodos([]);
      setErrorState(null);
      return;
    }

    setBusyAction("switching");
    const res = await callBackendRpc<{
      session_id: string;
      clusters: ThreadClusterCard[];
      messages: NormalizedMessage[];
      todos: ActionTodo[];
    }>("select_session", { session_id: sessionId });
    setBusyAction(null);

    if (!res.ok) {
      setClusters([]);
      setMessages([]);
      setTodos([]);
      setErrorState(res.error);
      return;
    }

    setErrorState(null);
    setClusters(res.data.clusters);
    setMessages(res.data.messages);
    setTodos(res.data.todos);
    if (res.data.clusters.length > 0) {
      setSelectedClusterId(res.data.clusters[0].cluster_id);
      setHighlightedMessageIds(new Set(res.data.clusters[0].message_ids));
    } else {
      setSelectedClusterId(null);
      setHighlightedMessageIds(new Set());
    }
  };

  const handleAuthorizeSelectedSession = async () => {
    if (!activeSessionId) return;
    setBusyAction("whitelist");
    const wlRes = await callBackendRpc<{ sessions: ChatSession[] }>("set_session_whitelist", {
      session_id: activeSessionId,
      whitelisted: true,
    });
    setBusyAction(null);
    if (!wlRes.ok) {
      setErrorState(wlRes.error);
      return;
    }
    setSessions(wlRes.data.sessions);
    await handleSelectSession(activeSessionId);
  };

  const forcedOnboardingPreview =
    new URLSearchParams(window.location.search).get("onboarding") === "1";


  const onboardingCandidates = sessions
    .filter((s) => !s.blacklisted && !s.whitelisted && s.circle !== "family_inner")
    .sort((a, b) => b.message_count - a.message_count)
    .slice(0, 8);

  const completeOnboarding = () => {
    window.localStorage.setItem("weslack_onboarded_v1", "1");
    setOnboarded(true);
    setOnboardingStep(0);
  };

  const beginOnboardingPick = () => {
    setOnboardingSelected(new Set(onboardingCandidates.map((s) => s.session_id)));
    setOnboardingStep(1);
  };

  const toggleOnboardingSession = (sessionId: string) => {
    setOnboardingSelected((prev) => {
      const next = new Set(prev);
      if (next.has(sessionId)) {
        next.delete(sessionId);
      } else {
        next.add(sessionId);
      }
      return next;
    });
  };

  const handleOnboardingActivate = async () => {
    const ids = [...onboardingSelected];
    if (ids.length === 0) return;
    setOnboardingBusy(true);
    for (const id of ids) {
      const res = await callBackendRpc<{ sessions: ChatSession[] }>("set_session_whitelist", {
        session_id: id,
        whitelisted: true,
      });
      if (res.ok) {
        setSessions(res.data.sessions);
      }
    }
    const rebuilt = await callBackendRpc<{
      channels: VirtualChannel[];
      spans: MessageSpan[];
      active_channel_id?: string | null;
    }>("rebuild_channels", {});
    setOnboardingBusy(false);
    if (!rebuilt.ok) {
      setErrorState(rebuilt.error);
      return;
    }
    setChannels(rebuilt.data.channels);
    setChannelSpans(rebuilt.data.spans);
    if (rebuilt.data.active_channel_id) {
      setActiveChannelId(rebuilt.data.active_channel_id);
    }
    const customerChannels = rebuilt.data.channels.filter(
      (c) => c.channel_id !== TRIAGE_INBOX_CHANNEL_ID && c.kind !== "family_private",
    );
    setOnboardingResult({ channels: customerChannels.length, spans: rebuilt.data.spans.length });
    setOnboardingStep(2);
  };

  const handleScanAgentTasks = async () => {
    setBusyAction("agent-scan");
    const res = await callBackendRpc<{ created: number; tasks: AgentTask[] }>("agent_task_scan", {});
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setAgentTasks(res.data.tasks);
    setNoticeBanner(
      res.data.created > 0
        ? `发现 ${res.data.created} 条可交给本地智能体处理的业务事件。`
        : "暂未发现新的可执行事件。",
    );
  };

  const handleApproveAgentTask = async (taskId: string) => {
    setBusyAction(`agent-approve-${taskId}`);
    const res = await callBackendRpc<{ task: AgentTask; tasks: AgentTask[] }>(
      "agent_task_approve",
      { task_id: taskId, agent: agentChoice },
    );
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setAgentTasks(res.data.tasks);
    setNoticeBanner("本地智能体已开始自主执行，结果会在完成后回到这里。");
  };

  const handleRespondAgentPermission = async (decision: "once" | "always" | "reject") => {
    if (!activeChatId) return;
    setBusyAction("agent-permission");
    const res = await callBackendRpc<{
      turns: AgentChatTurn[];
      chat: AgentChat | null;
      always_allowed?: string[];
    }>("agent_permission_respond", { chat_id: activeChatId, decision });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setAgentTurns(res.data.turns);
    setAgentAlwaysAllowed(res.data.always_allowed ?? []);
    if (res.data.chat) {
      setAgentChats((prev) =>
        prev.map((c) => (c.chat_id === res.data.chat?.chat_id ? (res.data.chat as AgentChat) : c)),
      );
    }
    setNoticeBanner(
      decision === "always"
        ? "本会话已对该类操作改为自动放行，随时可撤销。"
        : decision === "once"
          ? "已放行这一步，智能体继续执行。"
          : "已拒绝这一步，智能体将换方案或停下。",
    );
  };

  const handleClearAgentAlwaysAllowed = async () => {
    if (!activeChatId) return;
    setBusyAction("agent-permission-clear");
    const res = await callBackendRpc<{ cleared: number }>("agent_permission_clear_always", {
      chat_id: activeChatId,
    });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setAgentAlwaysAllowed([]);
    setNoticeBanner(`已撤销本会话的自动放行（${res.data.cleared} 类），恢复逐次确认。`);
  };

  const handleCopyTaskReply = async (task: AgentTask) => {
    const reply = extractSuggestedReply(task.result) ?? task.result.trim();
    if (!reply) return;
    await handleStageAgentHandoff("copy_reply", reply, undefined, false);
  };

  const handleStageAgentHandoff = async (
    mode:
      | "copy_reply"
      | "clipboard_file"
      | "reveal_finder"
      | "activate_wechat"
      | "bundle_handoff",
    text?: string,
    filePath?: string,
    activateWechat = false,
  ) => {
    setBusyAction(`handoff-${mode}`);
    const res = await callBackendRpc<{
      staged: { hint?: string; staged_text?: string; native_applied?: boolean };
    }>("agent_handoff_stage", {
      mode,
      text,
      file_path: filePath,
      activate_wechat: activateWechat,
    });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    if (mode === "copy_reply" && text && !res.data.staged?.native_applied) {
      try {
        await navigator.clipboard.writeText(text);
      } catch (err) {
        console.error("[WeSlack] browser clipboard fallback failed:", err);
      }
    }
    setErrorState(null);
    setNoticeBanner(res.data.staged?.hint ?? "已备妥剪贴板内容，切回微信按 Cmd+V 即可发送。");
  };

  const handleLoadTaskDeliverables = async (taskId: string) => {
    const res = await callBackendRpc<{ deliverables: AgentDeliverables }>(
      "agent_extract_deliverables",
      { task_id: taskId },
    );
    if (res.ok) {
      setTaskDeliverables((prev) => ({ ...prev, [taskId]: res.data.deliverables }));
    }
  };

  const handleQuickCommandSubmit = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    const cmd = quickCommand.trim();
    if (!cmd) return;
    setBusyAction("quick-command");
    const created = await callBackendRpc<{
      chat: AgentChat;
      context: AgentContextRef[];
      chats: AgentChat[];
    }>("agent_chat_create", {
      title: cmd.slice(0, 24),
      session_id: activeSessionId,
      channel_id: activeChannelId,
      agent: agentChoice,
    });
    if (!created.ok) {
      setBusyAction(null);
      setErrorState(created.error);
      return;
    }
    const chatId = created.data.chat.chat_id;
    setAgentChats(created.data.chats);
    setActiveChatId(chatId);
    setAgentContext(created.data.context);
    setTab("agent");
    setAgentSubView("chat");
    const sent = await callBackendRpc<{
      chat: AgentChat;
      turns: AgentChatTurn[];
      chats: AgentChat[];
    }>("agent_chat_send", {
      chat_id: chatId,
      text: cmd,
      agent: agentChoice,
    });
    setBusyAction(null);
    if (!sent.ok) {
      setErrorState(sent.error);
      return;
    }
    setQuickCommand("");
    setAgentTurns(sent.data.turns);
    setAgentChats(sent.data.chats);
  };

  const handleTranscribeVoiceMessage = async (messageId: string) => {
    setBusyAction(`voice-${messageId}`);
    const res = await callBackendRpc<{
      record: VoiceTranscriptRecord;
      message: NormalizedMessage;
    }>("transcribe_voice_message", { message_id: messageId });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setNoticeBanner(`已完成本机离线语音转写（${res.data.record.engine}），已同步写入本地混合检索。`);
    if (activeChannelId) {
      void handleSelectChannel(activeChannelId);
    }
  };

  const handleTranscribeSessionVoices = async (sessionId: string) => {
    if (!sessionId) return;
    setBusyAction("voice-session");
    const res = await callBackendRpc<{
      transcribed: number;
      records: VoiceTranscriptRecord[];
    }>("transcribe_session_voices", { session_id: sessionId, limit: 5 });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setNoticeBanner(
      res.data.transcribed > 0
        ? `已离线转写 ${res.data.transcribed} 条微信语音并更新检索索引。`
        : "当前会话暂无未转写语音（或语音文件未在本地缓存）。",
    );
    if (activeChannelId) {
      void handleSelectChannel(activeChannelId);
    }
  };

  const handleSynthesizeMemories = async () => {
    setBusyAction("memory-synth");
    const res = await callBackendRpc<{ synthesized: number; memories: MemoryProfile[] }>(
      "synthesize_memories",
      {},
    );
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setMemoryProfiles(res.data.memories);
    setNoticeBanner(`已从微信脉络与深析台账刷新 ${res.data.synthesized} 份人物与事项长期记忆（人工备注完整保留）。`);
  };

  const handleCreateMemoryProfile = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    const title = newMemTitle.trim();
    if (!title) return;
    setBusyAction("memory-create");
    const res = await callBackendRpc<{ memory: MemoryProfile; memories: MemoryProfile[] }>(
      "upsert_memory",
      {
        kind: newMemKind,
        title,
        subtitle: newMemSubtitle.trim(),
        summary: newMemSummary.trim(),
        manual_notes: newMemNotes.trim(),
        pinned: true,
      },
    );
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setMemoryProfiles(res.data.memories);
    setNewMemTitle("");
    setNewMemSubtitle("");
    setNewMemSummary("");
    setNewMemNotes("");
    setNoticeBanner(`已新建长期记忆档案「${res.data.memory.title}」。`);
  };

  const handleSaveMemoryNote = async (profile: MemoryProfile, nextPinned?: boolean) => {
    setBusyAction(`memory-save-${profile.memory_id}`);
    const noteText =
      memoryNoteDrafts[profile.memory_id] !== undefined
        ? memoryNoteDrafts[profile.memory_id]
        : profile.manual_notes;
    const res = await callBackendRpc<{ memory: MemoryProfile; memories: MemoryProfile[] }>(
      "upsert_memory",
      {
        memory_id: profile.memory_id,
        kind: profile.kind,
        title: profile.title,
        manual_notes: noteText,
        pinned: nextPinned !== undefined ? nextPinned : profile.pinned,
      },
    );
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setMemoryProfiles(res.data.memories);
    setNoticeBanner(`已保存「${profile.title}」的长期记忆备注，后续分身执行将自动遵循。`);
  };

  const handleDeleteMemoryProfile = async (memoryId: string) => {
    const res = await callBackendRpc<{ deleted: boolean; memories: MemoryProfile[] }>(
      "delete_memory",
      { memory_id: memoryId },
    );
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setMemoryProfiles(res.data.memories);
  };

  const handlePromoteEntryToMemory = async (entryId: number) => {
    setBusyAction(`promote-mem-${entryId}`);
    const res = await callBackendRpc<{ memory: MemoryProfile; memories: MemoryProfile[] }>(
      "promote_entry_to_memory",
      { id: entryId },
    );
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setMemoryProfiles(res.data.memories);
    setNoticeBanner(`已将深析台账沉淀至长期记忆「${res.data.memory.title}」。`);
  };

  const handleStartAgentWithMemory = async (profile: MemoryProfile) => {
    const sid = profile.linked_session_ids[0] ?? activeSessionId;
    const cid = profile.linked_channel_id ?? activeChannelId;
    await handleCreateAgentChat(sid, cid);
    setAgentDraft(`结合「${profile.title}」的长期记忆与历史承诺，帮我梳理下一步动作并拟一版建议回复。`);
  };

  const handleDismissAgentTask = async (taskId: string) => {
    setBusyAction(`agent-dismiss-${taskId}`);
    const res = await callBackendRpc<{ tasks: AgentTask[] }>("agent_task_dismiss", {
      task_id: taskId,
    });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setAgentTasks(res.data.tasks);
  };

  const handleApplyDenoiseAll = async () => {
    setBusyAction("denoise-all");
    const res = await callBackendRpc<{ enabled: number; skipped: number; sessions: ChatSession[] }>(
      "apply_denoise_all",
      {},
    );
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setSessions(res.data.sessions);
    setNoticeBanner(
      `已对 ${res.data.enabled} 个会话开启只读降噪清洗，跳过 ${res.data.skipped} 个家人私密或黑名单会话。`,
    );
  };

  const handleRefreshAgentTasks = async () => {
    const res = await callBackendRpc<{ tasks: AgentTask[] }>("agent_tasks", {});
    if (res.ok) {
      setAgentTasks(res.data.tasks);
    }
  };

  const handlePruneAgentTasks = async () => {
    setBusyAction("agent-prune");
    const res = await callBackendRpc<{ cleared: number; tasks: AgentTask[] }>(
      "agent_task_prune",
      {},
    );
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setAgentTasks(res.data.tasks);
    setNoticeBanner(
      res.data.cleared > 0
        ? `已忽略 ${res.data.cleared} 条过期或已回复的旧提案。`
        : "没有需要清理的旧提案。",
    );
  };

  const loadAgentTurns = async (chatId: string) => {
    if (!chatId) {
      setAgentTurns([]);
      return;
    }
    const res = await callBackendRpc<{
      chat: AgentChat | null;
      turns: AgentChatTurn[];
      always_allowed?: string[];
    }>("agent_chat_turns", { chat_id: chatId });
    if (!res.ok) return;
    setAgentTurns(res.data.turns);
    setAgentAlwaysAllowed(res.data.always_allowed ?? []);
    if (res.data.chat) {
      setAgentChats((prev) =>
        prev.some((c) => c.chat_id === res.data.chat?.chat_id)
          ? prev.map((c) => (c.chat_id === res.data.chat?.chat_id ? (res.data.chat as AgentChat) : c))
          : [res.data.chat as AgentChat, ...prev],
      );
    }
  };

  const handleSelectAgentChat = async (chatId: string) => {
    setActiveChatId(chatId);
    setAgentDraft("");
    const target = agentChats.find((c) => c.chat_id === chatId);
    if (target) setAgentChoice(target.agent_id || agentChoice);
    await loadAgentTurns(chatId);
    const preview = await callBackendRpc<{ context: AgentContextRef[] }>("agent_context_preview", {
      session_id: target?.session_id ?? activeSessionId,
    });
    if (preview.ok) setAgentContext(preview.data.context);
  };

  const handleCreateAgentChat = async (
    sessionId: string,
    channelId: string,
    spanId?: string,
  ) => {
    setBusyAction("agent-chat-create");
    const res = await callBackendRpc<{
      chat: AgentChat;
      context: AgentContextRef[];
      chats: AgentChat[];
    }>("agent_chat_create", {
      session_id: sessionId,
      channel_id: channelId,
      agent: agentChoice,
      span_id: spanId,
    });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setAgentChats(res.data.chats);
    setActiveChatId(res.data.chat.chat_id);
    setAgentContext(res.data.context);
    setAgentTurns([]);
    setTab("agent");
    setAgentSubView("chat");
  };

  const handleSendAgentMessage = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    const text = agentDraft.trim();
    if (!text) return;
    let chatId = activeChatId;
    if (!chatId) {
      const created = await callBackendRpc<{
        chat: AgentChat;
        context: AgentContextRef[];
        chats: AgentChat[];
      }>("agent_chat_create", {
        session_id: activeSessionId,
        channel_id: activeChannelId,
        agent: agentChoice,
      });
      if (!created.ok) {
        setErrorState(created.error);
        return;
      }
      chatId = created.data.chat.chat_id;
      setAgentChats(created.data.chats);
      setActiveChatId(chatId);
    }
    setBusyAction("agent-send");
    const res = await callBackendRpc<{
      chat: AgentChat;
      turns: AgentChatTurn[];
      chats: AgentChat[];
    }>("agent_chat_send", {
      chat_id: chatId,
      text,
      agent: agentChoice,
    });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setAgentDraft("");
    setAgentTurns(res.data.turns);
    setAgentChats(res.data.chats);
  };

  useEffect(() => {
    if (tab !== "agent" || !activeChatId) return;
    const running = agentTurns.some((t) => t.role === "agent" && t.status === "running");
    const timer = window.setInterval(() => {
      void loadAgentTurns(activeChatId);
    }, running ? 4000 : 20000);
    return () => window.clearInterval(timer);
  }, [tab, activeChatId, agentTurns]);

  useEffect(() => {
    void (async () => {
      const res = await callBackendRpc<{
        executors: AgentExecutor[];
        acp_executors?: AgentExecutor[];
      }>("agent_executors", {});
      if (!res.ok) return;
      // 对话走 ACP 常驻会话；事件任务仍用单发执行器，这里优先展示 ACP 列表。
      const list = res.data.acp_executors?.length ? res.data.acp_executors : res.data.executors;
      setAgentExecutors(list);
      const current = list.find((e) => e.id === agentChoice);
      if (!current?.available) {
        const fallback = list.find((e) => e.available);
        if (fallback) setAgentChoice(fallback.id);
      }
    })();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    if (!agentTasks.some((t) => t.status === "running")) return;
    const timer = window.setInterval(() => {
      void handleRefreshAgentTasks();
    }, 8000);
    return () => window.clearInterval(timer);
  }, [agentTasks]);

  const handleRefreshClusters = async () => {
    if (!activeSessionId) return;
    setBusyAction("refresh");
    const res = await callBackendRpc<{
      clusters: ThreadClusterCard[];
      todos: ActionTodo[];
      fallback_notice: string | null;
    }>("refresh_clusters", { session_id: activeSessionId });
    setBusyAction(null);

    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setClusters(res.data.clusters);
    setTodos(res.data.todos);
    setNoticeBanner(
      res.data.fallback_notice ??
        `已完成过去 24 小时上下文折叠，生成 ${res.data.clusters.length} 张主题卡片。`,
    );
  };

  const handleSyncVaultSessions = async () => {
    setBusyAction("vault-sessions");
    const res = await callBackendRpc<{
      imported: number;
      sessions: ChatSession[];
      vault_status: VaultStatusReport;
    }>("sync_vault_sessions", { limit: 30 });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setSessions(res.data.sessions);
    setVaultStatus(res.data.vault_status);
    setNoticeBanner(
      `已发现 ${res.data.imported} 个最近会话（默认未勾选白名单，在设置中授权后才读取正文）。`,
    );
  };

  const handleSyncBeeperSessions = async () => {
    setBusyAction("beeper-sessions");
    const res = await callBackendRpc<{
      imported: number;
      sessions: ChatSession[];
      source: { token_env: string; token_present: boolean };
    }>("sync_beeper_sessions", { limit: 50 });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setSessions(res.data.sessions);
    setNoticeBanner(
      `已从本机 Beeper 网关发现 ${res.data.imported} 个会话（默认未授权，勾选白名单后才读取正文）。`,
    );
  };

  const handleSyncBeeperHistory = async () => {
    if (!activeSessionId.startsWith("beeper:")) return;
    setBusyAction("beeper-history");
    const res = await callBackendRpc<{
      session_id: string;
      inserted: number;
      clusters: ThreadClusterCard[];
      messages: NormalizedMessage[];
      todos: ActionTodo[];
    }>("sync_beeper_history", { session_id: activeSessionId, limit: 120 });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setClusters(res.data.clusters);
    setMessages(res.data.messages);
    setTodos(res.data.todos);
    setNoticeBanner(`已从本机同步 ${res.data.inserted} 条消息并重新折叠话题卡。`);
  };

  const handleSyncInsight = async (kind: "topic" | "action", id: string, preview: string) => {
    if (!window.confirm(`将以下脱敏派生快照同步到团队？\n\n${preview}\n\n原始聊天记录不会上传。`)) return;
    setBusyAction(`sync-${id}`);
    const res = await callBackendRpc<{ event_id: string }>("sync_insight", {
      kind, id, session_id: activeSessionId,
    });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setNoticeBanner(`已同步团队快照 ${res.data.event_id.slice(0, 12)}…`);
  };

  const handleSyncVaultHistory = async () => {
    if (!activeSessionId) return;
    setBusyAction("vault-history");
    const res = await callBackendRpc<{
      session_id: string;
      fetched: number;
      inserted: number;
      clusters: ThreadClusterCard[];
      messages: NormalizedMessage[];
      todos: ActionTodo[];
      total_indexed: number;
    }>("sync_vault_history", {
      session_id: activeSessionId,
      limit: 120,
      refresh_incremental: false,
    });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setClusters(res.data.clusters);
    setMessages(res.data.messages);
    setTodos(res.data.todos);
    setTotalIndexed(res.data.total_indexed);
    setNoticeBanner(
      `已同步 ${res.data.fetched} 条群聊记录（新增入库 ${res.data.inserted} 条）并更新话题卡片。`,
    );
  };

  const handleToggleTodo = async (todo: ActionTodo) => {
    const res = await callBackendRpc<ActionTodo>("update_todo", {
      todo_id: todo.todo_id,
      completed: !todo.completed,
    });
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setTodos((prev) => prev.map((t) => (t.todo_id === todo.todo_id ? res.data : t)));
  };

  const handleSaveTodoTitle = async (todoId: string) => {
    const res = await callBackendRpc<ActionTodo>("update_todo", {
      todo_id: todoId,
      title: editingTodoTitle,
    });
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setTodos((prev) => prev.map((t) => (t.todo_id === todoId ? res.data : t)));
    setEditingTodoId(null);
  };

  const handleDeleteTodo = async (todoId: string) => {
    const res = await callBackendRpc<{ deleted: string }>("delete_todo", { todo_id: todoId });
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setTodos((prev) => prev.filter((t) => t.todo_id !== todoId));
  };

  const handlePushTodo = async (
    todoId: string,
    target: "feishu" | "notion" | "wecom" | "dingtalk",
  ) => {
    const hasConfiguredUrl =
      target === "feishu"
        ? Boolean(settings?.feishu_webhook_url.trim())
        : target === "notion"
          ? Boolean(settings?.notion_webhook_url.trim())
          : target === "wecom"
            ? Boolean(settings?.wecom_webhook_url?.trim())
            : Boolean(settings?.dingtalk_webhook_url?.trim());

    setBusyAction(`push-${todoId}-${target}`);
    const res = await callBackendRpc<{ receipt: WebhookReceipt; todo: ActionTodo }>(
      "push_todo_external",
      {
        todo_id: todoId,
        target,
        dry_run: !hasConfiguredUrl,
      },
    );
    setBusyAction(null);

    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setLastReceipt(res.data.receipt);
    setTodos((prev) => prev.map((t) => (t.todo_id === todoId ? res.data.todo : t)));
  };

  const handleExportTodoIcs = async (todoId: string) => {
    setBusyAction(`ics-${todoId}`);
    const res = await callBackendRpc<{
      calendar: { ics_path: string; title: string; hint: string };
    }>("export_todo_ics", { todo_id: todoId, open_in_finder: true });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setNoticeBanner(`${res.data.calendar.hint}（${res.data.calendar.ics_path}）`);
  };

  const handleSavePersona = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    setBusyAction("save-persona");
    const res = await callBackendRpc<{ persona: PersonalAgentPersona }>("save_agent_persona", {
      persona: agentPersona,
    });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setAgentPersona(res.data.persona);
    setNoticeBanner("分身主理人设定与回复边界已保存，将在后续每次对话与自主执行中自动遵循。");
  };

  const handleGeneratePersonalBrief = async () => {
    setBusyAction("personal-brief");
    const res = await callBackendRpc<{ brief: PersonalBriefReport }>(
      "generate_personal_brief",
      {},
    );
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setPersonalBrief(res.data.brief);
    setNoticeBanner("已生成今日分身简报（已自动过滤家人私密圈层）。");
  };

  const handlePushPersonalBrief = async (target: "feishu" | "wecom" | "dingtalk") => {
    const hasUrl =
      target === "feishu"
        ? Boolean(settings?.feishu_webhook_url.trim())
        : target === "wecom"
          ? Boolean(settings?.wecom_webhook_url?.trim())
          : Boolean(settings?.dingtalk_webhook_url?.trim());
    setBusyAction(`brief-push-${target}`);
    const res = await callBackendRpc<{
      brief: PersonalBriefReport;
      receipt: WebhookReceipt;
    }>("push_personal_brief", { target, dry_run: !hasUrl });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setPersonalBrief(res.data.brief);
    setLastReceipt(res.data.receipt);
  };

  const handleCompleteAgentTask = async (taskId: string) => {
    setBusyAction(`agent-complete-${taskId}`);
    const res = await callBackendRpc<{
      task: AgentTask;
      tasks: AgentTask[];
      proactive_items?: ProactiveItem[];
    }>("agent_task_complete", { task_id: taskId });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setAgentTasks(res.data.tasks);
    if (res.data.proactive_items) {
      setProactiveItems(res.data.proactive_items);
    }
    setNoticeBanner("已标记该分身成果完成并同步消警对应会话提醒。");
  };

  const handleExtractImageText = async (messageId: string) => {
    setBusyAction(`ocr-${messageId}`);
    const res = await callBackendRpc<{ record: ImageOcrRecord; message: NormalizedMessage }>(
      "extract_image_text",
      { message_id: messageId },
    );
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setChannelSpans((prev) =>
      prev.map((sp) => ({
        ...sp,
        messages: sp.messages.map((m) =>
          m.message_id === messageId ? res.data.message : m,
        ),
      })),
    );
    setNoticeBanner(`端侧离线识图完成（${res.data.record.engine}），图中文字已同步写入检索库。`);
  };

  const handleSyncWechatFavorites = async () => {
    setBusyAction("sync-favorites");
    const res = await callBackendRpc<{ imported: number; materials: MaterialAsset[] }>(
      "sync_wechat_favorites",
      { limit: 30 },
    );
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setMaterials(res.data.materials);
    setNoticeBanner(
      res.data.imported > 0
        ? `已从微信收藏夹只读导入 ${res.data.imported} 份资料至随手弹药库。`
        : "本机微信收藏夹暂未发现可导入的新增文字或文章条目。",
    );
  };

  const handleSyncContactMoments = async (sessionId: string) => {
    setBusyAction(`moments-${sessionId}`);
    const res = await callBackendRpc<{
      synced: number;
      moments: ContactMomentItem[];
      memories: MemoryProfile[];
    }>("sync_contact_moments", { session_id: sessionId, limit: 6 });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setMemoryProfiles(res.data.memories);
    setNoticeBanner(
      res.data.synced > 0
        ? `已刷新该联系人近期 ${res.data.synced} 条朋友圈动态（仅限已授权非家人会话）。`
        : "暂未在本机朋友圈快照中检索到该联系人近期动态。",
    );
  };

  const applyProviderPreset = (preset: ProviderPresetItem) => {
    if (!providerDraft) return;
    const slot = preset.slot;
    const current = providerDraft.providers[slot];
    setProviderDraft({
      ...providerDraft,
      active: slot,
      providers: {
        ...providerDraft.providers,
        [slot]: {
          ...current,
          type: preset.provider_type,
          base_url: preset.base_url,
          model: preset.default_model,
          api_key_env: preset.env_var_hint || current.api_key_env,
        },
      },
    });
  };

  const handleRunHybridSearch = async (e?: FormEvent, overrideChannelId?: string) => {
    if (e) e.preventDefault();
    const effectiveChannelId =
      overrideChannelId !== undefined ? overrideChannelId : searchChannelId;
    setBusyAction("search");
    const res = await callBackendRpc<HybridSearchResponse>("hybrid_search", {
      query: searchQuery,
      top_k: 10,
      channel_id: effectiveChannelId || undefined,
    });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setSearchResult(res.data);
  };

  const openSettingsModal = (scrollToProviders = false) => {
    if (providerSettings) {
      setProviderDraft(toProviderDraft(providerSettings));
    }
    settingsDialogRef.current?.showModal();
    if (scrollToProviders) {
      window.requestAnimationFrame(() => {
        providerFieldsetRef.current?.scrollIntoView({ block: "start" });
      });
    }
  };

  const handleSaveSettings = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    if (!settings) return;
    setBusyAction("save-settings");
    const res = await callBackendRpc<{ settings: AppSettings }>("save_settings", {
      settings,
    });
    if (!res.ok) {
      setBusyAction(null);
      setErrorState(res.error);
      settingsDialogRef.current?.close();
      return;
    }
    let nextSettings = res.data.settings;
    if (providerDraft) {
      const provRes = await callBackendRpc<PublicProviderSettings>("save_provider_settings", {
        provider_settings: providerDraft,
      });
      if (!provRes.ok) {
        setBusyAction(null);
        setErrorState(provRes.error);
        settingsDialogRef.current?.close();
        return;
      }
      setProviderSettings(provRes.data);
      setProviderDraft(toProviderDraft(provRes.data));
      nextSettings = {
        ...nextSettings,
        llm_base_url: provRes.data.providers.byok.base_url || nextSettings.llm_base_url,
        llm_model: provRes.data.providers.byok.model || nextSettings.llm_model,
        llm_api_key_env: provRes.data.providers.byok.api_key_env || nextSettings.llm_api_key_env,
      };
    }
    if (proactiveSettings) {
      const pRes = await callBackendRpc<{
        proactive_settings: ProactiveSettings;
        daemon_status: DaemonRuntimeStatus;
      }>("save_proactive_settings", { proactive_settings: proactiveSettings });
      if (!pRes.ok) {
        setBusyAction(null);
        setErrorState(pRes.error);
        settingsDialogRef.current?.close();
        return;
      }
      setProactiveSettings(pRes.data.proactive_settings);
      setDaemonStatus(pRes.data.daemon_status);
    }
    setBusyAction(null);
    setSettings(nextSettings);
    setErrorState(null);
    setNoticeBanner("本地白名单、常驻守护护栏、三槽位模型与外部连接器配置已保存。");
    settingsDialogRef.current?.close();
  };

  const handleSetSessionCircle = async (sessionId: string, circle: CircleTier) => {
    setBusyAction("set-circle");
    const res = await callBackendRpc<{
      session: ChatSession;
      sessions: ChatSession[];
      proactive_items: ProactiveItem[];
      daemon_status: DaemonRuntimeStatus;
    }>("set_session_circle", { session_id: sessionId, circle });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setSessions(res.data.sessions);
    setProactiveItems(res.data.proactive_items);
    setDaemonStatus(res.data.daemon_status);
    setNoticeBanner(
      `已将「${res.data.session.title}」设为【${CIRCLE_META[circle].label}】：${CIRCLE_META[circle].hint}`,
    );
  };

  const handleRunProactivePatrol = async () => {
    setBusyAction("patrol");
    const res = await callBackendRpc<{
      report: { new_proactive_items: number; cdc_synced_messages: number };
      items: ProactiveItem[];
      daemon_status: DaemonRuntimeStatus;
    }>("run_proactive_tick", { refresh_sources: true, send_os_notification: false });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setProactiveItems(res.data.items);
    setDaemonStatus(res.data.daemon_status);
    setNoticeBanner(
      `巡检完成：增量拉取 ${res.data.report.cdc_synced_messages} 条消息，新发现 ${res.data.report.new_proactive_items} 项待关注动态。`,
    );
  };

  const handleActProactiveItem = async (
    itemId: string,
    action: "done" | "dismiss" | "snooze",
    snoozePreset?: string,
  ) => {
    setBusyAction(`act-${itemId}`);
    const res = await callBackendRpc<{
      items: ProactiveItem[];
      daemon_status: DaemonRuntimeStatus;
    }>("act_proactive_item", {
      item_id: itemId,
      action,
      snooze_preset: snoozePreset,
    });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setProactiveItems(res.data.items);
    setDaemonStatus(res.data.daemon_status);
    if (action === "snooze") {
      setNoticeBanner(
        snoozePreset === "tomorrow_morning"
          ? "已延后至明早 09:00 再次提醒。"
          : "已延后 30 分钟再次提醒。",
      );
    }
  };

  const handleMuteProactiveSession = async (sessionId: string) => {
    const target = sessions.find((s) => s.session_id === sessionId);
    if (!target) return;
    setBusyAction(`mute-${sessionId}`);
    const res = await callBackendRpc<{
      sessions: ChatSession[];
      proactive_items: ProactiveItem[];
      dismissed: number;
    }>("set_session_circle", {
      session_id: sessionId,
      circle: target.circle,
      proactive_muted: true,
    });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setSessions(res.data.sessions);
    setProactiveItems(res.data.proactive_items ?? []);
    setNoticeBanner(
      `已取消关注「${target.title}」，并清掉 ${res.data.dismissed ?? 0} 条待处理提醒。`,
    );
  };

  const handleMuteChannel = async (channelId: string) => {
    setBusyAction(`mute-channel-${channelId}`);
    const res = await callBackendRpc<{
      sessions: ChatSession[];
      proactive_items: ProactiveItem[];
      dismissed: number;
    }>("mute_channel", { channel_id: channelId });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setSessions(res.data.sessions);
    setProactiveItems(res.data.proactive_items ?? []);
    setNoticeBanner(
      `已取消关注该频道涉及的会话，并清掉 ${res.data.dismissed ?? 0} 条待处理提醒。`,
    );
  };

  const handleCreateManualReminder = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    const trimmed = reminderInput.trim();
    if (!trimmed) return;
    setBusyAction("create-reminder");
    const res = await callBackendRpc<{
      item: ProactiveItem;
      items: ProactiveItem[];
      daemon_status: DaemonRuntimeStatus;
    }>("create_manual_reminder", {
      title: trimmed,
      session_id: activeSessionId || undefined,
    });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setReminderInput("");
    setProactiveItems(res.data.items);
    setDaemonStatus(res.data.daemon_status);
    const dueLabel = res.data.item.remind_at_ts
      ? formatDateTimeShort(res.data.item.remind_at_ts)
      : "已入队";
    setNoticeBanner(`已设定定时提醒：${res.data.item.title}（触发时刻 ${dueLabel}）。`);
  };

  const handleAddSubscription = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    if (!subName.trim() || !subQuery.trim()) return;
    setBusyAction("add-sub");
    const res = await callBackendRpc<{
      subscriptions: WatchSubscription[];
      items: ProactiveItem[];
    }>("upsert_subscription", {
      name: subName.trim(),
      intent_query: subQuery.trim(),
      exclude_keywords: subExclude.trim(),
      notify_level: "p1_important",
      enabled: true,
    });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setSubName("");
    setSubQuery("");
    setSubExclude("");
    setSubscriptions(res.data.subscriptions);
    setProactiveItems(res.data.items);
    setNoticeBanner("已启用新的关注订阅雷达，并已完成白名单历史会话回扫。");
  };

  const handleToggleSubscription = async (sub: WatchSubscription) => {
    const res = await callBackendRpc<{
      subscriptions: WatchSubscription[];
      items: ProactiveItem[];
    }>("upsert_subscription", {
      sub_id: sub.sub_id,
      name: sub.name,
      intent_query: sub.intent_query,
      exclude_keywords: sub.exclude_keywords,
      scope_circles: sub.scope_circles,
      notify_level: sub.notify_level,
      enabled: !sub.enabled,
    });
    if (res.ok) {
      setSubscriptions(res.data.subscriptions);
      setProactiveItems(res.data.items);
    }
  };

  const handleDeleteSubscription = async (subId: string) => {
    const res = await callBackendRpc<{ subscriptions: WatchSubscription[] }>(
      "delete_subscription",
      { sub_id: subId },
    );
    if (res.ok) {
      setSubscriptions(res.data.subscriptions);
    }
  };

  const handleSearchMaterials = async (query: string) => {
    setMaterialQuery(query);
    const res = await callBackendRpc<{ materials: MaterialAsset[] }>("list_materials", {
      query: query.trim(),
      limit: 60,
    });
    if (res.ok) {
      setMaterials(res.data.materials);
    }
  };

  const handleAddMaterial = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    if (!newMatTitle.trim()) return;
    setBusyAction("add-material");
    const res = await callBackendRpc<{ materials: MaterialAsset[] }>("upsert_material", {
      title: newMatTitle.trim(),
      kind: newMatKind,
      file_path: newMatFilePath.trim(),
      content_or_url: newMatContent.trim(),
      tags: newMatTags.trim(),
    });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setNewMatTitle("");
    setNewMatFilePath("");
    setNewMatContent("");
    setNewMatTags("");
    setMaterials(res.data.materials);
    setNoticeBanner("随手资料已入库，后续对话提及相关需求时将自动匹配推荐。");
  };

  const handleScanMaterialDir = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    if (!scanDirInput.trim()) return;
    setBusyAction("scan-materials");
    const res = await callBackendRpc<{ indexed: number; materials: MaterialAsset[] }>(
      "scan_material_dir",
      { dir_path: scanDirInput.trim() },
    );
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setMaterials(res.data.materials);
    setNoticeBanner(`已从本地目录索引 ${res.data.indexed} 份可秒发资料。`);
  };

  const handleStageMaterialSend = async (
    asset: MaterialAsset,
    mode: "copy_text" | "clipboard_file" | "reveal_finder",
  ) => {
    setBusyAction(`stage-${asset.asset_id}`);
    const res = await callBackendRpc<{
      staged: MaterialStageResult;
      materials: MaterialAsset[];
    }>("stage_material_send", { asset_id: asset.asset_id, mode });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setMaterials(res.data.materials);
    if (mode === "copy_text" && res.data.staged.staged_text) {
      try {
        await navigator.clipboard.writeText(res.data.staged.staged_text);
      } catch (err) {
        console.error("[WeSlack] copy material text failed:", err);
      }
    }
    setNoticeBanner(res.data.staged.hint);
  };

  const handleDeleteMaterial = async (assetId: string) => {
    const res = await callBackendRpc<{ materials: MaterialAsset[] }>("delete_material", {
      asset_id: assetId,
    });
    if (res.ok) {
      setMaterials(res.data.materials);
    }
  };

  const handleAnalyzePaste = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    const trimmed = pasteText.trim();
    if (!trimmed) {
      setPasteStatus("请先粘贴需要清洗或深析的文本内容。");
      pasteTextRef.current?.focus();
      return;
    }
    setBusyAction("analyze-paste");
    setPasteStatus("正在提取结构化事实、决策、风险与待办...");
    const res = await callBackendRpc<{ entry: AnalysisEntry; entries: AnalysisEntry[] }>(
      "analyze_text",
      { chat: pasteChat.trim(), text: trimmed },
    );
    setBusyAction(null);
    if (!res.ok) {
      setPasteStatus(res.error.message);
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setEntries(res.data.entries);
    setExpandedEntryId(res.data.entry.id);
    setPasteText("");
    setPasteStatus("已生成事实台账并存入本机记录。");
  };

  const handlePasteTextareaKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
      if (e.nativeEvent.isComposing || e.keyCode === 229) {
        return;
      }
      e.preventDefault();
      pasteFormRef.current?.requestSubmit();
    }
  };

  const loadArchiveEntries = async (query: string) => {
    const res = await callBackendRpc<{ entries: AnalysisEntry[] }>("list_entries", {
      query: query.trim(),
      limit: 50,
    });
    if (res.ok) {
      setEntries(res.data.entries);
    }
  };

  const handleArchiveQueryChange = (val: string) => {
    setArchiveQuery(val);
    window.clearTimeout(archiveTimerRef.current);
    archiveTimerRef.current = window.setTimeout(() => {
      void loadArchiveEntries(val);
    }, 250);
  };

  const handleDeleteEntry = async (id: number) => {
    if (!window.confirm("确定删除这条本地台账记录吗？删除后无法恢复。")) return;
    const res = await callBackendRpc<{ deleted: boolean }>("delete_entry", { id });
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setEntries((prev) => prev.filter((item) => item.id !== id));
    if (expandedEntryId === id) {
      setExpandedEntryId(null);
    }
  };

  const handlePromoteEntryTodos = async (id: number) => {
    setBusyAction(`promote-${id}`);
    const res = await callBackendRpc<{
      promoted: number;
      session_id: string;
      todos: ActionTodo[];
      sessions: ChatSession[];
    }>("promote_entry_todos", { id });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setSessions(res.data.sessions);
    setActiveSessionId(res.data.session_id);
    setTodos(res.data.todos);
    setNoticeBanner(`已将 ${res.data.promoted} 条台账待办转入行动待办看板，可直接推送飞书或 Notion。`);
  };

  const handleTriggerCrmQuote = async (entry: AnalysisEntry) => {
    const endpoint = providerSettings?.crm_connector?.endpoint_url?.trim() ?? "";
    const dryRun = endpoint.length === 0;
    setBusyAction(`crm-quote-${entry.id}`);
    const res = await callBackendRpc<{
      receipt: CrmQuoteDeliveryReceipt;
      entries?: AnalysisEntry[];
    }>("trigger_crm_quote", { id: entry.id, dry_run: dryRun });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    if (res.data.entries) {
      setEntries(res.data.entries);
    }
    if (res.data.receipt.quote) {
      const q = res.data.receipt.quote;
      const totalStr = `${q.currency} ${Math.round(q.final_total).toLocaleString("en-US")}`;
      setNoticeBanner(
        `已触发 CRM 自动报价：单号 ${q.quote_no}（总计 ${totalStr}，基建与年服务 ${Math.round(q.infrastructure_and_service_total).toLocaleString("en-US")}${q.ad_budget_total > 0 ? ` + 全渠道广告池 ${Math.round(q.ad_budget_total).toLocaleString("en-US")}` : ""}）。`,
      );
    } else {
      setNoticeBanner(
        "已生成脱敏后的 CRM 自动报价事件载荷预览（未配置远端接口地址，可在「设置 → CRM 自动报价连接器」填入接口后执行实时落账）。",
      );
    }
  };

  const handleCopyDraft = async (draftKey: string, text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopiedDraftKey(draftKey);
      window.setTimeout(() => {
        setCopiedDraftKey((cur) => (cur === draftKey ? null : cur));
      }, 1600);
    } catch (err) {
      console.error("[WeSlack] copy draft failed:", err);
      setPasteStatus("剪贴板复制失败，请手动选中建议文本复制。");
    }
  };

  const handleRebuildVectors = async () => {
    if (!settings) return;
    setBusyAction("rebuild-vec");
    const res = await callBackendRpc<{
      rebuilt_count: number;
      embedding_dim: number;
      settings: AppSettings;
    }>("rebuild_vectors", { embedding_dim: settings.embedding_dim });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setSettings(res.data.settings);
    setErrorState(null);
    setNoticeBanner(
      `已按 ${res.data.embedding_dim} 维重建 ${res.data.rebuilt_count} 条本地检索向量。`,
    );
  };

  const handleSubmitCloudWaitlist = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    const chosenPlan =
      CLOUD_CATALOG.plans.find((p) => p.id === selectedPlanId) ?? CLOUD_CATALOG.plans[1];
    const chosenScenario =
      CLOUD_CATALOG.scenarios.find((s) => s.value === waitlistScenario)?.label ?? waitlistScenario;
    const payload = {
      plan_id: chosenPlan?.id ?? selectedPlanId,
      plan_name: chosenPlan?.name ?? selectedPlanId,
      email: waitlistEmail.trim(),
      scenario: chosenScenario,
      submitted_at: new Date().toISOString(),
    };

    try {
      const prevRaw = window.localStorage.getItem("weslack_cloud_waitlist_v1") ?? "[]";
      const prevList = JSON.parse(prevRaw) as unknown[];
      prevList.push(payload);
      window.localStorage.setItem("weslack_cloud_waitlist_v1", JSON.stringify(prevList));
    } catch {
      // Ignore storage quota restrictions in restricted webviews
    }

    const title = encodeURIComponent(`[WeSlack Cloud 预约] ${payload.plan_name}`);
    const body = encodeURIComponent(
      `意向方案：${payload.plan_name}\n业务场景：${payload.scenario}\n联系邮箱：${payload.email}\n提交时间：${payload.submitted_at}`,
    );
    const githubUrl = `${CLOUD_CATALOG.waitlist.github_issue_url}?labels=${encodeURIComponent(CLOUD_CATALOG.waitlist.issue_label)}&title=${title}&body=${body}`;

    if (CLOUD_CATALOG.waitlist.endpoint.trim()) {
      setBusyAction("cloud-waitlist");
      try {
        const resp = await fetch(CLOUD_CATALOG.waitlist.endpoint, {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify(payload),
        });
        setBusyAction(null);
        if (resp.ok) {
          setWaitlistResult({
            summary: `已登记 ${payload.plan_name} 托管席位预约，开放首批配额时将发送邮件至 ${payload.email}。`,
            githubUrl,
          });
          return;
        }
      } catch {
        setBusyAction(null);
      }
    }

    setWaitlistResult({
      summary: `已在本机记录 ${payload.plan_name} 预约意向（${payload.email}）；也可前往开源仓库直接提交公开预约登记。`,
      githubUrl,
    });
  };

  const locateClusterContext = (card: ThreadClusterCard) => {
    if (selectedClusterId === card.cluster_id && contextExpanded) {
      setContextExpanded(false);
      return;
    }
    setSelectedClusterId(card.cluster_id);
    setHighlightedMessageIds(new Set(card.message_ids));
    setContextExpanded(true);
  };

  const helpBundle = HELP_BUNDLES[helpLang];
  const filteredSettingsSessions = sessions
    .filter((s) => {
      const q = settingsSessionQuery.trim().toLowerCase();
      return !q || s.title.toLowerCase().includes(q);
    })
    .slice(0, 120);
  const showOnboarding = (!onboarded || forcedOnboardingPreview) && !loading && !errorState;
  const destination = describeDataDestination(providerSettings);
  const showContextDrawer = tab === "channels" && channelSubView === "clusters" && contextExpanded;
  const scopedMessages =
    highlightedMessageIds.size > 0
      ? messages.filter((m) => highlightedMessageIds.has(m.message_id))
      : messages;

  const activeSession = sessions.find((s) => s.session_id === activeSessionId) ?? null;
  const activeChannel = channels.find((c) => c.channel_id === activeChannelId) ?? null;
  const triageChannel = channels.find((c) => c.channel_id === TRIAGE_INBOX_CHANNEL_ID) ?? null;
  const businessChannels = channels.filter(
    (c) => c.channel_id !== TRIAGE_INBOX_CHANNEL_ID && c.kind !== "family_private",
  );
  const normalizedChannelFilter = channelFilter.trim().toLowerCase();
  const matchesChannelFilter = (ch: VirtualChannel): boolean => {
    if (!normalizedChannelFilter) return true;
    return (
      ch.display_name.toLowerCase().includes(normalizedChannelFilter) ||
      (ch.primary_domain?.toLowerCase().includes(normalizedChannelFilter) ?? false) ||
      ch.anchors.some((a) => a.anchor_value.toLowerCase().includes(normalizedChannelFilter))
    );
  };
  const customerChannels = channels.filter(
    (c) => c.kind === "customer_deal" && matchesChannelFilter(c),
  );
  const partnerChannels = channels.filter(
    (c) => c.kind === "partner_ops" && matchesChannelFilter(c),
  );
  const radarChannels = channels.filter(
    (c) => c.kind === "topic_radar" && matchesChannelFilter(c),
  );
  const familyChannels = channels.filter(
    (c) => c.kind === "family_private" && matchesChannelFilter(c),
  );
  const channelsBadgeCount =
    triageChannel && triageChannel.span_count > 0
      ? triageChannel.span_count
      : channels.filter((c) => c.channel_id !== TRIAGE_INBOX_CHANNEL_ID).length;
  const filteredProactiveItems = proactiveItems.filter((item) => {
    if (pulseFilter === "all") return true;
    if (pulseFilter === "reminders") {
      return item.kind === "scheduled_reminder" || Boolean(item.remind_at_ts);
    }
    return item.circle === pulseFilter;
  });
  const filteredMemoryProfiles = memoryProfiles.filter((item) => {
    if (memoryKindFilter !== "all" && item.kind !== memoryKindFilter) return false;
    const q = memoryQuery.trim().toLowerCase();
    if (!q) return true;
    const hay = `${item.title} ${item.subtitle} ${item.summary} ${item.manual_notes} ${item.key_facts.join(" ")} ${item.commitments.join(" ")}`.toLowerCase();
    return hay.includes(q);
  });
  const agentBadgeCount =
    agentTasks.filter((t) => t.status === "needs_confirmation" || t.status === "running" || t.status === "proposed")
      .length ||
    agentChats.filter((c) => c.status === "running").length ||
    todayEvents.length;
  const skillCategoryCounts = agentSkills.reduce<Record<string, number>>((acc, s) => {
    acc[s.category] = (acc[s.category] ?? 0) + 1;
    return acc;
  }, {});

  return (
    <div className="sidecar-shell sidecar-shell-wide">
      {showOnboarding && (
        <section className="onboarding-overlay" data-testid="onboarding" aria-label="首次使用引导">
          <div className="onboarding-card">
            <div className="onboarding-brand">
              <BrandLogoMark size={20} className="brand-logo-mark onboarding-logo" />
              <div>
                <p className="onboarding-eyebrow">首次使用 · 约 30 秒</p>
                <h2 className="onboarding-title">
                  {onboardingStep === 0 && "先确认微信在身边"}
                  {onboardingStep === 1 && "选择要替你聆听的会话"}
                  {onboardingStep === 2 && "你的工作台已经准备好了"}
                </h2>
              </div>
            </div>
            <ol className="onboarding-progress" aria-hidden="true">
              {[0, 1, 2].map((i) => (
                <li key={i} className={i <= onboardingStep ? "is-active" : ""} />
              ))}
            </ol>

            {onboardingStep === 0 && (
              <>
                <p className="onboarding-copy">
                  {sessions.length > 0
                    ? `已在这台电脑上发现 ${sessions.length} 个微信会话。所有原始聊天只留在本机，只有你勾选的会话才会被只读整理。`
                    : "还没有检测到微信会话。请先打开并登录桌面微信，然后点击「扫描本机微信」。"}
                </p>
                <div className="onboarding-actions">
                  <button
                    type="button"
                    className="btn btn-primary"
                    disabled={busyAction === "onboarding-sync"}
                    onClick={async () => {
                      setBusyAction("onboarding-sync");
                      await callBackendRpc("sync_vault_sessions", { limit: 5000 });
                      await loadBootstrap(true);
                      setBusyAction(null);
                    }}
                  >
                    {busyAction === "onboarding-sync" ? "扫描中" : "扫描本机微信"}
                  </button>
                  <button
                    type="button"
                    className="btn btn-primary"
                    onClick={beginOnboardingPick}
                    disabled={onboardingCandidates.length === 0}
                  >
                    发现我的工作群
                  </button>
                  <button type="button" className="btn btn-ghost" onClick={completeOnboarding}>
                    跳过引导
                  </button>
                </div>
              </>
            )}

            {onboardingStep === 1 && (
              <>
                <p className="onboarding-copy">
                  默认全选所有会话做只读降噪，家人私密不会出现在这里；也可以取消勾选，随时在设置里调整。
                </p>
                <ul className="onboarding-sessions">
                  {onboardingCandidates.map((s) => (
                    <li key={s.session_id}>
                      <label className="onboarding-session checkbox-label">
                        <input
                          className="checkbox-input"
                          type="checkbox"
                          checked={onboardingSelected.has(s.session_id)}
                          onChange={() => toggleOnboardingSession(s.session_id)}
                        />
                        <span className="onboarding-session-main">
                          <span className="onboarding-session-title">{s.title}</span>
                          <span className="onboarding-session-meta">
                            {s.is_group ? `群 · ${s.participant_count} 人` : "私聊"} · {s.message_count} 条
                          </span>
                        </span>
                      </label>
                    </li>
                  ))}
                </ul>
                <div className="onboarding-actions">
                  <button
                    type="button"
                    className="btn btn-primary"
                    onClick={() => void handleOnboardingActivate()}
                    disabled={onboardingBusy || onboardingSelected.size === 0}
                  >
                    {onboardingBusy
                      ? "正在整理你的频道…"
                      : `开始只读聆听（${onboardingSelected.size}）`}
                  </button>
                  <button type="button" className="btn btn-ghost" onClick={completeOnboarding}>
                    稍后再说
                  </button>
                </div>
              </>
            )}

            {onboardingStep === 2 && (
              <>
                <div className="onboarding-aha">
                  <div className="onboarding-stat">
                    <strong>{onboardingResult?.channels ?? 0}</strong>
                    <span>客户频道</span>
                  </div>
                  <div className="onboarding-stat">
                    <strong>{onboardingResult?.spans ?? 0}</strong>
                    <span>段对话已归位</span>
                  </div>
                  <div className="onboarding-stat">
                    <strong>{sessions.filter((s) => s.whitelisted).length}</strong>
                    <span>会话在聆听</span>
                  </div>
                </div>
                <p className="onboarding-copy">
                  {onboardingResult && onboardingResult.channels === 0
                    ? "后台正在全量回填会话（每轮 10 个，不阻塞操作）；进入工作台后频道和待办会边整理边出现，新消息自动归位。"
                    : "过去要翻十几个群的客户上下文，现在按客户排好了。新消息会自动归位，未建档企业会先进入待归属收件箱等你确认。"}
                </p>
                <div className="onboarding-actions">
                  <button
                    type="button"
                    className="btn btn-primary"
                    onClick={() => {
                      completeOnboarding();
                      setTab("agent");
                      setAgentSubView("inbox");
                    }}
                  >
                    进入分身工作台
                  </button>
                </div>
              </>
            )}
          </div>
        </section>
      )}
      <header className="topbar">
        <div className="topbar-row">
          <div className="brand-group">
            <BrandLogoMark size={20} className="brand-logo-mark" />
            <h1 className="brand-title">WeSlack</h1>
            <span className="snap-pill" data-testid="daemon-status-pill">
              <span className="snap-live-dot" aria-hidden="true" />
              <span>
                {daemonStatus?.running
                  ? `微信分身守护中 · 待关注 ${proactiveItems.length}`
                  : snap?.target_detected
                    ? "已贴靠微信 · 个人智能体待命"
                    : `微信个人分身待命 · 待关注 ${proactiveItems.length}`}
              </span>
            </span>
            <button
              type="button"
              className={`trust-pill ${destination.remote ? "trust-pill-remote" : ""}`}
              data-testid="data-destination"
              title={`${destination.text}（点击切换模型槽位）`}
              aria-label={`${destination.text}，点击切换模型`}
              onClick={() => openSettingsModal(true)}
            >
              <IconLock size={16} />
              <span>{destination.shortText}</span>
            </button>
          </div>

          <div className="topbar-actions">
            <button
              type="button"
              className="btn btn-compact cmd-search-btn"
              title="跨群与记忆快速检索（⌘K）"
              onClick={() => {
                setTab("memory");
                setMemorySubView("search");
                setContextExpanded(false);
                if (!searchResult) {
                  void handleRunHybridSearch();
                }
                window.setTimeout(() => {
                  searchInputRef.current?.focus();
                }, 0);
              }}
            >
              <IconSearch size={16} />
              <span>检索</span>
              <kbd className="kbd-badge">⌘K</kbd>
            </button>
            <button
              type="button"
              className="btn btn-compact"
              onClick={() => void handleRunProactivePatrol()}
              disabled={busyAction === "patrol"}
              title="立即增量巡检白名单会话、关注订阅与定时提醒"
            >
              <IconBell size={16} />
              <span>{busyAction === "patrol" ? "巡检中" : "立即巡检"}</span>
            </button>
            {tab === "channels" && channelSubView === "clusters" && (
              <button
                type="button"
                className="btn btn-compact"
                onClick={() => void handleRefreshClusters()}
                disabled={!activeSessionId || Boolean(errorState) || busyAction === "refresh"}
              >
                <IconRefresh size={16} />
                <span>{busyAction === "refresh" ? "折叠中" : "刷新聚类"}</span>
              </button>
            )}
            <button
              type="button"
              className="btn btn-compact"
              aria-label="打开本地设置"
              onClick={() => openSettingsModal(false)}
            >
              <IconSettings size={16} />
              <span>设置</span>
            </button>
            <button
              type="button"
              className="btn btn-compact"
              aria-label="打开双语自助指南"
              onClick={() => helpDialogRef.current?.showModal()}
            >
              <IconHelp size={16} />
              <span>帮助</span>
            </button>
          </div>
        </div>

        {tab === "channels" && channelSubView !== "stream" && (
          <div className="session-bar">
            <label htmlFor="session-select" className="visually-hidden">
              选择关注会话
            </label>
            <div className="select-wrap">
              <select
                id="session-select"
                className="select-control"
                value={activeSessionId}
                onChange={(e) => void handleSelectSession(e.target.value)}
              >
                <option value="">选择需要降噪的会话</option>
                {sessions.map((s) => (
                  <option key={s.session_id} value={s.session_id}>
                    {s.session_id.startsWith("beeper:")
                      ? "Beeper · "
                      : s.session_id === "paste-archive"
                        ? "深析 · "
                        : "微信 · "}
                    {s.title}（{CIRCLE_META[s.circle ?? "customer_delivery"].badge} ·{" "}
                    {s.whitelisted ? `${s.message_count} 条` : "未授权"}）
                  </option>
                ))}
              </select>
              <IconChevronDown size={16} className="select-chevron" />
            </div>
            {activeSession && (
              <div className="select-wrap circle-select-wrap">
                <label htmlFor="circle-select" className="visually-hidden">
                  切换该会话关系圈层
                </label>
                <select
                  id="circle-select"
                  className="select-control"
                  value={activeSession.circle ?? "customer_delivery"}
                  disabled={busyAction === "set-circle"}
                  onChange={(e) =>
                    void handleSetSessionCircle(
                      activeSession.session_id,
                      e.target.value as CircleTier,
                    )
                  }
                >
                  <option value="family_inner">圈层：家人与至亲（本机私密锁）</option>
                  <option value="customer_delivery">圈层：接单与客户服务</option>
                  <option value="prospect_followup">圈层：商机推进跟进</option>
                  <option value="network_nurture">圈层：好友与人脉维护</option>
                  <option value="community_radar">圈层：行业社群机会雷达</option>
                </select>
                <IconChevronDown size={16} className="select-chevron" />
              </div>
            )}
            {vaultStatus?.vault_ready && (
              <button
                type="button"
                className="btn btn-compact"
                onClick={() => void handleSyncVaultSessions()}
                disabled={busyAction === "vault-sessions"}
              >
                {busyAction === "vault-sessions" ? "读取中" : "导入本地会话"}
              </button>
            )}
            <button
              type="button"
              className="btn btn-compact"
              onClick={() => void handleSyncBeeperSessions()}
              disabled={busyAction === "beeper-sessions"}
              title="通过本机 Beeper 网关读取多渠道会话（只读）"
            >
              {busyAction === "beeper-sessions" ? "接入中" : "接入 Beeper"}
            </button>
            {activeSessionId.startsWith("beeper:") && (
              <button
                type="button"
                className="btn btn-compact"
                onClick={() => void handleSyncBeeperHistory()}
                disabled={busyAction === "beeper-history"}
              >
                {busyAction === "beeper-history" ? "同步中" : "同步该会话"}
              </button>
            )}
          </div>
        )}

        <nav className="segmented-nav" role="tablist" aria-label="个人分身三层主视图">
          <button
            type="button"
            role="tab"
            className="tab-btn"
            aria-selected={tab === "agent"}
            data-testid="tab-agent"
            onClick={() => {
              setTab("agent");
              setContextExpanded(false);
            }}
          >
            <span>分身</span>
            <span className="count-pill">{agentBadgeCount}</span>
            <span className="tab-kbd" aria-hidden="true">⌘1</span>
          </button>
          <button
            type="button"
            role="tab"
            className="tab-btn"
            aria-selected={tab === "channels"}
            data-testid="tab-channels"
            onClick={() => {
              setTab("channels");
              setContextExpanded(false);
            }}
          >
            <span>#频道</span>
            <span className="count-pill">{channelsBadgeCount}</span>
            <span className="tab-kbd" aria-hidden="true">⌘2</span>
          </button>
          <button
            type="button"
            role="tab"
            className="tab-btn"
            aria-selected={tab === "memory"}
            data-testid="tab-memory"
            onClick={() => {
              setTab("memory");
              setContextExpanded(false);
            }}
          >
            <span>记忆与资料</span>
            <span className="count-pill">{memoryProfiles.length}</span>
            <span className="tab-kbd" aria-hidden="true">⌘3</span>
          </button>
        </nav>
      </header>

      {daemonStatus?.last_sync_error && !errorState && (
        <section className="status-banner" aria-live="polite">
          <div className="card-header">
            <span className="body-copy">数据源同步提示：{daemonStatus.last_sync_error}</span>
          </div>
        </section>
      )}

      {noticeBanner && !errorState && (
        <section className="status-banner status-banner-success" aria-live="polite">
          <div className="card-header">
            <span className="body-copy">{noticeBanner}</span>
            <button
              type="button"
              className="btn btn-compact"
              onClick={() => setNoticeBanner(null)}
            >
              收起提示
            </button>
          </div>
        </section>
      )}

      {lastReceipt && !errorState && (
        <section className="status-banner status-banner-success" aria-live="polite">
          <div className="card-header">
            <span className="card-title">
              已生成 {lastReceipt.target} 推送载荷（HTTP {lastReceipt.status_code}）
            </span>
            <button
              type="button"
              className="btn btn-compact"
              onClick={() => setLastReceipt(null)}
            >
              关闭回执
            </button>
          </div>
          <p className="muted-copy">
            模式：{lastReceipt.mode === "template_preview" ? "本地字段映射核验（未配置远端地址）" : "实时 Webhook 落库"} / 时间：{lastReceipt.delivered_at}
          </p>
        </section>
      )}

      {loading ? (
        <section className="surface-card" aria-busy="true" data-testid="state-loading">
          <h2 className="card-title">正在读取本地只读消息索引</h2>
          <p className="body-copy">
            正在加载已授权工作群过去 24 小时的话题聚类卡片与待跟进事项。
          </p>
          <div className="skeleton-stack" aria-hidden="true">
            <div className="skeleton-bar skeleton-bar-lg" />
            <div className="skeleton-bar" />
            <div className="skeleton-bar skeleton-bar-sm" />
          </div>
        </section>
      ) : errorState ? (
        <section className="status-banner status-banner-error" role="alert" data-testid="state-error">
          <div className="banner-title-row">
            <IconAlert size={16} />
            <span>异常自愈提示（{errorState.error_code}）</span>
          </div>
          <p className="body-copy">{errorState.message}</p>
          <p className="muted-copy">{errorState.hint}</p>
          <div className="topbar-row">
            {errorState.error_code === "ERR_SESSION_NOT_WHITELISTED" && activeSessionId && (
              <button
                type="button"
                className="btn btn-primary btn-compact"
                onClick={() => void handleAuthorizeSelectedSession()}
              >
                授权加入监听白名单
              </button>
            )}
            {errorState.error_code === "ERR_EMBEDDING_DIM_MISMATCH" && (
              <button
                type="button"
                className="btn btn-primary btn-compact"
                onClick={() => void handleRebuildVectors()}
              >
                按该维度重建向量索引
              </button>
            )}
            <button
              type="button"
              className="btn btn-compact"
              onClick={() => openSettingsModal(false)}
            >
              打开设置核查
            </button>
          </div>
        </section>
      ) : !activeSessionId && tab === "channels" && channelSubView !== "stream" ? (
        <section className="surface-card" data-testid="state-empty">
          <h2 className="card-title">尚未选择监听中的工作群</h2>
          <p className="body-copy">
            请在上方会话框选择一个已授权白名单工作群，即可浏览过去 24 小时自动折叠的话题聚类摘要。
          </p>
          <div className="topbar-row">
            {sessions.some((s) => s.whitelisted) ? (
              <button
                type="button"
                className="btn btn-primary"
                onClick={() => {
                  const first = sessions.find((s) => s.whitelisted);
                  if (first) void handleSelectSession(first.session_id);
                }}
              >
                打开首个白名单工作群
              </button>
            ) : (
              <button
                type="button"
                className="btn btn-primary"
                onClick={() => void loadBootstrap(true)}
              >
                载入示例工作群消息
              </button>
            )}
          </div>
        </section>
      ) : (
        <main className={showContextDrawer ? "workspace-split" : "workspace-single"}>
          <div className="primary-column">
            {tab === "agent" && (
              <div className="subview-bar">
                <div className="pill-filter-bar" role="group" aria-label="分身主控台子视图">
                  <button
                    type="button"
                    className="pill-filter-btn"
                    data-testid="subtab-agent-inbox"
                    aria-pressed={agentSubView === "inbox"}
                    onClick={() => setAgentSubView("inbox")}
                  >
                    待拍板与动态（{agentTasks.length} 任务 · {todayEvents.length} 今日）
                  </button>
                  <button
                    type="button"
                    className="pill-filter-btn"
                    data-testid="subtab-agent-chat"
                    aria-pressed={agentSubView === "chat"}
                    onClick={() => setAgentSubView("chat")}
                  >
                    直接对话（{agentChats.length}）
                  </button>
                </div>
                <span className="muted-copy">
                  本机已挂载 {agentSkills.length} 项技能 · 严守不写微信红线，2 秒剪贴板回传
                </span>
              </div>
            )}

            {tab === "agent" && agentSubView === "inbox" && (
              <>
                <section className="surface-card" data-testid="agent-quick-command">
                  <div className="card-header">
                    <h2 className="card-title">吩咐你的微信分身</h2>
                    <div className="topbar-row">
                      <button
                        type="button"
                        className="btn btn-compact"
                        data-testid="generate-personal-brief-btn"
                        disabled={busyAction === "personal-brief"}
                        onClick={() => void handleGeneratePersonalBrief()}
                      >
                        <IconRefresh size={16} />
                        <span>
                          {busyAction === "personal-brief" ? "生成中" : "生成今日分身简报"}
                        </span>
                      </button>
                    </div>
                  </div>
                  <p className="muted-copy">
                    自动带上主理人风格设定、相关人物与事项长期记忆、微信原话附件及匹配本机技能
                  </p>
                  <form className="search-bar" onSubmit={(e) => void handleQuickCommandSubmit(e)}>
                    <div className="search-input-wrap">
                      <label htmlFor="quick-agent-cmd" className="visually-hidden">
                        向分身交代任务
                      </label>
                      <input
                        id="quick-agent-cmd"
                        type="text"
                        className="text-input"
                        placeholder="例如：帮我核对微信里刚发来的合同条款 / 整理今天待回复的客户报价并拟好人话回复"
                        value={quickCommand}
                        onChange={(e) => setQuickCommand(e.target.value)}
                      />
                    </div>
                    <button
                      type="submit"
                      className="btn btn-primary"
                      disabled={busyAction === "quick-command" || !quickCommand.trim()}
                    >
                      <IconSendExternal size={16} />
                      <span>{busyAction === "quick-command" ? "派发中" : "交给分身"}</span>
                    </button>
                  </form>
                  <details className="entry-details" data-testid="agent-persona-panel">
                    <summary className="entry-summary">
                      <div className="skill-chip-strip">
                        <span className="field-label">分身主理人设定与回复风格</span>
                        <span className="tag-badge tag-accent">
                          {agentPersona.owner_name || "我"} · {agentPersona.role_title || "主理人"}
                        </span>
                      </div>
                    </summary>
                    <form
                      className="form-stack entry-body"
                      onSubmit={(e) => void handleSavePersona(e)}
                    >
                      <div className="inline-form-grid">
                        <div className="field-group">
                          <label htmlFor="persona-owner-name" className="field-label">
                            主理人称呼
                          </label>
                          <input
                            id="persona-owner-name"
                            type="text"
                            className="text-input"
                            value={agentPersona.owner_name}
                            onChange={(e) =>
                              setAgentPersona({ ...agentPersona, owner_name: e.target.value })
                            }
                          />
                        </div>
                        <div className="field-group">
                          <label htmlFor="persona-role-title" className="field-label">
                            身份角色
                          </label>
                          <input
                            id="persona-role-title"
                            type="text"
                            className="text-input"
                            value={agentPersona.role_title}
                            onChange={(e) =>
                              setAgentPersona({ ...agentPersona, role_title: e.target.value })
                            }
                          />
                        </div>
                      </div>
                      <div className="field-group">
                        <label htmlFor="persona-reply-style" className="field-label">
                          微信回复语气偏好（分身拟稿自动遵循）
                        </label>
                        <input
                          id="persona-reply-style"
                          type="text"
                          className="text-input"
                          value={agentPersona.reply_style}
                          onChange={(e) =>
                            setAgentPersona({ ...agentPersona, reply_style: e.target.value })
                          }
                        />
                      </div>
                      <div className="field-group">
                        <label htmlFor="persona-taboo-redlines" className="field-label">
                          不可越界红线（必停在人工确认步）
                        </label>
                        <input
                          id="persona-taboo-redlines"
                          type="text"
                          className="text-input"
                          value={agentPersona.taboo_redlines}
                          onChange={(e) =>
                            setAgentPersona({ ...agentPersona, taboo_redlines: e.target.value })
                          }
                        />
                      </div>
                      <div className="topbar-row">
                        <button
                          type="submit"
                          className="btn btn-primary btn-compact"
                          disabled={busyAction === "save-persona"}
                        >
                          {busyAction === "save-persona" ? "保存中" : "保存分身设定"}
                        </button>
                      </div>
                    </form>
                  </details>
                  {personalBrief && (
                    <div className="brief-card" data-testid="personal-brief-card">
                      <div className="card-header">
                        <span className="field-label">{personalBrief.headline}</span>
                        <div className="handoff-actions">
                          <button
                            type="button"
                            className="btn btn-compact"
                            onClick={() =>
                              void handleStageAgentHandoff(
                                "copy_reply",
                                personalBrief.markdown_digest,
                                undefined,
                                false,
                              )
                            }
                          >
                            <IconCopy size={16} />
                            <span>复制简报</span>
                          </button>
                          <button
                            type="button"
                            className="btn btn-compact"
                            disabled={busyAction === "brief-push-feishu"}
                            onClick={() => void handlePushPersonalBrief("feishu")}
                          >
                            推飞书
                          </button>
                          <button
                            type="button"
                            className="btn btn-compact"
                            disabled={busyAction === "brief-push-wecom"}
                            onClick={() => void handlePushPersonalBrief("wecom")}
                          >
                            推企微
                          </button>
                          <button
                            type="button"
                            className="btn btn-compact"
                            disabled={busyAction === "brief-push-dingtalk"}
                            onClick={() => void handlePushPersonalBrief("dingtalk")}
                          >
                            推钉钉
                          </button>
                        </div>
                      </div>
                      <pre className="raw-pre">{personalBrief.markdown_digest}</pre>
                    </div>
                  )}
                  {agentSkills.length > 0 && (
                    <details className="entry-details">
                      <summary className="entry-summary">
                        <div className="skill-chip-strip">
                          <span className="field-label">本机技能生态</span>
                          {Object.entries(skillCategoryCounts).map(([cat, count]) => (
                            <span key={cat} className="tag-badge tag-accent">
                              {cat} · {count}
                            </span>
                          ))}
                        </div>
                      </summary>
                      <div className="entry-body">
                        <div className="skill-chip-strip">
                          {agentSkills.slice(0, 24).map((skill) => (
                            <span
                              key={skill.skill_id}
                              className="tag-badge"
                              title={skill.description}
                            >
                              {skill.name}（{skill.category}）
                            </span>
                          ))}
                        </div>
                      </div>
                    </details>
                  )}
                </section>

                <section className="surface-card" data-testid="today-workspace">
                <div className="card-header">
                  <h2 className="card-title">今日需要关注</h2>
                  <span className="muted-copy">
                    过去 24 小时内生成的 P0/P1 事件，按优先级排序
                  </span>
                </div>
                {todayEvents.length === 0 ? (
                  <div className="empty-state">
                    <p className="body-copy">暂无需要关注的事件。新消息会在后台自动扫描并生成提醒。</p>
                    <button
                      type="button"
                      className="btn btn-primary"
                      onClick={() => {
                        void callBackendRpc("events_scan", {});
                        void loadBootstrap(false);
                      }}
                    >
                      立即扫描
                    </button>
                  </div>
                ) : (
                  <div className="event-list">
                    {todayEvents.map((event) => (
                      <article key={event.item_id} className={`event-card event-priority-${event.priority}`}>
                        <div className="event-card-header">
                          <span className={`event-badge event-badge-${event.priority}`}>
                            {event.priority === "p0_urgent" ? "紧急" : "重要"}
                          </span>
                          <span className="event-session">{event.session_title}</span>
                          <span className="event-time">
                            {new Date(event.created_at_ts * 1000).toLocaleTimeString("zh-CN", {
                              hour: "2-digit",
                              minute: "2-digit",
                            })}
                          </span>
                        </div>
                        <h3 className="event-title">{event.title}</h3>
                        <p className="event-summary">{event.summary.slice(0, 200)}</p>
                        {event.suggested_reply && (
                          <div className="event-action">
                            <span className="event-action-label">建议：</span>
                            <span className="event-action-text">{event.suggested_reply}</span>
                          </div>
                        )}
                        <div className="event-actions">
                          <button
                            type="button"
                            className="btn btn-compact"
                            onClick={() => {
                              setActiveSessionId(event.session_id);
                              setTab("channels");
                              setChannelSubView("stream");
                            }}
                          >
                            查看来源
                          </button>
                          <button
                            type="button"
                            className="btn btn-compact"
                            onClick={() => void handleActProactiveItem(event.item_id, "done")}
                          >
                            已处理
                          </button>
                        </div>
                      </article>
                    ))}
                  </div>
                )}
                </section>
              </>
            )}
            {tab === "agent" && agentSubView === "chat" && (
              <section className="agent-workspace-grid" data-testid="agent-workspace">
                <aside className="agent-chat-rail surface-card" aria-label="本机智能体会话">
                  <div className="card-header">
                    <span className="field-label">本机智能体对话</span>
                    <button
                      type="button"
                      className="btn btn-compact"
                      disabled={busyAction === "agent-chat-create"}
                      onClick={() => void handleCreateAgentChat(activeSessionId, activeChannelId)}
                    >
                      <IconPlus size={16} />
                      <span>新建</span>
                    </button>
                  </div>
                  <div className="select-wrap">
                    <label htmlFor="agent-rail-session" className="visually-hidden">
                      选择对话关联的微信会话
                    </label>
                    <select
                      id="agent-rail-session"
                      className="select-control"
                      value={activeSessionId}
                      onChange={(e) => void handleSelectSession(e.target.value)}
                    >
                      <option value="">不带会话的通用对话</option>
                      {sessions
                        .filter((s) => s.whitelisted && !s.blacklisted)
                        .map((s) => (
                          <option key={`agent-rail-${s.session_id}`} value={s.session_id}>
                            {s.title}
                          </option>
                        ))}
                    </select>
                    <IconChevronDown size={16} className="select-chevron" />
                  </div>
                  {agentChats.length === 0 ? (
                    <p className="muted-copy">
                      还没有对话。选一个微信会话后点「新建」，把群里的合同、报价与语音上下文直接交给本机智能体。
                    </p>
                  ) : (
                    <div className="agent-chat-list">
                      {agentChats.map((chat) => (
                        <button
                          key={chat.chat_id}
                          type="button"
                          className="agent-chat-item"
                          aria-current={chat.chat_id === activeChatId}
                          onClick={() => void handleSelectAgentChat(chat.chat_id)}
                        >
                          <span className="agent-chat-item-title">{chat.title}</span>
                          <span className="muted-copy">
                            {chat.last_preview || chat.session_title || "尚未开始"}
                          </span>
                          <span className="agent-chat-item-meta">
                            <span className={`agent-status agent-status-${chat.status}`}>
                              {chat.status === "running" ? "执行中" : `${chat.turn_count} 轮`}
                            </span>
                            <span className="mono muted-copy">
                              {formatDateTimeShort(chat.updated_ts)}
                            </span>
                          </span>
                        </button>
                      ))}
                    </div>
                  )}
                </aside>

                <div className="primary-column">
                  {!activeChatId ? (
                    <section className="surface-card" data-testid="agent-empty">
                      <div className="card-header">
                        <h2 className="card-title">把微信里的真实事情，直接交给本机智能体办</h2>
                        <span className="muted-copy">
                          只读读取白名单会话，批准前不对外发送、不代你签字
                        </span>
                      </div>
                      <p className="body-copy">
                        选一个会话后新建对话，智能体会带上最近的群聊原文与文件本体（如框架合同
                        docx），在本机读文件、列差异、起草答复；涉及签约与付款只做到最后一屏等你确认。
                      </p>
                      <div className="topbar-row">
                        <div className="select-wrap">
                          <label htmlFor="agent-new-session" className="visually-hidden">
                            选择要带入的微信会话
                          </label>
                          <select
                            id="agent-new-session"
                            className="select-control"
                            value={activeSessionId}
                            onChange={(e) => void handleSelectSession(e.target.value)}
                          >
                            <option value="">通用对话（不带微信上下文）</option>
                            {sessions
                              .filter((s) => s.whitelisted && !s.blacklisted)
                              .map((s) => (
                                <option key={`agent-new-${s.session_id}`} value={s.session_id}>
                                  {s.title}（{s.message_count} 条）
                                </option>
                              ))}
                          </select>
                          <IconChevronDown size={16} className="select-chevron" />
                        </div>
                        <button
                          type="button"
                          className="btn btn-primary"
                          disabled={busyAction === "agent-chat-create"}
                          onClick={() => void handleCreateAgentChat(activeSessionId, activeChannelId)}
                        >
                          {busyAction === "agent-chat-create" ? "创建中" : "与本机智能体开始"}
                        </button>
                      </div>
                    </section>
                  ) : (
                    <section className="surface-card agent-chat-surface" data-testid="agent-chat-surface">
                      <div className="card-header">
                        <div className="topbar-row">
                          <h2 className="card-title channel-title-inline">
                            <IconHash size={16} />
                            <span>
                              {agentChats.find((c) => c.chat_id === activeChatId)?.title ?? "智能体对话"}
                            </span>
                          </h2>
                          <span className="tag-badge">
                            {agentChats.find((c) => c.chat_id === activeChatId)?.session_title ||
                              "通用对话"}
                          </span>
                        </div>
                        <div className="topbar-row">
                          <label className="field-label" htmlFor="agent-chat-executor">
                            执行器
                          </label>
                          <select
                            id="agent-chat-executor"
                            className="select-control"
                            value={agentChoice}
                            onChange={(e) => setAgentChoice(e.target.value)}
                          >
                            {agentExecutors.map((executor) => (
                              <option
                                key={executor.id}
                                value={executor.id}
                                disabled={!executor.available}
                              >
                                {executor.label}
                                {executor.available ? "" : "（未安装）"}
                              </option>
                            ))}
                          </select>
                        </div>
                      </div>

                      {agentContext.length > 0 && (
                        <div className="agent-context-strip" aria-label="本轮随对话携带的微信上下文与长期记忆">
                          {agentContext.map((ref, idx) => (
                            <span
                              key={`ctx-${idx}-${ref.label}`}
                              className={`tag-badge ${
                                ref.kind === "memory" || ref.path ? "tag-accent" : "tag-warning"
                              }`}
                              title={ref.detail}
                            >
                              {ref.kind === "memory"
                                ? "长期记忆"
                                : ref.kind === "workspace"
                                  ? "工作区"
                                  : ref.kind === "attachment"
                                    ? "文件"
                                    : "会话"}
                              ：{ref.label}
                            </span>
                          ))}
                          {activeSessionId && (
                            <button
                              type="button"
                              className="btn btn-compact"
                              disabled={busyAction === "voice-session"}
                              onClick={() =>
                                void handleTranscribeSessionVoices(
                                  agentChats.find((c) => c.chat_id === activeChatId)?.session_id ||
                                    activeSessionId,
                                )
                              }
                            >
                              {busyAction === "voice-session" ? "转写中" : "离线转写本会话语音"}
                            </button>
                          )}
                        </div>
                      )}

                      {agentAlwaysAllowed.length > 0 && (
                        <div className="agent-permission-summary" data-testid="permission-always-summary">
                          <span className="muted-copy">
                            本会话已自动放行：{agentAlwaysAllowed.join("、")}
                          </span>
                          <button
                            type="button"
                            className="btn btn-compact"
                            disabled={busyAction === "agent-permission-clear"}
                            onClick={() => void handleClearAgentAlwaysAllowed()}
                          >
                            撤销自动放行
                          </button>
                        </div>
                      )}

                      <div className="agent-turn-list" aria-live="polite">
                        {agentTurns.length === 0 ? (
                          <p className="muted-copy">
                            直接说你要办的事，例如「把这份框架合同审一遍，重点看结算与违约」。
                          </p>
                        ) : (
                          agentTurns.map((turn) => (
                            <article
                              key={turn.turn_id}
                              className={`agent-turn agent-turn-${turn.role}`}
                              data-testid={`agent-turn-${turn.role}`}
                            >
                              <div className="agent-turn-head">
                                <span className="field-label">
                                  {turn.role === "user" ? "你" : turn.agent_id || "本机智能体"}
                                </span>
                                <span className="mono muted-copy">
                                  {formatClock(turn.created_ts)}
                                </span>
                                {turn.role === "agent" && (
                                  <span className={`agent-status agent-status-${turn.status}`}>
                                    {{
                                      running: "执行中",
                                      done: "已完成",
                                      needs_permission: "待授权",
                                      needs_confirmation: "待你确认",
                                      failed: "未完成",
                                    }[turn.status] ?? turn.status}
                                  </span>
                                )}
                              </div>
                              {turn.context_refs.filter((r) => r.kind === "attachment").length >
                                0 && (
                                <div className="agent-turn-refs">
                                  {turn.context_refs
                                    .filter((r) => r.kind === "attachment")
                                    .map((ref, idx) => (
                                      <span
                                        key={`${turn.turn_id}-ref-${idx}`}
                                        className={`tag-badge ${ref.path ? "tag-accent" : "tag-warning"}`}
                                        title={ref.detail}
                                      >
                                        {ref.label}
                                        {ref.path ? "" : "（未找到本机文件）"}
                                      </span>
                                    ))}
                                </div>
                              )}
                              {turn.content ? (
                                <p className="agent-turn-body">{turn.content}</p>
                              ) : (
                                <p className="muted-copy">
                                  {turn.status === "running"
                                    ? "正在本机执行，读文件与产出会写在工作目录…"
                                    : "（无内容）"}
                                </p>
                              )}
                              {turn.role === "agent" &&
                                turn.status === "done" &&
                                extractSuggestedReply(turn.content) && (
                                  <div className="handoff-bar" data-testid="turn-handoff-bar">
                                    <span className="field-label">2 秒回传微信（零自动代发）</span>
                                    <p className="handoff-reply-preview">
                                      {extractSuggestedReply(turn.content)}
                                    </p>
                                    <div className="handoff-actions">
                                      <button
                                        type="button"
                                        className="btn btn-primary btn-compact"
                                        onClick={() =>
                                          void handleStageAgentHandoff(
                                            "copy_reply",
                                            extractSuggestedReply(turn.content) ?? "",
                                            undefined,
                                            true,
                                          )
                                        }
                                      >
                                        <IconCopy size={16} />
                                        <span>复制回复并切回微信</span>
                                      </button>
                                      <button
                                        type="button"
                                        className="btn btn-compact"
                                        onClick={() =>
                                          void handleStageAgentHandoff(
                                            "copy_reply",
                                            extractSuggestedReply(turn.content) ?? "",
                                            undefined,
                                            false,
                                          )
                                        }
                                      >
                                        仅复制建议回复
                                      </button>
                                    </div>
                                  </div>
                                )}
                              {turn.status === "needs_permission" && (
                                <div className="agent-permission-bar">
                                  <span className="muted-copy">
                                    智能体要执行一步需要你确认的操作，放行后继续。
                                  </span>
                                  <button
                                    type="button"
                                    className="btn btn-primary btn-compact"
                                    data-testid="permission-once"
                                    disabled={busyAction === "agent-permission"}
                                    onClick={() => void handleRespondAgentPermission("once")}
                                  >
                                    允许这一步
                                  </button>
                                  <button
                                    type="button"
                                    className="btn btn-compact"
                                    data-testid="permission-always"
                                    disabled={busyAction === "agent-permission"}
                                    onClick={() => void handleRespondAgentPermission("always")}
                                  >
                                    本会话总是允许
                                  </button>
                                  <button
                                    type="button"
                                    className="btn btn-compact"
                                    data-testid="permission-reject"
                                    disabled={busyAction === "agent-permission"}
                                    onClick={() => void handleRespondAgentPermission("reject")}
                                  >
                                    拒绝
                                  </button>
                                </div>
                              )}
                            </article>
                          ))
                        )}
                      </div>

                      <form className="form-stack" onSubmit={(e) => void handleSendAgentMessage(e)}>
                        <div className="field-group">
                          <label htmlFor="agent-draft" className="visually-hidden">
                            对智能体说的话
                          </label>
                          <textarea
                            id="agent-draft"
                            className="textarea-input"
                            placeholder="例如：这是媒体汇CLUB老陈发来的框架合同，请逐条审计结算方式、违约责任和独家条款，列出对我方不利的地方，并给一版修改意见。"
                            value={agentDraft}
                            onChange={(e) => setAgentDraft(e.target.value)}
                            onKeyDown={(e: KeyboardEvent<HTMLTextAreaElement>) => {
                              if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
                                e.preventDefault();
                                e.currentTarget.form?.requestSubmit();
                              }
                            }}
                          />
                        </div>
                        <div className="card-footer">
                          <button
                            type="submit"
                            className="btn btn-primary"
                            disabled={
                              busyAction === "agent-send" ||
                              !agentDraft.trim() ||
                              agentTurns.some((t) => t.role === "agent" && t.status === "running")
                            }
                          >
                            <IconSendExternal size={16} />
                            <span>
                              {agentTurns.some((t) => t.role === "agent" && t.status === "running")
                                ? "执行中"
                                : "交给本机智能体"}
                            </span>
                          </button>
                          <span className="muted-copy">
                            会话内容与文件只在本机读取；签署、付款、对外发送前会停下来等你确认。
                          </span>
                        </div>
                      </form>
                    </section>
                  )}
                </div>
              </section>
            )}
            {tab === "channels" && (
              <div className="subview-bar">
                <div className="pill-filter-bar" role="group" aria-label="频道与脉络子视图">
                  <button
                    type="button"
                    className="pill-filter-btn"
                    data-testid="subtab-channels-stream"
                    aria-pressed={channelSubView === "stream"}
                    onClick={() => {
                      setChannelSubView("stream");
                      setContextExpanded(false);
                    }}
                  >
                    对话脉络（{channels.length}）
                  </button>
                  <button
                    type="button"
                    className="pill-filter-btn"
                    data-testid="subtab-channels-todos"
                    aria-pressed={channelSubView === "todos"}
                    onClick={() => {
                      setChannelSubView("todos");
                      setContextExpanded(false);
                    }}
                  >
                    行动待办（{todos.filter((t) => !t.completed).length}）
                  </button>
                  <button
                    type="button"
                    className="pill-filter-btn"
                    data-testid="subtab-channels-clusters"
                    aria-pressed={channelSubView === "clusters"}
                    onClick={() => setChannelSubView("clusters")}
                  >
                    话题折叠（{clusters.length}）
                  </button>
                </div>
                <span className="muted-copy">
                  支持合并转发深层展开与微信语音本机离线转写
                </span>
              </div>
            )}
            {tab === "channels" && channelSubView === "stream" && (
              <section className="channel-workspace-grid" data-testid="channels-workspace">
                <div className="channel-mobile-bar surface-card">
                  <div className="card-header">
                    <span className="field-label">虚拟话题频道</span>
                    <div className="topbar-row">
                      {triageChannel && (
                        <button
                          type="button"
                          className={`btn btn-compact ${activeChannelId === TRIAGE_INBOX_CHANNEL_ID ? "btn-primary" : ""}`}
                          onClick={() => void handleSelectChannel(TRIAGE_INBOX_CHANNEL_ID)}
                        >
                          <span>#待归属</span>
                          <span className="count-pill">{triageChannel.span_count}</span>
                        </button>
                      )}
                      <button
                        type="button"
                        className="btn btn-compact"
                        disabled={busyAction === "rebuild-channels"}
                        onClick={() => void handleRebuildChannels()}
                      >
                        <IconRefresh size={16} />
                        <span>{busyAction === "rebuild-channels" ? "重算中" : "重算"}</span>
                      </button>
                      <button
                        type="button"
                        className="btn btn-compact"
                        disabled={
                          !activeChannelId || busyAction === `mute-channel-${activeChannelId}`
                        }
                        onClick={() => void handleMuteChannel(activeChannelId)}
                      >
                        不再关注此频道
                      </button>
                    </div>
                  </div>
                  <div className="select-wrap">
                    <label htmlFor="mobile-channel-select" className="visually-hidden">
                      切换虚拟频道
                    </label>
                    <select
                      id="mobile-channel-select"
                      className="select-control"
                      value={activeChannelId}
                      onChange={(e) => void handleSelectChannel(e.target.value)}
                    >
                      {channels.map((ch) => (
                        <option key={ch.channel_id} value={ch.channel_id}>
                          #{ch.display_name}（{ch.span_count} 段）
                        </option>
                      ))}
                    </select>
                    <IconChevronDown size={16} className="select-chevron" />
                  </div>
                  <details className="raw-details">
                    <summary className="raw-summary">
                      原始微信会话与新建频道（{sessions.length}）
                    </summary>
                    <div className="form-stack">
                      <form
                        className="form-stack"
                        onSubmit={(e) => void handleCreateChannel(e)}
                      >
                        <input
                          type="text"
                          className="text-input"
                          placeholder="新建客户或项目频道名，如 枣阳军创"
                          value={newChannelName}
                          onChange={(e) => setNewChannelName(e.target.value)}
                        />
                        <div className="topbar-row">
                          <input
                            type="text"
                            className="text-input"
                            placeholder="可选企业域名，如 zyjcxs.com"
                            value={newChannelDomain}
                            onChange={(e) => setNewChannelDomain(e.target.value)}
                          />
                          <button
                            type="submit"
                            className="btn btn-primary btn-compact"
                            disabled={busyAction === "create-channel"}
                          >
                            新建频道
                          </button>
                        </div>
                      </form>
                      <div className="select-wrap">
                        <label htmlFor="mobile-raw-session-select" className="visually-hidden">
                          跳转到单会话聚类视图
                        </label>
                        <select
                          id="mobile-raw-session-select"
                          className="select-control"
                          value={activeSessionId}
                          onChange={(e) => {
                            void handleSelectSession(e.target.value);
                            if (e.target.value) {
                              setTab("channels");
                              setChannelSubView("clusters");
                            }
                          }}
                        >
                          <option value="">切换到单会话聚类视图...</option>
                          {sessions.map((s) => (
                            <option key={`m-raw-${s.session_id}`} value={s.session_id}>
                              {s.title}（{s.whitelisted ? `${s.message_count} 条` : "未授权"}）
                            </option>
                          ))}
                        </select>
                        <IconChevronDown size={16} className="select-chevron" />
                      </div>
                    </div>
                  </details>
                </div>

                <aside className="channel-rail-desktop surface-card" aria-label="虚拟话题频道目录">
                  <div className="card-header">
                    <span className="field-label">跨会话话题频道</span>
                    <button
                      type="button"
                      className="btn btn-compact"
                      onClick={() => setShowCreateChannel((prev) => !prev)}
                    >
                      {showCreateChannel ? (
                        <span>收起</span>
                      ) : (
                        <>
                          <IconPlus size={16} />
                          <span>新建</span>
                        </>
                      )}
                    </button>
                  </div>

                  <div>
                    <label htmlFor="channel-quick-filter" className="visually-hidden">
                      筛选话题频道
                    </label>
                    <input
                      id="channel-quick-filter"
                      type="search"
                      className="text-input channel-filter-input"
                      placeholder="筛选 #频道、域名或联系人..."
                      value={channelFilter}
                      onChange={(e) => setChannelFilter(e.target.value)}
                    />
                  </div>

                  {showCreateChannel && (
                    <form
                      className="form-stack"
                      onSubmit={(e) => void handleCreateChannel(e)}
                    >
                      <label htmlFor="new-channel-name" className="visually-hidden">
                        新频道名称
                      </label>
                      <input
                        id="new-channel-name"
                        type="text"
                        required
                        className="text-input"
                        placeholder="客户/项目频道名，如 枣阳军创"
                        value={newChannelName}
                        onChange={(e) => setNewChannelName(e.target.value)}
                      />
                      <label htmlFor="new-channel-domain" className="visually-hidden">
                        企业主域名（可选）
                      </label>
                      <input
                        id="new-channel-domain"
                        type="text"
                        className="text-input"
                        placeholder="主域名（可选），如 zyjcxs.com"
                        value={newChannelDomain}
                        onChange={(e) => setNewChannelDomain(e.target.value)}
                      />
                      <button
                        type="submit"
                        className="btn btn-primary btn-compact"
                        disabled={busyAction === "create-channel"}
                      >
                        {busyAction === "create-channel" ? "建档回扫中" : "建档并自动回扫"}
                      </button>
                    </form>
                  )}

                  {triageChannel && (
                    <div className="channel-rail-group">
                      <span className="channel-rail-heading">新线索分诊</span>
                      <button
                        type="button"
                        data-testid="channel-nav-triage"
                        className={`channel-nav-item ${
                          activeChannelId === TRIAGE_INBOX_CHANNEL_ID
                            ? "channel-nav-item-active"
                            : triageChannel.span_count > 0
                              ? "channel-nav-triage"
                              : ""
                        }`}
                        onClick={() => void handleSelectChannel(TRIAGE_INBOX_CHANNEL_ID)}
                      >
                        <span className="channel-nav-label">
                          <IconHash size={16} />
                          <span>{triageChannel.display_name}</span>
                        </span>
                        <span className="count-pill">{triageChannel.span_count}</span>
                      </button>
                    </div>
                  )}

                  {customerChannels.length > 0 && (
                    <div className="channel-rail-group">
                      <span className="channel-rail-heading">客户与商机</span>
                      {customerChannels.map((ch) => (
                        <button
                          key={ch.channel_id}
                          type="button"
                          data-testid={`channel-nav-${ch.channel_id}`}
                          className={`channel-nav-item ${
                            activeChannelId === ch.channel_id ? "channel-nav-item-active" : ""
                          }`}
                          onClick={() => void handleSelectChannel(ch.channel_id)}
                        >
                          <span className="channel-nav-label">
                            <IconHash size={16} />
                            <span>{ch.display_name}</span>
                          </span>
                          <span className="count-pill">{ch.span_count}</span>
                        </button>
                      ))}
                    </div>
                  )}

                  {partnerChannels.length > 0 && (
                    <div className="channel-rail-group">
                      <span className="channel-rail-heading">伙伴与协同</span>
                      {partnerChannels.map((ch) => (
                        <button
                          key={ch.channel_id}
                          type="button"
                          className={`channel-nav-item ${
                            activeChannelId === ch.channel_id ? "channel-nav-item-active" : ""
                          }`}
                          onClick={() => void handleSelectChannel(ch.channel_id)}
                        >
                          <span className="channel-nav-label">
                            <IconHash size={16} />
                            <span>{ch.display_name}</span>
                          </span>
                          <span className="count-pill">{ch.span_count}</span>
                        </button>
                      ))}
                    </div>
                  )}

                  {radarChannels.length > 0 && (
                    <div className="channel-rail-group">
                      <span className="channel-rail-heading">机会雷达</span>
                      {radarChannels.map((ch) => (
                        <button
                          key={ch.channel_id}
                          type="button"
                          className={`channel-nav-item ${
                            activeChannelId === ch.channel_id ? "channel-nav-item-active" : ""
                          }`}
                          onClick={() => void handleSelectChannel(ch.channel_id)}
                        >
                          <span className="channel-nav-label">
                            <IconHash size={16} />
                            <span>{ch.display_name}</span>
                          </span>
                          <span className="count-pill">{ch.span_count}</span>
                        </button>
                      ))}
                    </div>
                  )}

                  {familyChannels.length > 0 && (
                    <div className="channel-rail-group">
                      <span className="channel-rail-heading">家人与至亲</span>
                      {familyChannels.map((ch) => (
                        <button
                          key={ch.channel_id}
                          type="button"
                          className={`channel-nav-item ${
                            activeChannelId === ch.channel_id ? "channel-nav-item-active" : ""
                          }`}
                          onClick={() => void handleSelectChannel(ch.channel_id)}
                        >
                          <span className="channel-nav-label">
                            <IconLock size={16} />
                            <span>{ch.display_name}</span>
                          </span>
                          <span className="count-pill">{ch.span_count}</span>
                        </button>
                      ))}
                    </div>
                  )}

                  <details className="raw-details">
                    <summary className="raw-summary">
                      原始微信会话与路由（{sessions.length}）
                    </summary>
                    <div className="form-stack">
                      <div className="select-wrap">
                        <label htmlFor="rail-raw-session-select" className="visually-hidden">
                          选择原始微信会话
                        </label>
                        <select
                          id="rail-raw-session-select"
                          className="select-control"
                          value={activeSessionId}
                          onChange={(e) => void handleSelectSession(e.target.value)}
                        >
                          <option value="">选择原始会话...</option>
                          {sessions.map((s) => (
                            <option key={`rail-raw-${s.session_id}`} value={s.session_id}>
                              {s.title}（{s.whitelisted ? `${s.message_count} 条` : "未授权"}）
                            </option>
                          ))}
                        </select>
                        <IconChevronDown size={16} className="select-chevron" />
                      </div>
                      {activeSession && (
                        <>
                          <div className="select-wrap">
                            <label htmlFor="rail-routing-mode" className="visually-hidden">
                              设置该会话的频道路由模式
                            </label>
                            <select
                              id="rail-routing-mode"
                              className="select-control"
                              value={activeSession.routing_mode ?? "auto"}
                              disabled={busyAction === `routing-${activeSession.session_id}`}
                              onChange={(e) =>
                                void handleSetSessionRouting(
                                  activeSession.session_id,
                                  e.target.value as SessionRoutingMode,
                                )
                              }
                            >
                              <option value="auto">路由：自动判定</option>
                              <option value="dedicated">路由：专群直通单频道</option>
                              <option value="multiplexed_hub">路由：多客户串线拆封</option>
                              <option value="radar_pool">路由：社群雷达池</option>
                              <option value="family_locked">路由：家人私密隔离</option>
                            </select>
                            <IconChevronDown size={16} className="select-chevron" />
                          </div>
                          <button
                            type="button"
                            className="btn btn-compact"
                            onClick={() => {
                              setTab("channels");
                              setChannelSubView("clusters");
                            }}
                          >
                            查看该会话单聊聚类
                          </button>
                        </>
                      )}
                      {vaultStatus?.vault_ready && (
                        <button
                          type="button"
                          className="btn btn-compact"
                          onClick={() => void handleSyncVaultSessions()}
                          disabled={busyAction === "vault-sessions"}
                        >
                          {busyAction === "vault-sessions" ? "读取中" : "导入本地会话"}
                        </button>
                      )}
                      <button
                        type="button"
                        className="btn btn-compact"
                        onClick={() => void handleSyncBeeperSessions()}
                        disabled={busyAction === "beeper-sessions"}
                      >
                        {busyAction === "beeper-sessions" ? "接入中" : "接入 Beeper"}
                      </button>
                    </div>
                  </details>
                </aside>

                <div className="primary-column">
                  {lastChannelOp && (
                    <div className="undo-bar" data-testid="channel-undo-bar">
                      <span className="body-copy">
                        最近操作：
                        {lastChannelOp.op_kind === "confirm_proposed_channel"
                          ? "一键建档并归位"
                          : lastChannelOp.op_kind === "split_span"
                            ? "拆分话轮"
                            : "手动改绑频道"}
                        （支持随时回滚与恢复锚点）
                      </span>
                      <button
                        type="button"
                        className="btn btn-compact"
                        data-testid="undo-channel-op-btn"
                        disabled={busyAction === "undo-channel-op"}
                        onClick={() => void handleUndoChannelOp()}
                      >
                        <IconUndo size={16} />
                        <span>{busyAction === "undo-channel-op" ? "撤销中" : "撤销上次操作"}</span>
                      </button>
                    </div>
                  )}

                  {activeChannel ? (
                    <article className="surface-card" data-testid="active-channel-header">
                      <div className="card-header">
                        <div className="topbar-row">
                          <h2 className="card-title channel-title-inline">
                            {activeChannel.kind === "family_private" ? (
                              <IconLock size={16} />
                            ) : (
                              <IconHash size={16} />
                            )}
                            <span>{activeChannel.display_name}</span>
                          </h2>
                          <span className="tag-badge">
                            {channelKindLabel(activeChannel.kind)}
                          </span>
                          <span className="tag-badge">
                            {CIRCLE_META[activeChannel.circle].badge}
                          </span>
                          {activeChannel.primary_domain && (
                            <span className="mono tag-badge tag-accent">
                              {activeChannel.primary_domain}
                            </span>
                          )}
                        </div>
                        <div className="topbar-row">
                          <button
                            type="button"
                            className="btn btn-compact"
                            onClick={() => {
                              setSearchChannelId(activeChannel.channel_id);
                              setTab("memory");
                              setMemorySubView("search");
                              if (searchQuery.trim()) {
                                void handleRunHybridSearch(undefined, activeChannel.channel_id);
                              }
                            }}
                          >
                            <IconSearch size={16} />
                            <span>频道内检索</span>
                          </button>
                          <button
                            type="button"
                            className="btn btn-compact"
                            disabled={busyAction === "rebuild-channels"}
                            onClick={() => void handleRebuildChannels()}
                          >
                            <IconRefresh size={16} />
                            <span>{busyAction === "rebuild-channels" ? "重算中" : "重算频道"}</span>
                          </button>
                        </div>
                      </div>

                      <p className="muted-copy">
                        {activeChannel.kind === "triage_inbox"
                          ? "汇聚多客户串线会话中新冒出的未知域名与低置信度片段：确认建档后自动拉回同域名、同联系人历史话轮，绝不静默误并。"
                          : activeChannel.kind === "family_private"
                            ? "家人与至亲专属隔离空间：仅收敛家人对话，严禁与任何工作/客户频道交叉绑定或外发。"
                            : activeChannel.summary_snapshot ||
                              "聚合跨客户专群与内部/伙伴私聊中围绕本主题的全部对客台面与幕后底牌。"}
                      </p>

                      {activeChannel.kind !== "triage_inbox" &&
                        activeChannel.kind !== "family_private" && (
                          <div className="section-block">
                            <span className="section-heading">
                              频道识别锚点（命中域名、简称或联系人即自动聚合）
                            </span>
                            <div className="anchor-chip-list">
                              {activeChannel.anchors.map((anc) => (
                                <span key={anc.anchor_id} className="anchor-chip">
                                  <span>
                                    {anchorTypeLabel(anc.anchor_type)}：{anc.anchor_value}
                                  </span>
                                  <button
                                    type="button"
                                    className="anchor-chip-remove"
                                    aria-label={`移除锚点 ${anc.anchor_value}`}
                                    onClick={() => void handleDeleteAnchor(anc.anchor_id)}
                                  >
                                    <IconClose size={16} />
                                  </button>
                                </span>
                              ))}
                              <button
                                type="button"
                                className="anchor-add-toggle"
                                onClick={() => setShowAddAnchor((prev) => !prev)}
                              >
                                <IconPlus size={16} />
                                <span>{showAddAnchor ? "收起添加" : "添加锚点"}</span>
                              </button>
                            </div>
                            {showAddAnchor && (
                              <form
                                className="search-bar"
                                onSubmit={(e) => {
                                  void handleAddAnchor(e);
                                  setShowAddAnchor(false);
                                }}
                              >
                                <div className="select-wrap">
                                  <label htmlFor="anchor-type-select" className="visually-hidden">
                                    锚点类型
                                  </label>
                                  <select
                                    id="anchor-type-select"
                                    className="select-control"
                                    value={newAnchorType}
                                    onChange={(e) =>
                                      setNewAnchorType(e.target.value as AnchorType)
                                    }
                                  >
                                    <option value="domain">企业域名</option>
                                    <option value="company_name">企业简称</option>
                                    <option value="external_person">外部联系人</option>
                                    <option value="file_prefix">文件前缀</option>
                                  </select>
                                  <IconChevronDown size={16} className="select-chevron" />
                                </div>
                                <div className="search-input-wrap">
                                  <label htmlFor="anchor-value-input" className="visually-hidden">
                                    输入新锚点值
                                  </label>
                                  <input
                                    id="anchor-value-input"
                                    type="text"
                                    className="text-input"
                                    placeholder="例如：zyjcxs.com / Grace Qian / 军创"
                                    value={newAnchorValue}
                                    onChange={(e) => setNewAnchorValue(e.target.value)}
                                  />
                                </div>
                                <button
                                  type="submit"
                                  className="btn btn-compact"
                                  disabled={busyAction === "add-anchor"}
                                >
                                  {busyAction === "add-anchor" ? "添加中" : "确认添加"}
                                </button>
                              </form>
                            )}
                          </div>
                        )}

                      {channelTodos.length > 0 && (
                        <details className="raw-details">
                          <summary className="raw-summary">
                            本频道关联待办（{channelTodos.length} 条）
                          </summary>
                          <ul className="decision-box">
                            {channelTodos.map((td) => (
                              <li key={td.todo_id} className="decision-item">
                                <span className="status-dot" aria-hidden="true" />
                                <span>
                                  {td.title}
                                  {td.due_hint ? `（${td.due_hint}）` : ""}
                                </span>
                              </li>
                            ))}
                          </ul>
                        </details>
                      )}
                    </article>
                  ) : (
                    <section className="surface-card">
                      <h2 className="card-title">尚未生成虚拟话题频道</h2>
                      <p className="body-copy">
                        请先在上方或设置中授权至少一个微信/Beeper 会话加入白名单，或点击重算频道。
                      </p>
                    </section>
                  )}

                  {activeChannel && channelSpans.length === 0 ? (
                    <section className="surface-card">
                      <h3 className="card-title">
                        {activeChannel.kind === "triage_inbox"
                          ? "收件箱已清空，暂无待归属的跨群线索"
                          : `频道 #${activeChannel.display_name} 暂无已聚合的对话片段`}
                      </h3>
                      <p className="body-copy">
                        {activeChannel.kind === "triage_inbox"
                          ? "当伙伴或内部私聊中出现新客户域名、陌生联系人或跨主题串线时，会自动浮出在此等待你一键建档归位。"
                          : "可为本频道补充企业域名、客户简称或联系人锚点，系统将自动跨白名单会话回扫相关话轮。"}
                      </p>
                    </section>
                  ) : (
                    channelSpans.map((span) => {
                      const lane = laneMeta(span.visibility_lane);
                      const isExpanded = expandedSpanIds.has(span.span_id);
                      const proposal = span.proposed_channel;
                      const isFamilySpan = activeChannel?.kind === "family_private";
                      const allowedTargets = isFamilySpan
                        ? familyChannels.filter((c) => c.channel_id !== span.channel_id)
                        : businessChannels.filter((c) => c.channel_id !== span.channel_id);
                      const quickButtons =
                        span.candidate_channels.length > 0
                          ? span.candidate_channels
                              .filter((cand) => cand.channel_id !== span.channel_id)
                              .slice(0, 3)
                          : allowedTargets.slice(0, 3).map((c) => ({
                              channel_id: c.channel_id,
                              display_name: c.display_name,
                              score: 0,
                              reason: "",
                            }));

                      return (
                        <article
                          key={span.span_id}
                          className={`surface-card ${lane.cardClass}`}
                          data-testid="channel-span-card"
                        >
                          <div className="card-header">
                            <h3 className="card-title">{span.topic_headline}</h3>
                            <div className="meta-row">
                              <span className={`tag-badge ${lane.badgeClass}`}>{lane.label}</span>
                              <span className="tag-badge">来自：{span.session_title}</span>
                              <span className="mono muted-copy">
                                {formatDateTimeShort(span.start_ts)} · {span.message_count} 条
                              </span>
                            </div>
                          </div>

                          <div className="meta-row">
                            <span className="muted-copy">归属依据：{span.bind_reason}</span>
                            {span.extracted_domains.map((dom) => (
                              <span key={`${span.span_id}-dom-${dom}`} className="mono tag-badge">
                                {dom}
                              </span>
                            ))}
                            {span.extracted_people.map((person) => (
                              <span key={`${span.span_id}-p-${person}`} className="tag-badge">
                                联系人：{person}
                              </span>
                            ))}
                            {span.has_call_boundary && (
                              <span className="tag-badge tag-warning">含通话切题边界</span>
                            )}
                            {span.manually_locked && (
                              <span className="tag-badge tag-accent">已锁定归属</span>
                            )}
                          </div>

                          {proposal && (
                            <div className="proposal-box" data-testid="proposed-channel-box">
                              <div className="card-header">
                                <span className="field-label">
                                  发现未建档企业线索 · 确认后一键建档并拉回同主题片段
                                </span>
                                <span className="mono tag-badge tag-accent">
                                  {proposal.primary_domain}
                                </span>
                              </div>
                              <div className="search-bar">
                                <div className="search-input-wrap">
                                  <label
                                    htmlFor={`prop-name-${span.span_id}`}
                                    className="visually-hidden"
                                  >
                                    建议新建频道名称
                                  </label>
                                  <input
                                    id={`prop-name-${span.span_id}`}
                                    type="text"
                                    className="text-input"
                                    value={proposalNames[span.span_id] ?? proposal.suggested_name}
                                    onChange={(e) =>
                                      setProposalNames((prev) => ({
                                        ...prev,
                                        [span.span_id]: e.target.value,
                                      }))
                                    }
                                  />
                                </div>
                                <button
                                  type="button"
                                  className="btn btn-primary btn-compact"
                                  data-testid="confirm-proposed-channel-btn"
                                  disabled={busyAction === `confirm-prop-${span.span_id}`}
                                  onClick={() => void handleConfirmProposedChannel(span)}
                                >
                                  {busyAction === `confirm-prop-${span.span_id}`
                                    ? "建档归位中"
                                    : "一键建档并归位"}
                                </button>
                              </div>
                              {proposal.candidate_people.length > 0 && (
                                <label className="checkbox-label">
                                  <input
                                    type="checkbox"
                                    className="checkbox-input"
                                    checked={proposalBindPeople[span.span_id] ?? true}
                                    onChange={(e) =>
                                      setProposalBindPeople((prev) => ({
                                        ...prev,
                                        [span.span_id]: e.target.checked,
                                      }))
                                    }
                                  />
                                  <span>
                                    同时将联系人 {proposal.candidate_people.join("、")} 绑定到该频道
                                  </span>
                                </label>
                              )}
                            </div>
                          )}

                          {!isExpanded ? (
                            <ul className="decision-box">
                              {span.preview_lines.map((line, idx) => (
                                <li key={`${span.span_id}-pre-${idx}`} className="decision-item">
                                  <span className="status-dot" aria-hidden="true" />
                                  <span>{line}</span>
                                </li>
                              ))}
                            </ul>
                          ) : (
                            <div className="span-msg-list">
                              {span.messages.map((msg, idx) => {
                                const richBadge = richCardBadgeLabel(msg.display_text);
                                return (
                                  <div key={msg.message_id} className="span-msg-row">
                                    <div className="span-msg-body">
                                      <span className="field-label">{msg.sender_name}</span>{" "}
                                      <span className="mono muted-copy">
                                        {formatClock(msg.timestamp)}
                                      </span>
                                      {richBadge && (
                                        <>
                                          {" "}
                                          <span className="tag-badge tag-accent">{richBadge}</span>
                                        </>
                                      )}
                                      <p className="body-copy msg-prewrap">{msg.display_text}</p>
                                    </div>
                                    {msg.degradation === "voice_untranscribed" && (
                                      <button
                                        type="button"
                                        className="btn btn-compact"
                                        disabled={busyAction === `voice-${msg.message_id}`}
                                        onClick={() =>
                                          void handleTranscribeVoiceMessage(msg.message_id)
                                        }
                                      >
                                        {busyAction === `voice-${msg.message_id}`
                                          ? "转写中"
                                          : "本机离线转写"}
                                      </button>
                                    )}
                                    {(msg.msg_type === "image" ||
                                      msg.degradation === "image_encrypted") && (
                                      <button
                                        type="button"
                                        className="btn btn-compact"
                                        disabled={busyAction === `ocr-${msg.message_id}`}
                                        onClick={() => void handleExtractImageText(msg.message_id)}
                                      >
                                        {busyAction === `ocr-${msg.message_id}`
                                          ? "识图中"
                                          : "提取图中文字"}
                                      </button>
                                    )}
                                    {idx >= 1 && !isFamilySpan && (
                                      <button
                                        type="button"
                                        className="btn btn-compact"
                                        disabled={busyAction === `split-${msg.message_id}`}
                                        onClick={() =>
                                          void handleSplitSpan(span.span_id, msg.message_id)
                                        }
                                      >
                                        从本句拆出话轮
                                      </button>
                                    )}
                                  </div>
                                );
                              })}
                            </div>
                          )}

                          <div className="card-footer">
                            <button
                              type="button"
                              className="btn btn-compact"
                              onClick={() => toggleSpanExpanded(span.span_id)}
                            >
                              {isExpanded
                                ? "收起原话"
                                : `展开全部 ${span.message_count} 条原话${!isFamilySpan && span.message_count > 1 ? " / 拆话轮" : ""}`}
                            </button>
                            {!isFamilySpan && (
                              <button
                                type="button"
                                className="btn btn-primary btn-compact"
                                data-testid="span-handoff-agent"
                                disabled={busyAction === "agent-chat-create"}
                                onClick={() =>
                                  void handleCreateAgentChat(
                                    span.session_id,
                                    activeChannel?.channel_id ?? "",
                                    span.span_id,
                                  )
                                }
                              >
                                交给智能体
                              </button>
                            )}

                            {activeChannel?.kind === "triage_inbox" &&
                              quickButtons.map((cand) => (
                                <button
                                  key={`${span.span_id}-q-${cand.channel_id}`}
                                  type="button"
                                  className="btn btn-compact"
                                  disabled={busyAction === `assign-${span.span_id}`}
                                  onClick={() =>
                                    void handleAssignSpanChannel(span, cand.channel_id, true)
                                  }
                                >
                                  归入 #{cand.display_name}
                                </button>
                              ))}

                            {allowedTargets.length > 0 && (
                              <div className="select-wrap">
                                <label
                                  htmlFor={`reassign-${span.span_id}`}
                                  className="visually-hidden"
                                >
                                  改绑该段话轮到其他频道
                                </label>
                                <select
                                  id={`reassign-${span.span_id}`}
                                  className="select-control"
                                  value=""
                                  disabled={busyAction === `assign-${span.span_id}`}
                                  onChange={(e) => {
                                    const nextId = e.target.value;
                                    if (nextId) {
                                      void handleAssignSpanChannel(span, nextId, true);
                                    }
                                  }}
                                >
                                  <option value="">
                                    {activeChannel?.kind === "triage_inbox"
                                      ? "归入指定频道..."
                                      : "改绑到其他频道..."}
                                  </option>
                                  {allowedTargets.map((target) => (
                                    <option
                                      key={`${span.span_id}-t-${target.channel_id}`}
                                      value={target.channel_id}
                                    >
                                      #{target.display_name}
                                    </option>
                                  ))}
                                </select>
                                <IconChevronDown size={16} className="select-chevron" />
                              </div>
                            )}
                          </div>
                        </article>
                      );
                    })
                  )}
                </div>
              </section>
            )}

            {tab === "agent" && agentSubView === "inbox" && (
              <>
                <section className="surface-card" data-testid="proactive-brief-panel">
                  <div className="card-header">
                    <h2 className="card-title">主动关注简报 · 分层关系与合作机会雷达</h2>
                    <span className="muted-copy">
                      按家人 / 客户接单 / 商机跟进 / 好友维护 / 社群订阅自动分诊，绝不自动替发消息
                    </span>
                  </div>

                  <div className="pill-filter-bar" role="group" aria-label="按关系圈层筛选主动简报">
                    {(
                      [
                        ["all", "全部"],
                        ["family_inner", "家人至亲"],
                        ["customer_delivery", "客户接单"],
                        ["prospect_followup", "商机跟进"],
                        ["network_nurture", "好友人脉"],
                        ["community_radar", "机会雷达"],
                        ["reminders", "定时提醒"],
                      ] as const
                    ).map(([key, label]) => (
                      <button
                        key={key}
                        type="button"
                        className="pill-filter-btn"
                        aria-pressed={pulseFilter === key}
                        onClick={() => setPulseFilter(key)}
                      >
                        {label}
                      </button>
                    ))}
                  </div>

                  <form
                    className="search-bar"
                    onSubmit={(e) => void handleCreateManualReminder(e)}
                  >
                    <div className="search-input-wrap">
                      <label htmlFor="manual-reminder-input" className="visually-hidden">
                        自然语言新建定时提醒
                      </label>
                      <input
                        id="manual-reminder-input"
                        type="text"
                        className="text-input"
                        placeholder="输入自然语言定时提醒，例如：明天下午3点跟进客户方案确认 / 半小时后提醒回电"
                        value={reminderInput}
                        onChange={(e) => setReminderInput(e.target.value)}
                      />
                    </div>
                    <button
                      type="submit"
                      className="btn btn-primary"
                      disabled={busyAction === "create-reminder"}
                    >
                      <IconBell size={16} />
                      <span>{busyAction === "create-reminder" ? "设定中" : "设定定时提醒"}</span>
                    </button>
                  </form>
                </section>

                <section className="surface-card" data-testid="agent-task-panel">
                  <div className="card-header">
                    <h2 className="card-title">交给本地智能体 · 事件驱动执行</h2>
                    <span className="muted-copy">
                      识别白名单会话中的业务事件，经你批准后由本机智能体自主执行，不自动对外提交
                    </span>
                  </div>
                  <div className="topbar-row">
                    <button
                      type="button"
                      className="btn btn-compact"
                      onClick={() => void handleScanAgentTasks()}
                      disabled={busyAction === "agent-scan"}
                    >
                      <IconRefresh size={16} />
                      <span>{busyAction === "agent-scan" ? "扫描中" : "扫描新事件"}</span>
                    </button>
                    <button
                      type="button"
                      className="btn btn-compact"
                      onClick={() => void handleRefreshAgentTasks()}
                    >
                      刷新执行状态
                    </button>
                    <button
                      type="button"
                      className="btn btn-compact"
                      onClick={() => void handlePruneAgentTasks()}
                      disabled={busyAction === "agent-prune"}
                    >
                      {busyAction === "agent-prune" ? "清理中" : "清理过期提案"}
                    </button>
                    <label className="field-label" htmlFor="agent-executor-choice">
                      执行智能体
                    </label>
                    <select
                      id="agent-executor-choice"
                      className="select-control"
                      value={agentChoice}
                      onChange={(e) => setAgentChoice(e.target.value)}
                    >
                      {agentExecutors.map((executor) => (
                        <option key={executor.id} value={executor.id} disabled={!executor.available}>
                          {executor.label}
                          {executor.available ? "" : "（未安装）"}
                        </option>
                      ))}
                    </select>
                  </div>

                  {agentTasks.length === 0 ? (
                    <p className="body-copy">
                      暂无可执行事件。守护进程会持续扫描新消息，发现需要办理、申报、对账、跟进的事项时在这里生成提案。
                    </p>
                  ) : (
                    <div className="agent-task-list">
                      {agentTasks.map((task) => (
                        <article
                          key={task.task_id}
                          className={`agent-task-card agent-task-${task.status}`}
                        >
                          <div className="agent-task-head">
                            <span className="agent-task-status">
                              {{
                                proposed: "待批准",
                                running: "执行中",
                                needs_confirmation: "待你确认",
                                done: "已完成",
                                failed: "未完成",
                                dismissed: "已忽略",
                              }[task.status] ?? task.status}
                            </span>
                            <span className="muted-copy">
                              {task.source_session_title || "本地会话"}
                              {task.agent_id
                                ? ` · ${
                                    agentExecutors.find((e) => e.id === task.agent_id)?.label ??
                                    task.agent_id
                                  }`
                                : ""}
                              {task.plan.startsWith("已绑定工作区")
                                ? " · 已绑定客户工作区"
                                : " · 未绑定工作区（带知识库只读核查）"}
                            </span>
                          </div>
                          <p className="agent-task-title">{task.title}</p>
                          <p className="muted-copy agent-task-trigger">{task.trigger_text}</p>
                          {task.result && (
                            <p className="body-copy agent-task-result">{task.result}</p>
                          )}
                          {(task.status === "needs_confirmation" || task.status === "done") &&
                            task.result.trim().length > 0 && (
                              <div className="handoff-bar" data-testid="task-handoff-bar">
                                <span className="field-label">
                                  2 秒回传微信（严守零自动代发红线）
                                </span>
                                {extractSuggestedReply(task.result) && (
                                  <p className="handoff-reply-preview">
                                    {extractSuggestedReply(task.result)}
                                  </p>
                                )}
                                <div className="handoff-actions">
                                  <button
                                    type="button"
                                    className="btn btn-primary btn-compact"
                                    onClick={() =>
                                      void handleStageAgentHandoff(
                                        "copy_reply",
                                        extractSuggestedReply(task.result) ?? task.result.trim(),
                                        undefined,
                                        true,
                                      )
                                    }
                                  >
                                    <IconCopy size={16} />
                                    <span>复制回复并切回微信</span>
                                  </button>
                                  <button
                                    type="button"
                                    className="btn btn-compact"
                                    onClick={() => void handleCopyTaskReply(task)}
                                  >
                                    仅复制回复
                                  </button>
                                  <button
                                    type="button"
                                    className="btn btn-compact"
                                    onClick={() => void handleLoadTaskDeliverables(task.task_id)}
                                  >
                                    <IconFolder size={16} />
                                    <span>检测产出文件</span>
                                  </button>
                                  {task.status === "needs_confirmation" && (
                                    <button
                                      type="button"
                                      className="btn btn-compact"
                                      disabled={busyAction === `agent-complete-${task.task_id}`}
                                      onClick={() => void handleCompleteAgentTask(task.task_id)}
                                    >
                                      {busyAction === `agent-complete-${task.task_id}`
                                        ? "更新中"
                                        : "已回传并标记完成"}
                                    </button>
                                  )}
                                </div>
                                {(taskDeliverables[task.task_id]?.artifact_paths?.length ?? 0) >
                                  0 && (
                                  <div className="handoff-actions">
                                    <button
                                      type="button"
                                      className="btn btn-primary btn-compact"
                                      onClick={() =>
                                        void handleStageAgentHandoff(
                                          "bundle_handoff",
                                          extractSuggestedReply(task.result) ?? task.result.trim(),
                                          taskDeliverables[task.task_id].artifact_paths[0],
                                          true,
                                        )
                                      }
                                    >
                                      组合回传（复制回复并定位文件）
                                    </button>
                                    {taskDeliverables[task.task_id].artifact_paths.map((fp) => {
                                      const base = fp.split("/").pop() ?? fp;
                                      return (
                                        <span key={fp} className="handoff-actions">
                                          <button
                                            type="button"
                                            className="btn btn-primary btn-compact"
                                            title={fp}
                                            onClick={() =>
                                              void handleStageAgentHandoff(
                                                "clipboard_file",
                                                undefined,
                                                fp,
                                                true,
                                              )
                                            }
                                          >
                                            装填文件：{base}
                                          </button>
                                          <button
                                            type="button"
                                            className="btn btn-compact"
                                            onClick={() =>
                                              void handleStageAgentHandoff(
                                                "reveal_finder",
                                                undefined,
                                                fp,
                                                false,
                                              )
                                            }
                                          >
                                            访达定位
                                          </button>
                                        </span>
                                      );
                                    })}
                                  </div>
                                )}
                              </div>
                            )}
                          <div className="topbar-row">
                            {task.status === "proposed" && (
                              <>
                                <button
                                  type="button"
                                  className="btn btn-primary btn-compact"
                                  onClick={() => void handleApproveAgentTask(task.task_id)}
                                  disabled={busyAction === `agent-approve-${task.task_id}`}
                                >
                                  {busyAction === `agent-approve-${task.task_id}`
                                    ? "启动中"
                                    : `交给 ${agentExecutors.find((e) => e.id === agentChoice)?.label ?? agentChoice} 执行`}
                                </button>
                                <button
                                  type="button"
                                  className="btn btn-compact"
                                  onClick={() => void handleDismissAgentTask(task.task_id)}
                                  disabled={busyAction === `agent-dismiss-${task.task_id}`}
                                >
                                  忽略
                                </button>
                              </>
                            )}
                            {(task.status === "needs_confirmation" || task.status === "done") &&
                              task.result.trim().length > 0 && (
                                <button
                                  type="button"
                                  className="btn btn-primary btn-compact"
                                  onClick={() => void handleCopyTaskReply(task)}
                                >
                                  <IconCopy size={16} />
                                  <span>复制建议回复</span>
                                </button>
                              )}
                            {(task.status === "needs_confirmation" ||
                              task.status === "done" ||
                              task.status === "failed") && (
                              <button
                                type="button"
                                className="btn btn-compact"
                                onClick={() => void handleApproveAgentTask(task.task_id)}
                                disabled={busyAction === `agent-approve-${task.task_id}`}
                              >
                                {busyAction === `agent-approve-${task.task_id}`
                                  ? "启动中"
                                  : "重新执行"}
                              </button>
                            )}
                            {task.status !== "running" && (
                              <button
                                type="button"
                                className="btn btn-compact"
                                onClick={() => void handleDismissAgentTask(task.task_id)}
                                disabled={busyAction === `agent-dismiss-${task.task_id}`}
                              >
                                忽略
                              </button>
                            )}
                          </div>
                        </article>
                      ))}
                    </div>
                  )}
                </section>

                {filteredProactiveItems.length === 0 ? (
                  <section className="surface-card">
                    <h3 className="card-title">当前筛选圈层暂无待处理主动提醒</h3>
                    <p className="body-copy">
                      后台常驻守护会持续关注白名单会话中的未回提问、承诺截止、好友保温与订阅合作机会，也可在上方直接设定定时提醒。
                    </p>
                  </section>
                ) : (
                  filteredProactiveItems.map((item) => {
                    const replyKey = `pulse-reply-${item.item_id}`;
                    const cardTone =
                      item.circle === "family_inner"
                        ? "pulse-card-family"
                        : item.priority === "p0_urgent"
                          ? "pulse-card-urgent"
                          : "";
                    return (
                      <article
                        key={item.item_id}
                        className={`surface-card ${cardTone}`}
                        data-testid="proactive-card"
                      >
                        <div className="card-header">
                          <h3 className="card-title">{item.title}</h3>
                          <div className="meta-row">
                            <span
                              className={`tag-badge ${item.circle === "family_inner" ? "tag-accent" : item.priority === "p0_urgent" ? "tag-urgent" : ""}`}
                            >
                              {CIRCLE_META[item.circle].badge}
                            </span>
                            <span className="tag-badge">{proactiveKindLabel(item.kind)}</span>
                            {item.remind_at_ts && (
                              <span className="mono muted-copy">
                                提醒 {formatDateTimeShort(item.remind_at_ts)}
                              </span>
                            )}
                          </div>
                        </div>

                        <p className="body-copy">{item.summary}</p>
                        {item.evidence_excerpt && (
                          <p className="muted-copy">原话线索：{item.evidence_excerpt}</p>
                        )}

                        {item.matched_materials.length > 0 && (
                          <div className="section-block">
                            <span className="section-heading">自动匹配随手资料（一键装填发送）</span>
                            <div className="material-chip-list">
                              {item.matched_materials.map((mat) => (
                                <div key={`${item.item_id}-${mat.asset_id}`} className="material-chip">
                                  <div className="material-chip-meta">
                                    <span className="field-label">{mat.title}</span>
                                    <span className="muted-copy">
                                      {mat.kind === "file" ? mat.file_path : mat.content_or_url}
                                    </span>
                                  </div>
                                  <div className="topbar-row">
                                    {mat.kind === "file" && (
                                      <button
                                        type="button"
                                        className="btn btn-primary btn-compact"
                                        onClick={() =>
                                          void handleStageMaterialSend(mat, "clipboard_file")
                                        }
                                      >
                                        装填文件粘贴
                                      </button>
                                    )}
                                    <button
                                      type="button"
                                      className="btn btn-compact"
                                      onClick={() => void handleStageMaterialSend(mat, "copy_text")}
                                    >
                                      <IconCopy size={16} />
                                      <span>复制资料话术</span>
                                    </button>
                                  </div>
                                </div>
                              ))}
                            </div>
                          </div>
                        )}

                        {item.suggested_reply && (
                          <div className="draft-box">
                            <div className="draft-copy">
                              <span className="field-label">
                                圈层匹配建议回复（仅复制，绝不自动发送）
                              </span>
                              <p className="body-copy">{item.suggested_reply}</p>
                            </div>
                            <button
                              type="button"
                              className="btn btn-compact"
                              onClick={() => void handleCopyDraft(replyKey, item.suggested_reply)}
                            >
                              {copiedDraftKey === replyKey ? "已复制" : "复制回复"}
                            </button>
                          </div>
                        )}

                        <div className="card-footer">
                          <span className="muted-copy">来源：{item.session_title}</span>
                          <button
                            type="button"
                            className="btn btn-primary btn-compact"
                            disabled={busyAction === `act-${item.item_id}`}
                            onClick={() => void handleActProactiveItem(item.item_id, "done")}
                          >
                            标记已处理
                          </button>
                          <button
                            type="button"
                            className="btn btn-compact"
                            disabled={busyAction === `act-${item.item_id}`}
                            onClick={() =>
                              void handleActProactiveItem(item.item_id, "snooze", "30m")
                            }
                          >
                            延后 30 分钟
                          </button>
                          <button
                            type="button"
                            className="btn btn-compact"
                            disabled={busyAction === `act-${item.item_id}`}
                            onClick={() =>
                              void handleActProactiveItem(
                                item.item_id,
                                "snooze",
                                "tomorrow_morning",
                              )
                            }
                          >
                            明早 9 点提醒
                          </button>
                          <button
                            type="button"
                            className="btn btn-compact"
                            disabled={busyAction === `act-${item.item_id}`}
                            onClick={() => void handleActProactiveItem(item.item_id, "dismiss")}
                          >
                            忽略
                          </button>
                          {item.session_id && (
                            <button
                              type="button"
                              className="btn btn-compact"
                              disabled={busyAction === `mute-${item.session_id}`}
                              onClick={() => void handleMuteProactiveSession(item.session_id)}
                            >
                              取消关注此会话
                            </button>
                          )}
                        </div>
                      </article>
                    );
                  })
                )}

                <details className="surface-card entry-details" data-testid="subscriptions-panel">
                  <summary className="entry-summary">
                    <div className="card-header">
                      <span className="card-title">我的关注订阅与合作机会雷达</span>
                      <span className="mono muted-copy">{subscriptions.length} 条订阅规则</span>
                    </div>
                    <span className="entry-gist">
                      展开管理群聊机会订阅关键词与屏蔽词，自动发现合作寻源与业务商机
                    </span>
                  </summary>
                  <div className="entry-body">
                    <form
                      className="form-stack"
                      onSubmit={(e) => void handleAddSubscription(e)}
                    >
                      <div className="inline-form-grid">
                        <div className="field-group">
                          <label htmlFor="sub-name-input" className="field-label">
                            订阅主题名称
                          </label>
                          <input
                            id="sub-name-input"
                            type="text"
                            required
                            className="text-input"
                            placeholder="例如：独立站与海外获客合作机会"
                            value={subName}
                            onChange={(e) => setSubName(e.target.value)}
                          />
                        </div>
                        <div className="field-group">
                          <label htmlFor="sub-query-input" className="field-label">
                            关注意图与关键词
                          </label>
                          <input
                            id="sub-query-input"
                            type="text"
                            required
                            className="text-input"
                            placeholder="例如：求推荐 找团队 合作 询价 出海 供应商 预算"
                            value={subQuery}
                            onChange={(e) => setSubQuery(e.target.value)}
                          />
                        </div>
                      </div>
                      <div className="search-bar">
                        <div className="search-input-wrap">
                          <label htmlFor="sub-excl-input" className="visually-hidden">
                            排除噪声词（可选）
                          </label>
                          <input
                            id="sub-excl-input"
                            type="text"
                            className="text-input"
                            placeholder="可选屏蔽词：拼团 砍价 闲聊广告"
                            value={subExclude}
                            onChange={(e) => setSubExclude(e.target.value)}
                          />
                        </div>
                        <button
                          type="submit"
                          className="btn btn-primary"
                          disabled={busyAction === "add-sub"}
                        >
                          {busyAction === "add-sub" ? "保存回扫中" : "添加订阅并立即回扫"}
                        </button>
                      </div>
                    </form>

                    {subscriptions.map((sub) => (
                      <div key={sub.sub_id} className="msg-item">
                        <div className="card-header">
                          <span className="field-label">{sub.name}</span>
                          <div className="topbar-row">
                            <span className="mono tag-badge">命中 {sub.hit_count} 次</span>
                            <button
                              type="button"
                              className="btn btn-compact"
                              onClick={() => void handleToggleSubscription(sub)}
                            >
                              {sub.enabled ? "已开启" : "已暂停"}
                            </button>
                            <button
                              type="button"
                              className="btn btn-compact danger-text"
                              onClick={() => void handleDeleteSubscription(sub.sub_id)}
                            >
                              删除
                            </button>
                          </div>
                        </div>
                        <p className="muted-copy">意图词：{sub.intent_query}</p>
                        {sub.exclude_keywords && (
                          <p className="muted-copy">排除词：{sub.exclude_keywords}</p>
                        )}
                      </div>
                    ))}
                  </div>
                </details>
              </>
            )}

            {tab === "memory" && (
              <div className="subview-bar">
                <div className="pill-filter-bar" role="group" aria-label="记忆与资料子视图">
                  <button
                    type="button"
                    className="pill-filter-btn"
                    data-testid="subtab-memory-profiles"
                    aria-pressed={memorySubView === "profiles"}
                    onClick={() => setMemorySubView("profiles")}
                  >
                    人物与事项记忆（{memoryProfiles.length}）
                  </button>
                  <button
                    type="button"
                    className="pill-filter-btn"
                    data-testid="subtab-memory-materials"
                    aria-pressed={memorySubView === "materials"}
                    onClick={() => setMemorySubView("materials")}
                  >
                    随手资料（{materials.length}）
                  </button>
                  <button
                    type="button"
                    className="pill-filter-btn"
                    data-testid="subtab-memory-deep"
                    aria-pressed={memorySubView === "deep"}
                    onClick={() => setMemorySubView("deep")}
                  >
                    粘贴深析（{entries.length}）
                  </button>
                  <button
                    type="button"
                    className="pill-filter-btn"
                    data-testid="subtab-memory-search"
                    aria-pressed={memorySubView === "search"}
                    onClick={() => {
                      setMemorySubView("search");
                      if (!searchResult) {
                        void handleRunHybridSearch();
                      }
                    }}
                  >
                    全局检索（{totalIndexed}）
                  </button>
                </div>
                <span className="muted-copy">
                  跨会话沉淀长期记忆，家人至亲档案自动锁定仅驻留本机
                </span>
              </div>
            )}

            {tab === "memory" && memorySubView === "profiles" && (
              <>
                <section className="surface-card" data-testid="memory-profiles-panel">
                  <div className="card-header">
                    <h2 className="card-title">人物与事项长期记忆档案</h2>
                    <button
                      type="button"
                      className="btn btn-primary btn-compact"
                      disabled={busyAction === "memory-synth"}
                      onClick={() => void handleSynthesizeMemories()}
                    >
                      <IconRefresh size={16} />
                      <span>
                        {busyAction === "memory-synth" ? "合成中" : "从微信脉络刷新记忆"}
                      </span>
                    </button>
                  </div>
                  <p className="muted-copy">
                    为重要联系人与活跃事项持续记录身份、历史承诺、偏好禁忌与关联目录；分身每次出手都会自动携带这些长期记忆。
                  </p>
                  <div className="pill-filter-bar" role="group" aria-label="按记忆类型筛选">
                    {(
                      [
                        ["all", "全部"],
                        ["person", "人物画像"],
                        ["matter", "事项档案"],
                      ] as const
                    ).map(([key, label]) => (
                      <button
                        key={key}
                        type="button"
                        className="pill-filter-btn"
                        aria-pressed={memoryKindFilter === key}
                        onClick={() => setMemoryKindFilter(key)}
                      >
                        {label}
                      </button>
                    ))}
                  </div>
                  <div className="search-bar">
                    <div className="search-input-wrap">
                      <label htmlFor="memory-search-input" className="visually-hidden">
                        检索长期记忆
                      </label>
                      <input
                        id="memory-search-input"
                        type="text"
                        className="text-input"
                        placeholder="搜索人名、客户、承诺、金额或人工备注..."
                        value={memoryQuery}
                        onChange={(e) => setMemoryQuery(e.target.value)}
                      />
                    </div>
                  </div>
                  <details className="entry-details">
                    <summary className="entry-summary">
                      <span className="field-label">手动新建人物或事项记忆档案</span>
                    </summary>
                    <form
                      className="form-stack entry-body"
                      onSubmit={(e) => void handleCreateMemoryProfile(e)}
                    >
                      <div className="inline-form-grid">
                        <div className="field-group">
                          <label htmlFor="new-mem-kind" className="field-label">
                            档案类型
                          </label>
                          <div className="select-wrap">
                            <select
                              id="new-mem-kind"
                              className="select-control"
                              value={newMemKind}
                              onChange={(e) =>
                                setNewMemKind(e.target.value as MemoryEntityKind)
                              }
                            >
                              <option value="person">人物画像</option>
                              <option value="matter">事项档案</option>
                            </select>
                            <IconChevronDown size={16} className="select-chevron" />
                          </div>
                        </div>
                        <div className="field-group">
                          <label htmlFor="new-mem-title" className="field-label">
                            名称
                          </label>
                          <input
                            id="new-mem-title"
                            type="text"
                            required
                            className="text-input"
                            placeholder="例如：老陈 / 9-11月财税申报"
                            value={newMemTitle}
                            onChange={(e) => setNewMemTitle(e.target.value)}
                          />
                        </div>
                      </div>
                      <div className="inline-form-grid">
                        <div className="field-group">
                          <label htmlFor="new-mem-sub" className="field-label">
                            身份或主题标签
                          </label>
                          <input
                            id="new-mem-sub"
                            type="text"
                            className="text-input"
                            placeholder="例如：法务合作方 / 个人事务"
                            value={newMemSubtitle}
                            onChange={(e) => setNewMemSubtitle(e.target.value)}
                          />
                        </div>
                        <div className="field-group">
                          <label htmlFor="new-mem-notes" className="field-label">
                            永久备注与偏好禁忌（分身必循）
                          </label>
                          <input
                            id="new-mem-notes"
                            type="text"
                            className="text-input"
                            placeholder="例如：报价必须拆开广告费与服务费"
                            value={newMemNotes}
                            onChange={(e) => setNewMemNotes(e.target.value)}
                          />
                        </div>
                      </div>
                      <div className="field-group">
                        <label htmlFor="new-mem-summary" className="field-label">
                          核心摘要
                        </label>
                        <input
                          id="new-mem-summary"
                          type="text"
                          className="text-input"
                          placeholder="一句话概括对方背景或当前事项进展"
                          value={newMemSummary}
                          onChange={(e) => setNewMemSummary(e.target.value)}
                        />
                      </div>
                      <div>
                        <button
                          type="submit"
                          className="btn btn-primary btn-compact"
                          disabled={busyAction === "memory-create" || !newMemTitle.trim()}
                        >
                          <IconPlus size={16} />
                          <span>{busyAction === "memory-create" ? "保存中" : "存入长期记忆"}</span>
                        </button>
                      </div>
                    </form>
                  </details>
                </section>

                {filteredMemoryProfiles.length === 0 ? (
                  <section className="surface-card">
                    <h3 className="card-title">暂无匹配的长期记忆档案</h3>
                    <p className="body-copy">
                      点击上方「从微信脉络刷新记忆」，自动从白名单会话、联系人与台账中合成人物与事项档案。
                    </p>
                  </section>
                ) : (
                  <div className="memory-grid">
                    {filteredMemoryProfiles.map((prof) => {
                      const isFamily = prof.circle === "family_inner";
                      const noteValue =
                        memoryNoteDrafts[prof.memory_id] !== undefined
                          ? memoryNoteDrafts[prof.memory_id]
                          : prof.manual_notes;
                      return (
                        <article
                          key={prof.memory_id}
                          className={`memory-card ${prof.pinned ? "memory-card-pinned" : ""} ${
                            isFamily ? "memory-card-family" : ""
                          }`}
                          data-testid="memory-profile-card"
                        >
                          <div className="card-header">
                            <div className="topbar-row">
                              <span className="tag-badge tag-accent">
                                {prof.kind === "person" ? "人物" : "事项"}
                              </span>
                              <h3 className="card-title">{prof.title}</h3>
                              {prof.subtitle && (
                                <span className="muted-copy">{prof.subtitle}</span>
                              )}
                            </div>
                            <div className="topbar-row">
                              <span className={`tag-badge ${isFamily ? "tag-warning" : ""}`}>
                                {isFamily
                                  ? "家人至亲·本机隐私锁"
                                  : CIRCLE_META[prof.circle].badge}
                              </span>
                              {prof.pinned && <span className="tag-badge tag-accent">已置顶</span>}
                            </div>
                          </div>

                          {prof.summary && <p className="body-copy">{prof.summary}</p>}

                          {prof.key_facts.length > 0 && (
                            <ul className="decision-box" aria-label="核心定版事实">
                              {prof.key_facts.slice(0, 4).map((fact, idx) => (
                                <li key={`${prof.memory_id}-f-${idx}`} className="decision-item">
                                  <span className="status-dot" aria-hidden="true" />
                                  <span>{fact}</span>
                                </li>
                              ))}
                            </ul>
                          )}

                          {prof.commitments.length > 0 && (
                            <div className="anchor-chip-list">
                              <span className="field-label">承诺与节点：</span>
                              {prof.commitments.slice(0, 4).map((cm, idx) => (
                                <span key={`${prof.memory_id}-c-${idx}`} className="tag-badge">
                                  {cm}
                                </span>
                              ))}
                            </div>
                          )}

                          {(prof.workspace_path || prof.recent_files.length > 0) && (
                            <div className="anchor-chip-list">
                              {prof.workspace_path && (
                                <span className="mono tag-badge tag-accent" title={prof.workspace_path}>
                                  工作区：{prof.workspace_path.split("/").pop()}
                                </span>
                              )}
                              {prof.recent_files.slice(0, 4).map((rf) => (
                                <span key={`${prof.memory_id}-rf-${rf}`} className="tag-badge">
                                  文件：{rf}
                                </span>
                              ))}
                            </div>
                          )}

                          {(prof.conflict_alerts?.length ?? 0) > 0 && (
                            <div className="warning-note" role="alert">
                              {prof.conflict_alerts?.join("；")}
                            </div>
                          )}

                          {!isFamily && (prof.recent_moments?.length ?? 0) > 0 && (
                            <div className="section-block">
                              <span className="field-label">近期朋友圈动态（破冰参考）</span>
                              <ul className="decision-box">
                                {prof.recent_moments?.slice(0, 3).map((mom, idx) => (
                                  <li key={`${prof.memory_id}-mom-${idx}`} className="decision-item">
                                    <span className="status-dot" aria-hidden="true" />
                                    <span>{mom}</span>
                                  </li>
                                ))}
                              </ul>
                            </div>
                          )}

                          <div className="memory-notes-row">
                            <label
                              htmlFor={`mem-note-${prof.memory_id}`}
                              className="visually-hidden"
                            >
                              编辑人工永久备注
                            </label>
                            <input
                              id={`mem-note-${prof.memory_id}`}
                              type="text"
                              className="text-input memory-notes-input"
                              placeholder="添加永久备注、忌讳或偏好（自动刷新永不覆盖）"
                              value={noteValue}
                              onChange={(e) =>
                                setMemoryNoteDrafts((prev) => ({
                                  ...prev,
                                  [prof.memory_id]: e.target.value,
                                }))
                              }
                            />
                            <button
                              type="button"
                              className="btn btn-compact"
                              disabled={busyAction === `memory-save-${prof.memory_id}`}
                              onClick={() => void handleSaveMemoryNote(prof)}
                            >
                              保存备注
                            </button>
                          </div>

                          <div className="card-footer">
                            <button
                              type="button"
                              className="btn btn-primary btn-compact"
                              onClick={() => void handleStartAgentWithMemory(prof)}
                            >
                              带着此记忆吩咐分身
                            </button>
                            {!isFamily &&
                              prof.kind === "person" &&
                              prof.linked_session_ids.length > 0 && (
                                <button
                                  type="button"
                                  className="btn btn-compact"
                                  disabled={
                                    busyAction === `moments-${prof.linked_session_ids[0]}`
                                  }
                                  onClick={() =>
                                    void handleSyncContactMoments(prof.linked_session_ids[0])
                                  }
                                >
                                  {busyAction === `moments-${prof.linked_session_ids[0]}`
                                    ? "同步中"
                                    : "刷新朋友圈动态"}
                                </button>
                              )}
                            <button
                              type="button"
                              className="btn btn-compact"
                              onClick={() => void handleSaveMemoryNote(prof, !prof.pinned)}
                            >
                              {prof.pinned ? "取消置顶" : "置顶"}
                            </button>
                            <button
                              type="button"
                              className="btn btn-compact danger-text"
                              onClick={() => void handleDeleteMemoryProfile(prof.memory_id)}
                            >
                              删除
                            </button>
                          </div>
                        </article>
                      );
                    })}
                  </div>
                )}
              </>
            )}

            {tab === "memory" && memorySubView === "materials" && (
              <>
                <section className="surface-card" data-testid="materials-vault-panel">
                  <div className="card-header">
                    <h2 className="card-title">随手资料弹药库（秒找秒发）</h2>
                    <div className="topbar-row">
                      <span className="mono muted-copy">已索引 {materials.length} 份资料</span>
                      <button
                        type="button"
                        className="btn btn-compact"
                        data-testid="sync-favorites-btn"
                        disabled={busyAction === "sync-favorites"}
                        onClick={() => void handleSyncWechatFavorites()}
                      >
                        <IconRefresh size={16} />
                        <span>
                          {busyAction === "sync-favorites" ? "导入中" : "一键导入微信收藏夹"}
                        </span>
                      </button>
                    </div>
                  </div>
                  <p className="muted-copy">
                    需要发公司介绍、案例 PDF、报价说明或标准话术时，输入关键词秒找，支持一键装填系统剪贴板直接粘贴发送。
                  </p>
                  <search>
                    <form
                      className="search-bar"
                      onSubmit={(e) => {
                        e.preventDefault();
                        void handleSearchMaterials(materialQuery);
                      }}
                    >
                      <div className="search-input-wrap">
                        <label htmlFor="material-search-input" className="visually-hidden">
                          秒搜随手资料
                        </label>
                        <input
                          id="material-search-input"
                          type="search"
                          className="text-input"
                          placeholder="按资料名、产品规格、案例或发送场景秒搜"
                          value={materialQuery}
                          onChange={(e) => void handleSearchMaterials(e.target.value)}
                        />
                      </div>
                      <button type="submit" className="btn">
                        <IconSearch size={16} />
                        <span>快速查找</span>
                      </button>
                    </form>
                  </search>
                </section>

                <details className="surface-card entry-details">
                  <summary className="entry-summary">
                    <div className="card-header">
                      <span className="card-title">登记新资料或扫描本地资料夹</span>
                      <span className="muted-copy">支持 PDF / 文档 / 图片 / 常用话术与链接</span>
                    </div>
                  </summary>
                  <div className="entry-body">
                    <form className="search-bar" onSubmit={(e) => void handleScanMaterialDir(e)}>
                      <div className="search-input-wrap">
                        <label htmlFor="scan-dir-input" className="visually-hidden">
                          本地资料夹路径
                        </label>
                        <input
                          id="scan-dir-input"
                          type="text"
                          className="text-input mono"
                          placeholder="输入本地资料夹路径一键建索引，例如：~/Documents/对外资料"
                          value={scanDirInput}
                          onChange={(e) => setScanDirInput(e.target.value)}
                        />
                      </div>
                      <button
                        type="submit"
                        className="btn"
                        disabled={busyAction === "scan-materials"}
                      >
                        <IconFolder size={16} />
                        <span>{busyAction === "scan-materials" ? "扫描中" : "扫描本地目录"}</span>
                      </button>
                    </form>

                    <form className="form-stack" onSubmit={(e) => void handleAddMaterial(e)}>
                      <div className="inline-form-grid">
                        <div className="field-group">
                          <label htmlFor="mat-title-input" className="field-label">
                            资料标题
                          </label>
                          <input
                            id="mat-title-input"
                            type="text"
                            required
                            className="text-input"
                            placeholder="例如：2026 公司简介与核心案例集"
                            value={newMatTitle}
                            onChange={(e) => setNewMatTitle(e.target.value)}
                          />
                        </div>
                        <div className="field-group">
                          <label htmlFor="mat-kind-select" className="field-label">
                            资料形态
                          </label>
                          <div className="select-wrap">
                            <select
                              id="mat-kind-select"
                              className="select-control"
                              value={newMatKind}
                              onChange={(e) => setNewMatKind(e.target.value as MaterialKind)}
                            >
                              <option value="snippet">常用介绍与回复话术</option>
                              <option value="file">本地文件（PDF / PPT / 图片）</option>
                              <option value="link">在线演示或预约链接</option>
                            </select>
                            <IconChevronDown size={16} className="select-chevron" />
                          </div>
                        </div>
                      </div>
                      {newMatKind === "file" && (
                        <div className="field-group">
                          <label htmlFor="mat-path-input" className="field-label">
                            本机文件完整路径
                          </label>
                          <input
                            id="mat-path-input"
                            type="text"
                            className="text-input mono"
                            placeholder="/Users/yourname/Documents/company-profile.pdf"
                            value={newMatFilePath}
                            onChange={(e) => setNewMatFilePath(e.target.value)}
                          />
                        </div>
                      )}
                      <div className="field-group">
                        <label htmlFor="mat-content-input" className="field-label">
                          配套发送话术或链接内容
                        </label>
                        <textarea
                          id="mat-content-input"
                          className="textarea-input"
                          placeholder="写好随文件一起发送的礼貌开场白，或粘贴常用链接与介绍文案"
                          value={newMatContent}
                          onChange={(e) => setNewMatContent(e.target.value)}
                        />
                      </div>
                      <div className="search-bar">
                        <div className="search-input-wrap">
                          <label htmlFor="mat-tags-input" className="visually-hidden">
                            适用场景标签
                          </label>
                          <input
                            id="mat-tags-input"
                            type="text"
                            className="text-input"
                            placeholder="场景关键词（用于对话自动匹配）：案例 报价 介绍 破冰"
                            value={newMatTags}
                            onChange={(e) => setNewMatTags(e.target.value)}
                          />
                        </div>
                        <button
                          type="submit"
                          className="btn btn-primary"
                          disabled={busyAction === "add-material"}
                        >
                          {busyAction === "add-material" ? "保存中" : "保存到随手资料库"}
                        </button>
                      </div>
                    </form>
                  </div>
                </details>

                {materials.length === 0 ? (
                  <section className="surface-card">
                    <h3 className="card-title">没有匹配的随手资料</h3>
                    <p className="body-copy">
                      在上方登记常用文档或扫描本地资料夹后，可在此秒搜并自动匹配到主动简报卡片中。
                    </p>
                  </section>
                ) : (
                  materials.map((asset) => (
                    <article
                      key={asset.asset_id}
                      className="surface-card"
                      data-testid="material-card"
                    >
                      <div className="card-header">
                        <h3 className="card-title">{asset.title}</h3>
                        <div className="meta-row">
                          <span className="tag-badge">
                            {asset.kind === "file"
                              ? "本地文件"
                              : asset.kind === "link"
                                ? "在线链接"
                                : "常用话术"}
                          </span>
                          <span className="mono muted-copy">已使用 {asset.use_count} 次</span>
                        </div>
                      </div>
                      {asset.file_path && <p className="mono muted-copy">{asset.file_path}</p>}
                      {asset.content_or_url && <p className="body-copy">{asset.content_or_url}</p>}
                      {asset.tags && <p className="muted-copy">匹配场景：{asset.tags}</p>}
                      <div className="card-footer">
                        {asset.kind === "file" && (
                          <>
                            <button
                              type="button"
                              className="btn btn-primary btn-compact"
                              disabled={busyAction === `stage-${asset.asset_id}`}
                              onClick={() => void handleStageMaterialSend(asset, "clipboard_file")}
                            >
                              装填文件（直接粘贴发送）
                            </button>
                            <button
                              type="button"
                              className="btn btn-compact"
                              disabled={busyAction === `stage-${asset.asset_id}`}
                              onClick={() => void handleStageMaterialSend(asset, "reveal_finder")}
                            >
                              <IconFolder size={16} />
                              <span>访达定位</span>
                            </button>
                          </>
                        )}
                        <button
                          type="button"
                          className={`btn btn-compact ${asset.kind !== "file" ? "btn-primary" : ""}`}
                          disabled={busyAction === `stage-${asset.asset_id}`}
                          onClick={() => void handleStageMaterialSend(asset, "copy_text")}
                        >
                          <IconCopy size={16} />
                          <span>复制内容与话术</span>
                        </button>
                        <button
                          type="button"
                          className="btn btn-compact danger-text"
                          onClick={() => void handleDeleteMaterial(asset.asset_id)}
                        >
                          删除
                        </button>
                      </div>
                    </article>
                  ))
                )}
              </>
            )}

            {tab === "channels" && channelSubView === "clusters" && (
              <>
                <div className="card-header">
                  <h2 className="card-title">过去 24 小时话题聚类卡片流</h2>
                  {vaultStatus?.vault_ready && activeSessionId.includes("@chatroom") && (
                    <button
                      type="button"
                      className="btn btn-primary btn-compact"
                      onClick={() => void handleSyncVaultHistory()}
                      disabled={busyAction === "vault-history"}
                    >
                      {busyAction === "vault-history" ? "同步中" : "拉取最新群聊记录"}
                    </button>
                  )}
                </div>

                {clusters.length === 0 ? (
                  <section className="surface-card">
                    <h3 className="card-title">该群近 24 小时暂无可聚合话题</h3>
                    <p className="body-copy">
                      捕获到新群聊发言后，将自动按主题折叠为 3–5 张结构化结论卡片。
                    </p>
                  </section>
                ) : (
                  clusters.map((card) => {
                    const isSelected = contextExpanded && selectedClusterId === card.cluster_id;
                    return (
                      <article
                        key={card.cluster_id}
                        className={`surface-card ${isSelected ? "card-selected" : ""}`}
                      >
                        <div className="card-header">
                          <h3 className="card-title">{card.topic_title}</h3>
                          <span className="mono muted-copy">
                            {formatClock(card.start_ts)}–{formatClock(card.end_ts)}
                          </span>
                        </div>

                        <p className="body-copy">{card.conclusion}</p>

                        <div className="meta-row">
                          <span>参与人：{card.participants.join("、")}</span>
                          <span className="mono">关联 {card.message_ids.length} 条原话</span>
                        </div>

                        {card.pending_decisions.length > 0 && (
                          <ul className="decision-box" aria-label="待拍板事项">
                            {card.pending_decisions.map((item, i) => (
                              <li key={`${card.cluster_id}-d-${i}`} className="decision-item">
                                <span className="status-dot" aria-hidden="true" />
                                <span>{item}</span>
                              </li>
                            ))}
                          </ul>
                        )}

                        <div className="card-footer">
                          <button
                            type="button"
                            className="btn btn-compact"
                            onClick={() => locateClusterContext(card)}
                          >
                            {isSelected ? "收起原话上下文" : "定位原话上下文"}
                          </button>
                          <button
                            type="button"
                            className="btn btn-compact"
                            onClick={() => void handleSyncInsight("topic", card.cluster_id, `${card.topic_title}\n${card.conclusion}`)}
                            disabled={busyAction === `sync-${card.cluster_id}`}
                          >
                            {busyAction === `sync-${card.cluster_id}` ? "同步中" : "预览并同步团队"}
                          </button>
                          <button
                            type="button"
                            className="btn btn-compact"
                            onClick={() => {
                              setTab("channels");
                              setChannelSubView("todos");
                              setContextExpanded(false);
                            }}
                          >
                            查看关联待办
                          </button>
                        </div>
                      </article>
                    );
                  })
                )}
              </>
            )}

            {tab === "memory" && memorySubView === "deep" && (
              <>
                <form
                  ref={pasteFormRef}
                  className="surface-card"
                  onSubmit={(e) => void handleAnalyzePaste(e)}
                  aria-labelledby={pasteFormTitleId}
                >
                  <div className="card-header">
                    <h2 id={pasteFormTitleId} className="card-title">
                      粘贴非结构化文本深析与事实定版
                    </h2>
                    <span className="muted-copy">微信议价 / 语音转写 / 手机备忘 / 审批导出</span>
                  </div>

                  <div className="field-group">
                    <label htmlFor={pasteChatId} className="field-label">
                      来源标题或群聊名称
                    </label>
                    <input
                      id={pasteChatId}
                      name="chat"
                      type="text"
                      maxLength={200}
                      className="text-input"
                      placeholder="例如：五金件报价群 / 李四手机备忘录 / 钉钉历史审批导出"
                      value={pasteChat}
                      onChange={(e) => setPasteChat(e.target.value)}
                    />
                  </div>

                  <div className="field-group">
                    <label htmlFor={pasteTextId} className="field-label">
                      待清洗原始文本（单次上限 12,000 字）
                    </label>
                    <textarea
                      ref={pasteTextRef}
                      id={pasteTextId}
                      name="text"
                      maxLength={12000}
                      className="textarea-input"
                      placeholder="粘贴多版本报价群记录、语音转文字或备忘录；按 Cmd/Ctrl + Enter 或点击下方按钮提取定版事实、拍板依据与冲突风险。"
                      value={pasteText}
                      onChange={(e) => setPasteText(e.target.value)}
                      onKeyDown={handlePasteTextareaKeyDown}
                    />
                  </div>

                  <div className="topbar-row">
                    <button
                      type="submit"
                      className="btn btn-primary"
                      disabled={busyAction === "analyze-paste"}
                    >
                      {busyAction === "analyze-paste" ? "提取保存中" : "提取事实台账并保存"}
                    </button>
                    {pasteStatus && (
                      <span role="status" aria-live="polite" className="muted-copy">
                        {pasteStatus}
                      </span>
                    )}
                  </div>
                </form>

                <section className="surface-card">
                  <div className="card-header">
                    <h2 className="card-title">本地深析台账记录</h2>
                    <span className="mono muted-copy">共 {entries.length} 条记录</span>
                  </div>
                  <search>
                    <form
                      className="search-bar"
                      onSubmit={(e) => {
                        e.preventDefault();
                        void loadArchiveEntries(archiveQuery);
                      }}
                    >
                      <div className="search-input-wrap">
                        <label htmlFor={archiveQueryId} className="visually-hidden">
                          检索本地深析台账
                        </label>
                        <input
                          id={archiveQueryId}
                          name="q"
                          type="search"
                          className="text-input"
                          placeholder="按客户、报价版本、金额、阻塞原因或责任人检索"
                          value={archiveQuery}
                          onChange={(e) => handleArchiveQueryChange(e.target.value)}
                        />
                      </div>
                      <button type="submit" className="btn">
                        <IconSearch size={16} />
                        <span>筛选记录</span>
                      </button>
                    </form>
                  </search>
                </section>

                {entries.length === 0 ? (
                  <section className="surface-card">
                    <h3 className="card-title">
                      {archiveQuery.trim() ? "没有匹配该关键词的台账记录" : "暂无深析台账记录"}
                    </h3>
                    <p className="body-copy">
                      在上方粘贴任意群聊、备忘或审批片段即可生成带定版事实与风险预警的结构化记录。
                    </p>
                  </section>
                ) : (
                  entries.map((entry) => {
                    const dp = entry.deep;
                    const isOpen = expandedEntryId === entry.id;
                    return (
                      <details
                        key={entry.id}
                        className="surface-card entry-details"
                        open={isOpen}
                        onToggle={(e) => {
                          const target = e.currentTarget;
                          if (target.open) {
                            setExpandedEntryId(entry.id);
                          } else if (expandedEntryId === entry.id) {
                            setExpandedEntryId(null);
                          }
                        }}
                      >
                        <summary className="entry-summary">
                          <div className="card-header">
                            <span className="card-title">{entry.chat || "未命名业务片段"}</span>
                            <span className="mono muted-copy">
                              {entry.created_at.replace("T", " ").slice(0, 16)}
                            </span>
                          </div>
                          <div className="meta-row">
                            <span className="tag-badge">{entryKindLabel(dp.kind)}</span>
                            <span className="mono">{entry.engine_source}</span>
                            <span>事实 {dp.facts.length}</span>
                            <span>卡点 {dp.problems.length}</span>
                            <span>风险 {dp.risks.length}</span>
                          </div>
                          <span className="entry-gist">{entry.summary}</span>
                        </summary>

                        <div className="entry-body">
                          {entry.warning && (
                            <p className="warning-note" role="alert">
                              {entry.warning}
                            </p>
                          )}

                          <div className="section-block">
                            <h3 className="section-heading">核心摘要</h3>
                            <p className="body-copy">{entry.summary}</p>
                          </div>

                          {dp.facts.length > 0 && (
                            <div className="section-block">
                              <h3 className="section-heading">关键事实与定版数据</h3>
                              <ul className="decision-box">
                                {dp.facts.map((fact, idx) => (
                                  <li key={`f-${entry.id}-${idx}`} className="decision-item">
                                    <span className="status-dot" aria-hidden="true" />
                                    <span>{fact}</span>
                                  </li>
                                ))}
                              </ul>
                            </div>
                          )}

                          {dp.risks.length > 0 && (
                            <div className="section-block">
                              <h3 className="section-heading">未决风险与冲突预警</h3>
                              <ul className="decision-box">
                                {dp.risks.map((risk, idx) => (
                                  <li key={`r-${entry.id}-${idx}`} className="decision-item">
                                    <span
                                      className="status-dot status-dot-warning"
                                      aria-hidden="true"
                                    />
                                    <span>{risk}</span>
                                  </li>
                                ))}
                              </ul>
                            </div>
                          )}

                          {dp.decisions.length > 0 && (
                            <div className="section-block">
                              <h3 className="section-heading">已拍板决策与依据</h3>
                              <ul className="decision-box">
                                {dp.decisions.map((item, idx) => (
                                  <li key={`dec-${entry.id}-${idx}`} className="decision-item">
                                    <span className="status-dot" aria-hidden="true" />
                                    <span>
                                      {item.decision}
                                      {item.reason ? `（依据：${item.reason}）` : ""}
                                    </span>
                                  </li>
                                ))}
                              </ul>
                            </div>
                          )}

                          {dp.problems.length > 0 && (
                            <div className="section-block">
                              <h3 className="section-heading">阻塞问题与根因</h3>
                              <ul className="decision-box">
                                {dp.problems.map((item, idx) => (
                                  <li key={`p-${entry.id}-${idx}`} className="decision-item">
                                    <span
                                      className="status-dot status-dot-warning"
                                      aria-hidden="true"
                                    />
                                    <span>
                                      {item.issue}
                                      {item.cause ? `（根因：${item.cause}）` : ""}
                                    </span>
                                  </li>
                                ))}
                              </ul>
                            </div>
                          )}

                          {dp.people.length > 0 && (
                            <div className="section-block">
                              <h3 className="section-heading">干系人与角色</h3>
                              <div className="meta-row">
                                {dp.people.map((person, idx) => (
                                  <span key={`pe-${entry.id}-${idx}`} className="tag-badge">
                                    {person.name}
                                    {person.role ? `（${person.role}）` : ""}
                                  </span>
                                ))}
                              </div>
                            </div>
                          )}

                          {dp.key_points.length > 0 && (
                            <div className="section-block">
                              <h3 className="section-heading">脉络要点</h3>
                              <ul className="decision-box">
                                {dp.key_points.map((pt, idx) => (
                                  <li key={`kp-${entry.id}-${idx}`} className="decision-item">
                                    <span className="status-dot" aria-hidden="true" />
                                    <span>{pt}</span>
                                  </li>
                                ))}
                              </ul>
                            </div>
                          )}

                          {dp.takeaways.length > 0 && (
                            <div className="section-block">
                              <h3 className="section-heading">复盘结论</h3>
                              <ul className="decision-box">
                                {dp.takeaways.map((tk, idx) => (
                                  <li key={`tk-${entry.id}-${idx}`} className="decision-item">
                                    <span className="status-dot" aria-hidden="true" />
                                    <span>{tk}</span>
                                  </li>
                                ))}
                              </ul>
                            </div>
                          )}

                          {entry.todos.length > 0 && (
                            <div className="section-block">
                              <div className="card-header">
                                <h3 className="section-heading">提取待办事项</h3>
                                <button
                                  type="button"
                                  className="btn btn-primary btn-compact"
                                  disabled={busyAction === `promote-${entry.id}`}
                                  onClick={() => void handlePromoteEntryTodos(entry.id)}
                                >
                                  {busyAction === `promote-${entry.id}`
                                    ? "转入中"
                                    : "转入行动待办看板"}
                                </button>
                              </div>
                              <ul className="decision-box">
                                {entry.todos.map((t, idx) => {
                                  const meta = [t.who, t.due].filter(Boolean).join(" / ");
                                  return (
                                    <li key={`td-${entry.id}-${idx}`} className="decision-item">
                                      <span className="status-dot" aria-hidden="true" />
                                      <span>
                                        {t.task}
                                        {meta ? `（${meta}）` : ""}
                                      </span>
                                    </li>
                                  );
                                })}
                              </ul>
                            </div>
                          )}

                          {entry.drafts.length > 0 && (
                            <div className="section-block">
                              <h3 className="section-heading">
                                人工核对回复建议（仅复制，绝不自动发送）
                              </h3>
                              <div className="form-stack">
                                {entry.drafts.map((draft, idx) => {
                                  const draftKey = `${entry.id}-${idx}`;
                                  return (
                                    <div key={draftKey} className="draft-box">
                                      <div className="draft-copy">
                                        <span className="field-label">{draft.tone}</span>
                                        <p className="body-copy">{draft.text}</p>
                                      </div>
                                      <button
                                        type="button"
                                        className="btn btn-compact"
                                        onClick={() => void handleCopyDraft(draftKey, draft.text)}
                                      >
                                        {copiedDraftKey === draftKey ? "已复制" : "复制回复"}
                                      </button>
                                    </div>
                                  );
                                })}
                              </div>
                            </div>
                          )}

                          {dp.tags.length > 0 && (
                            <div className="meta-row">
                              {dp.tags.map((tag) => (
                                <span key={`tag-${entry.id}-${tag}`} className="tag-badge">
                                  {tag}
                                </span>
                              ))}
                            </div>
                          )}

                          <details className="raw-details">
                            <summary className="raw-summary">查看原始粘贴文本</summary>
                            <pre className="raw-pre">{entry.raw}</pre>
                          </details>

                          {entry.crm_quote && (
                            <div className="meta-row">
                              <span className="snap-pill">
                                CRM 报价单 {entry.crm_quote.quote_no}
                              </span>
                              <span className="mono">
                                {entry.crm_quote.currency}{" "}
                                {Math.round(entry.crm_quote.final_total).toLocaleString("en-US")}
                              </span>
                              {entry.crm_quote.quotes_url && (
                                <a
                                  href={entry.crm_quote.quotes_url}
                                  target="_blank"
                                  rel="noopener noreferrer"
                                  className="btn btn-compact"
                                >
                                  查看报价台账
                                </a>
                              )}
                            </div>
                          )}

                          <div className="card-footer">
                            <button
                              type="button"
                              className="btn btn-primary btn-compact"
                              disabled={busyAction === `crm-quote-${entry.id}`}
                              onClick={() => void handleTriggerCrmQuote(entry)}
                            >
                              <IconSendExternal size={16} />
                              <span>
                                {busyAction === `crm-quote-${entry.id}`
                                  ? "报价生成中"
                                  : "生成 CRM 报价"}
                              </span>
                            </button>
                            <button
                              type="button"
                              className="btn btn-compact"
                              disabled={busyAction === `promote-mem-${entry.id}`}
                              onClick={() => void handlePromoteEntryToMemory(entry.id)}
                            >
                              {busyAction === `promote-mem-${entry.id}`
                                ? "沉淀中"
                                : "沉淀至长期记忆"}
                            </button>
                            <button
                              type="button"
                              className="btn btn-compact danger-text"
                              onClick={() => void handleDeleteEntry(entry.id)}
                            >
                              删除该记录
                            </button>
                          </div>
                        </div>
                      </details>
                    );
                  })
                )}
              </>
            )}

            {tab === "channels" && channelSubView === "todos" && (
              <>
                <div className="card-header">
                  <h2 className="card-title">提取的行动项与客情承诺</h2>
                  <span className="muted-copy">支持单键勾选、修订标题与一键外部同步</span>
                </div>

                {todos.length === 0 ? (
                  <section className="surface-card">
                    <h3 className="card-title">暂无待跟进行动项</h3>
                    <p className="body-copy">
                      包含报价金额、时间节点、交付承诺或点名提及的消息会自动生成待办条目。
                    </p>
                  </section>
                ) : (
                  todos.map((todo) => (
                    <article key={todo.todo_id} className="surface-card">
                      <div className="todo-row">
                        <label className="checkbox-label">
                          <input
                            type="checkbox"
                            className="checkbox-input"
                            checked={todo.completed}
                            onChange={() => void handleToggleTodo(todo)}
                            aria-label={`标记完成：${todo.title}`}
                          />
                          <span className="visually-hidden">完成状态</span>
                        </label>

                        <div className="todo-main">
                          {editingTodoId === todo.todo_id ? (
                            <div className="topbar-row">
                              <input
                                type="text"
                                className="text-input"
                                value={editingTodoTitle}
                                onChange={(e) => setEditingTodoTitle(e.target.value)}
                                aria-label="编辑待办标题"
                              />
                              <button
                                type="button"
                                className="btn btn-primary btn-compact"
                                onClick={() => void handleSaveTodoTitle(todo.todo_id)}
                              >
                                保存标题
                              </button>
                              <button
                                type="button"
                                className="btn btn-compact"
                                onClick={() => setEditingTodoId(null)}
                              >
                                取消
                              </button>
                            </div>
                          ) : (
                            <p className={`body-copy ${todo.completed ? "todo-done-text" : ""}`}>
                              {todo.title}
                            </p>
                          )}

                          <div className="meta-row">
                            <span className="tag-badge">{categoryLabel(todo.category)}</span>
                            {todo.due_hint && <span>节点：{todo.due_hint}</span>}
                            {todo.amount_hint && <span className="mono">金额：{todo.amount_hint}</span>}
                            {todo.pushed_targets.map((target) => (
                              <span key={target} className="snap-pill">
                                已同步{target}
                              </span>
                            ))}
                          </div>
                        </div>
                      </div>

                      <div className="card-footer">
                        <button
                          type="button"
                          className="btn btn-primary btn-compact"
                          onClick={() => void handlePushTodo(todo.todo_id, "feishu")}
                          disabled={busyAction === `push-${todo.todo_id}-feishu`}
                        >
                          <IconSendExternal size={16} />
                          <span>推送飞书</span>
                        </button>
                        <button
                          type="button"
                          className="btn btn-compact"
                          onClick={() => void handlePushTodo(todo.todo_id, "wecom")}
                          disabled={busyAction === `push-${todo.todo_id}-wecom`}
                        >
                          <span>推送企微</span>
                        </button>
                        <button
                          type="button"
                          className="btn btn-compact"
                          onClick={() => void handlePushTodo(todo.todo_id, "dingtalk")}
                          disabled={busyAction === `push-${todo.todo_id}-dingtalk`}
                        >
                          <span>推送钉钉</span>
                        </button>
                        <button
                          type="button"
                          className="btn btn-compact"
                          onClick={() => void handlePushTodo(todo.todo_id, "notion")}
                          disabled={busyAction === `push-${todo.todo_id}-notion`}
                        >
                          <IconSendExternal size={16} />
                          <span>推送 Notion</span>
                        </button>
                        <button
                          type="button"
                          className="btn btn-compact"
                          onClick={() => void handleExportTodoIcs(todo.todo_id)}
                          disabled={busyAction === `ics-${todo.todo_id}`}
                        >
                          <span>{busyAction === `ics-${todo.todo_id}` ? "导出中" : "加入日历"}</span>
                        </button>
                        <button
                          type="button"
                          className="btn btn-compact"
                          onClick={() => void handleSyncInsight("action", todo.todo_id, `${todo.title}\n${todo.due_hint || ""}`)}
                          disabled={busyAction === `sync-${todo.todo_id}`}
                        >
                          {busyAction === `sync-${todo.todo_id}` ? "同步中" : "预览并同步团队"}
                        </button>
                        <button
                          type="button"
                          className="btn btn-compact"
                          onClick={() => {
                            setEditingTodoId(todo.todo_id);
                            setEditingTodoTitle(todo.title);
                          }}
                        >
                          编辑
                        </button>
                        <button
                          type="button"
                          className="btn btn-compact"
                          onClick={() => void handleDeleteTodo(todo.todo_id)}
                        >
                          删除误报
                        </button>
                      </div>
                    </article>
                  ))
                )}
              </>
            )}

            {tab === "memory" && memorySubView === "search" && (
              <section className="surface-card">
                <div className="card-header">
                  <h2 className="card-title">跨群自然语言与关键词混合检索</h2>
                  {searchChannelId && (
                    <button
                      type="button"
                      className="btn btn-compact"
                      onClick={() => {
                        setSearchChannelId("");
                        void handleRunHybridSearch(undefined, "");
                      }}
                    >
                      当前仅搜 #
                      {channels.find((c) => c.channel_id === searchChannelId)?.display_name ??
                        searchChannelId}{" "}
                      · 切回全白名单
                    </button>
                  )}
                </div>
                <form className="search-bar" onSubmit={(e) => void handleRunHybridSearch(e)}>
                  <div className="search-input-wrap">
                    <label htmlFor="hybrid-search-input" className="visually-hidden">
                      输入中英文关键词或自然语言问题
                    </label>
                    <input
                      id="hybrid-search-input"
                      ref={searchInputRef}
                      type="search"
                      className="text-input"
                      value={searchQuery}
                      onChange={(e) => setSearchQuery(e.target.value)}
                      placeholder="例如：上周张总宁波港不锈钢铰链报价"
                    />
                  </div>
                  <button
                    type="submit"
                    className="btn btn-primary"
                    disabled={busyAction === "search"}
                  >
                    <IconSearch size={16} />
                    <span>检索原话</span>
                  </button>
                </form>

                {searchResult && (
                  <>
                    <div className="meta-row">
                      <span>分词结果：{searchResult.segmented_query || "无"}</span>
                      <span className="mono">
                        耗时 {searchResult.elapsed_ms} ms / 共检索 {searchResult.total_indexed} 条白名单语料
                      </span>
                    </div>

                    {searchResult.hits.length === 0 ? (
                      <p className="muted-copy">未召回匹配原话，请尝试更换人名、品类或时间关键词。</p>
                    ) : (
                      <ul className="form-stack">
                        {searchResult.hits.map((hit) => {
                          const degText = degradationLabel(hit.message.degradation);
                          return (
                            <li key={hit.message.message_id} className="msg-item">
                              <div className="card-header">
                                <span className="field-label">
                                  {hit.message.sender_name}（{hit.message.session_title}）
                                </span>
                                <span className="mono muted-copy">
                                  综合分 {hit.rrf_score} / 词匹配 {hit.bm25_rank ?? "-"} / 语义 {hit.vector_rank ?? "-"}
                                </span>
                              </div>
                              <p className="body-copy">{hit.matched_snippet}</p>
                              {degText && (
                                <div>
                                  <span className="tag-badge tag-warning">{degText}</span>
                                </div>
                              )}
                            </li>
                          );
                        })}
                      </ul>
                    )}
                  </>
                )}
              </section>
            )}
          </div>

          {showContextDrawer && (
            <aside className="context-column" aria-label="关联原话上下文">
              <section className="surface-card">
                <div className="card-header">
                  <h2 className="card-title">关联原话上下文核对</h2>
                  <button
                    type="button"
                    className="btn btn-compact"
                    onClick={() => setContextExpanded(false)}
                  >
                    收起原话
                  </button>
                </div>
                <p className="muted-copy">
                  仅展示本张主题卡片命中的原始发言记录；语音、引用、合并转发与图片均按只读规范标注。
                </p>

                <ul className="scroll-list">
                  {scopedMessages.map((m) => {
                    const degText = degradationLabel(m.degradation);
                    return (
                      <li key={m.message_id} className="msg-item msg-highlighted">
                        <div className="card-header">
                          <span className="field-label">{m.sender_name}</span>
                          <span className="mono muted-copy">{formatClock(m.timestamp)}</span>
                        </div>
                        <p className="body-copy">{m.display_text}</p>
                        {degText && (
                          <div>
                            <span className="tag-badge tag-warning">{degText}</span>
                          </div>
                        )}
                      </li>
                    );
                  })}
                </ul>
              </section>
            </aside>
          )}
        </main>
      )}

      {/* 原生模态框 1：本地隐私、BYO-Key 模型、索引维护与外部连接器设置 */}
      <dialog
        ref={settingsDialogRef}
        className="modal-sheet"
        closedby="any"
        aria-labelledby={settingsTitleId}
      >
        <div className="modal-header">
          <h2 id={settingsTitleId} className="modal-title">
            隐私白名单、模型与外部连接器设置
          </h2>
          <button
            type="button"
            className="btn btn-compact"
            aria-label="关闭设置弹窗"
            onClick={() => settingsDialogRef.current?.close()}
          >
            <IconClose size={16} />
          </button>
        </div>

        {settings && (
          <form className="modal-body" onSubmit={(e) => void handleSaveSettings(e)}>
            <div className="field-group">
              <label htmlFor="ingestion-mode-select" className="field-label">
                只读数据接入方式
              </label>
              <span className="field-hint">
                默认读取本机已授权的微信只读快照，未勾选白名单的会话绝不读取；也可切换为屏幕视觉 OCR 模式。
              </span>
              <div className="select-wrap">
                <select
                  id="ingestion-mode-select"
                  className="select-control"
                  value={settings.ingestion_mode}
                  onChange={(e) =>
                    setSettings({
                      ...settings,
                      ingestion_mode: e.target.value as AppSettings["ingestion_mode"],
                    })
                  }
                >
                  <option value="wechat_vault">本机微信只读数据底座（默认推荐）</option>
                  <option value="visual_ocr">屏幕视觉 OCR 零侵入模式</option>
                  <option value="local_staging">本地只读消息暂存目录监听</option>
                  <option value="external_mcp">外部标准只读 MCP 服务接入</option>
                </select>
                <IconChevronDown size={16} className="select-chevron" />
              </div>
            </div>

            <div className="field-group">
              <label htmlFor="vault-cli-input" className="field-label">
                本地只读数据源命令路径
              </label>
              <span className="field-hint">
                保持默认即可连接本机已就绪的只读查询命令，原始数据库留在系统受保护目录。
              </span>
              <input
                id="vault-cli-input"
                type="text"
                required
                className="text-input mono"
                value={settings.vault_cli_path}
                onChange={(e) => setSettings({ ...settings, vault_cli_path: e.target.value })}
              />
            </div>

            <div className="field-group">
              <label htmlFor="theme-select" className="field-label">
                界面外观配色
              </label>
              <div className="select-wrap">
                <select
                  id="theme-select"
                  className="select-control"
                  value={themePref}
                  onChange={(e) => setThemePref(e.target.value as "system" | "light" | "dark")}
                >
                  <option value="system">跟随操作系统外观（默认）</option>
                  <option value="light">浅色检视器外观</option>
                  <option value="dark">深色检视器外观</option>
                </select>
                <IconChevronDown size={16} className="select-chevron" />
              </div>
            </div>

            <div className="msg-item msg-highlighted">
              <div className="card-header">
                <span className="field-label">开源自托管与 WeSlack Cloud 托管方案</span>
                <span className="snap-pill">{CLOUD_CATALOG.plans[0]?.badge}</span>
              </div>
              <p className="muted-copy">
                本机开源核心永久免费；若希望免配 API Key、使用端到端加密手机端待办同步与飞书 Notion 官方一键授权，可查看云托管方案。
              </p>
              <div className="topbar-row">
                <button
                  type="button"
                  className="btn btn-compact"
                  onClick={() => {
                    settingsDialogRef.current?.close();
                    cloudDialogRef.current?.showModal();
                  }}
                >
                  查看开源与云托管方案
                </button>
              </div>
            </div>

            {providerDraft && providerSettings && (
              <fieldset ref={providerFieldsetRef} className="provider-fieldset">
                <legend className="field-label">推理模型与数据流向（三选一）</legend>
                <span className="field-hint">
                  密钥仅以本机私密权限保存在个人目录，浏览器永远不会回读明文；密码框留空保存将保留原密钥。
                </span>
                {(["local", "byok", "cloud"] as ProviderSlotId[]).map((slotId) => {
                  const meta = PROVIDER_META[slotId];
                  const draft = providerDraft.providers[slotId];
                  const savedInfo = providerSettings.providers[slotId];
                  const isActive = providerDraft.active === slotId;
                  return (
                    <div
                      key={slotId}
                      className={`provider-card ${isActive ? "provider-card-active" : ""}`}
                    >
                      <label className="radio-label">
                        <input
                          type="radio"
                          name="active_provider"
                          className="radio-input"
                          value={slotId}
                          checked={isActive}
                          onChange={() =>
                            setProviderDraft({ ...providerDraft, active: slotId })
                          }
                        />
                        <span>{meta.title}</span>
                      </label>
                      <span className="field-hint">{meta.hint}</span>

                      {providerPresets.filter((p) => p.slot === slotId).length > 0 && (
                        <div className="preset-chip-strip" data-testid={`presets-${slotId}`}>
                          <span className="field-label">一键预设：</span>
                          {providerPresets
                            .filter((p) => p.slot === slotId)
                            .map((preset) => (
                              <button
                                key={preset.preset_id}
                                type="button"
                                className="btn btn-compact"
                                title={`${preset.base_url || "内置规则引擎"} · ${preset.default_model}`}
                                onClick={() => applyProviderPreset(preset)}
                              >
                                {preset.label}
                              </button>
                            ))}
                        </div>
                      )}

                      {slotId === "local" && (
                        <div className="field-group">
                          <label htmlFor="prov-proto-local" className="field-label">
                            本机回环接口协议
                          </label>
                          <div className="select-wrap">
                            <select
                              id="prov-proto-local"
                              className="select-control"
                              value={draft.type}
                              onChange={(e) =>
                                setProviderDraft({
                                  ...providerDraft,
                                  providers: {
                                    ...providerDraft.providers,
                                    local: {
                                      ...draft,
                                      type: e.target.value as ProviderProtocol,
                                    },
                                  },
                                })
                              }
                            >
                              <option value="ollama">本机原生接口（/api/chat）</option>
                              <option value="openai">
                                OpenAI 兼容回环（LM Studio / llama.cpp / vLLM / Magpie）
                              </option>
                            </select>
                            <IconChevronDown size={16} className="select-chevron" />
                          </div>
                        </div>
                      )}

                      <div className="field-group">
                        <label htmlFor={`prov-url-${slotId}`} className="field-label">
                          接口地址
                        </label>
                        <input
                          id={`prov-url-${slotId}`}
                          name={`provider_${slotId}_base_url`}
                          type="url"
                          autoCorrect="off"
                          autoCapitalize="none"
                          spellCheck={false}
                          className="text-input mono"
                          placeholder={meta.urlPlaceholder}
                          value={draft.base_url}
                          onChange={(e) =>
                            setProviderDraft({
                              ...providerDraft,
                              providers: {
                                ...providerDraft.providers,
                                [slotId]: { ...draft, base_url: e.target.value },
                              },
                            })
                          }
                        />
                      </div>

                      <div className="field-group">
                        <label htmlFor={`prov-model-${slotId}`} className="field-label">
                          模型名称
                        </label>
                        <input
                          id={`prov-model-${slotId}`}
                          name={`provider_${slotId}_model`}
                          type="text"
                          autoCorrect="off"
                          autoCapitalize="none"
                          spellCheck={false}
                          className="text-input mono"
                          placeholder={meta.modelPlaceholder}
                          value={draft.model}
                          onChange={(e) =>
                            setProviderDraft({
                              ...providerDraft,
                              providers: {
                                ...providerDraft.providers,
                                [slotId]: { ...draft, model: e.target.value },
                              },
                            })
                          }
                        />
                      </div>

                      {slotId !== "local" && (
                        <>
                          <div className="field-group">
                            <div className="card-header">
                              <label htmlFor={`prov-key-${slotId}`} className="field-label">
                                {slotId === "cloud" ? "托管访问令牌" : "接口密钥（API Key）"}
                              </label>
                              {savedInfo.has_saved_key && !draft.clear_key && (
                                <button
                                  type="button"
                                  className="btn btn-compact"
                                  onClick={() =>
                                    setProviderDraft({
                                      ...providerDraft,
                                      providers: {
                                        ...providerDraft.providers,
                                        [slotId]: { ...draft, api_key: "", clear_key: true },
                                      },
                                    })
                                  }
                                >
                                  清除已存密钥
                                </button>
                              )}
                            </div>
                            <input
                              id={`prov-key-${slotId}`}
                              name={`provider_${slotId}_api_key`}
                              type="password"
                              autoComplete="new-password"
                              spellCheck={false}
                              className="text-input mono"
                              placeholder={
                                draft.clear_key
                                  ? "保存后将清除已存密钥"
                                  : savedInfo.has_saved_key
                                    ? "已保存密钥（留空保持不变）"
                                    : "粘贴密钥，或留空读取下方环境变量"
                              }
                              value={draft.api_key}
                              onChange={(e) =>
                                setProviderDraft({
                                  ...providerDraft,
                                  providers: {
                                    ...providerDraft.providers,
                                    [slotId]: {
                                      ...draft,
                                      api_key: e.target.value,
                                      clear_key: false,
                                    },
                                  },
                                })
                              }
                            />
                          </div>

                          <div className="field-group">
                            <label htmlFor={`prov-env-${slotId}`} className="field-label">
                              备用密钥环境变量名
                            </label>
                            <input
                              id={`prov-env-${slotId}`}
                              name={`provider_${slotId}_api_key_env`}
                              type="text"
                              autoCorrect="off"
                              autoCapitalize="none"
                              spellCheck={false}
                              className="text-input mono"
                              value={draft.api_key_env}
                              onChange={(e) =>
                                setProviderDraft({
                                  ...providerDraft,
                                  providers: {
                                    ...providerDraft.providers,
                                    [slotId]: { ...draft, api_key_env: e.target.value },
                                  },
                                })
                              }
                            />
                          </div>
                        </>
                      )}
                    </div>
                  );
                })}
              </fieldset>
            )}

            {providerDraft && providerSettings && (
              <fieldset className="provider-fieldset">
                <legend className="field-label">CRM 自动报价连接器（事件驱动）</legend>
                <span className="field-hint">
                  仅发送本地脱敏后的结构化需求事实（不含原始聊天文本），自动同步至企业客户管理系统生成正式报价单；访问密钥仅以本机私密权限保存，绝不随代码同步。
                </span>
                <div className="provider-card">
                  <div className="field-group">
                    <label htmlFor="crm-quote-endpoint" className="field-label">
                      CRM 自动报价事件接口地址
                    </label>
                    <input
                      id="crm-quote-endpoint"
                      type="url"
                      autoCorrect="off"
                      autoCapitalize="none"
                      spellCheck={false}
                      className="text-input mono"
                      placeholder="https://console.paibaowork.com/api/crm/events/weslack"
                      value={providerDraft.crm_connector.endpoint_url}
                      onChange={(e) =>
                        setProviderDraft({
                          ...providerDraft,
                          crm_connector: {
                            ...providerDraft.crm_connector,
                            endpoint_url: e.target.value,
                          },
                        })
                      }
                    />
                  </div>
                  <div className="field-group">
                    <label htmlFor="crm-quote-tenant" className="field-label">
                      目标工作区 ID（可选）
                    </label>
                    <input
                      id="crm-quote-tenant"
                      type="text"
                      autoCorrect="off"
                      autoCapitalize="none"
                      spellCheck={false}
                      className="text-input mono"
                      placeholder="留空按令牌默认所属工作区入账"
                      value={providerDraft.crm_connector.tenant_id}
                      onChange={(e) =>
                        setProviderDraft({
                          ...providerDraft,
                          crm_connector: {
                            ...providerDraft.crm_connector,
                            tenant_id: e.target.value,
                          },
                        })
                      }
                    />
                  </div>
                  <div className="field-group">
                    <div className="card-header">
                      <label htmlFor="crm-quote-auth" className="field-label">
                        CRM 访问密钥（仅保存在本机）
                      </label>
                      {providerSettings.crm_connector?.has_saved_auth &&
                        !providerDraft.crm_connector.clear_auth && (
                          <button
                            type="button"
                            className="btn btn-compact"
                            onClick={() =>
                              setProviderDraft({
                                ...providerDraft,
                                crm_connector: {
                                  ...providerDraft.crm_connector,
                                  auth_credential: "",
                                  clear_auth: true,
                                },
                              })
                            }
                          >
                            清除已存凭证
                          </button>
                        )}
                    </div>
                    <input
                      id="crm-quote-auth"
                      type="password"
                      autoComplete="new-password"
                      spellCheck={false}
                      className="text-input mono"
                      placeholder={
                        providerDraft.crm_connector.clear_auth
                          ? "保存后将清除已存凭证"
                          : providerSettings.crm_connector?.has_saved_auth
                            ? "已保存凭证（留空保持不变）"
                            : "粘贴访问凭证，或留空读取下方环境变量"
                      }
                      value={providerDraft.crm_connector.auth_credential}
                      onChange={(e) =>
                        setProviderDraft({
                          ...providerDraft,
                          crm_connector: {
                            ...providerDraft.crm_connector,
                            auth_credential: e.target.value,
                            clear_auth: false,
                          },
                        })
                      }
                    />
                  </div>
                  <div className="field-group">
                    <label htmlFor="crm-quote-env" className="field-label">
                      备用凭证环境变量名
                    </label>
                    <input
                      id="crm-quote-env"
                      type="text"
                      autoCorrect="off"
                      autoCapitalize="none"
                      spellCheck={false}
                      className="text-input mono"
                      value={providerDraft.crm_connector.auth_env}
                      onChange={(e) =>
                        setProviderDraft({
                          ...providerDraft,
                          crm_connector: {
                            ...providerDraft.crm_connector,
                            auth_env: e.target.value,
                          },
                        })
                      }
                    />
                  </div>
                </div>
              </fieldset>
            )}

            <div className="field-group">
              <label htmlFor={dimInputId} className="field-label">
                本地检索库向量维度与索引维护
              </label>
              <span id={`${dimInputId}-hint`} className="field-hint">
                切换嵌入模型维度后，点击「按该维度重建向量索引」即可对齐本地检索库（范围 8–4096）。
              </span>
              <div className="topbar-row">
                <div className="search-input-wrap">
                  <input
                    id={dimInputId}
                    type="number"
                    min={8}
                    max={4096}
                    required
                    className="text-input mono"
                    value={settings.embedding_dim}
                    aria-describedby={`${dimInputId}-hint`}
                    data-error={dimErrId}
                    onChange={(e) =>
                      setSettings({
                        ...settings,
                        embedding_dim: Number(e.target.value) || 64,
                      })
                    }
                  />
                  <div id={dimErrId} className="field-error">
                    <IconAlert size={16} />
                    <span>请输入 8 至 4096 之间的整数向量维度。</span>
                  </div>
                </div>
                <button
                  type="button"
                  className="btn btn-compact"
                  disabled={busyAction === "rebuild-vec"}
                  onClick={() => void handleRebuildVectors()}
                >
                  {busyAction === "rebuild-vec" ? "重建中" : "按该维度重建向量索引"}
                </button>
              </div>
            </div>

            <div className="field-group">
              <label htmlFor={feishuInputId} className="field-label">
                飞书多维表格 / 机器人 Webhook 地址（可选）
              </label>
              <span id={`${feishuInputId}-hint`} className="field-hint">
                留空时点击推送执行本地字段映射预览；填入 https://open.feishu.cn/... 后执行真实投递。
              </span>
              <input
                id={feishuInputId}
                type="url"
                className="text-input"
                placeholder="https://open.feishu.cn/open-apis/bot/v2/hook/..."
                value={settings.feishu_webhook_url}
                aria-describedby={`${feishuInputId}-hint`}
                data-error={feishuErrId}
                onChange={(e) => setSettings({ ...settings, feishu_webhook_url: e.target.value })}
              />
              <div id={feishuErrId} className="field-error">
                <IconAlert size={16} />
                <span>请输入合法的 https:// 飞书 Webhook 地址，或留空使用预览模式。</span>
              </div>
            </div>

            <div className="field-group">
              <label htmlFor={notionInputId} className="field-label">
                Notion 数据库 Webhook 地址（可选）
              </label>
              <span id={`${notionInputId}-hint`} className="field-hint">
                留空时点击「推送 Notion」执行本地属性映射预览；填入 https://... 后执行真实同步。
              </span>
              <input
                id={notionInputId}
                type="url"
                className="text-input"
                placeholder="https://api.notion.com/v1/pages 或自动化 Webhook 地址"
                value={settings.notion_webhook_url}
                aria-describedby={`${notionInputId}-hint`}
                data-error={notionErrId}
                onChange={(e) => setSettings({ ...settings, notion_webhook_url: e.target.value })}
              />
              <div id={notionErrId} className="field-error">
                <IconAlert size={16} />
                <span>请输入合法的 https:// Notion 连接器地址，或留空使用预览模式。</span>
              </div>
            </div>

            <div className="field-group">
              <label htmlFor="wecom-webhook-input" className="field-label">
                企业微信群机器人 Webhook 地址（可选）
              </label>
              <span className="field-hint">
                留空时点击「推送企微」或「推企微」执行本地载荷预览；填入 https://qyapi.weixin.qq.com/... 后执行真实投递。
              </span>
              <input
                id="wecom-webhook-input"
                type="url"
                className="text-input"
                placeholder="https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=..."
                value={settings.wecom_webhook_url ?? ""}
                onChange={(e) => setSettings({ ...settings, wecom_webhook_url: e.target.value })}
              />
            </div>

            <div className="field-group">
              <label htmlFor="dingtalk-webhook-input" className="field-label">
                钉钉自定义机器人 Webhook 地址（可选）
              </label>
              <span className="field-hint">
                留空时点击「推送钉钉」或「推钉钉」执行本地载荷预览；填入 https://oapi.dingtalk.com/... 后执行真实投递。
              </span>
              <input
                id="dingtalk-webhook-input"
                type="url"
                className="text-input"
                placeholder="https://oapi.dingtalk.com/robot/send?access_token=..."
                value={settings.dingtalk_webhook_url ?? ""}
                onChange={(e) =>
                  setSettings({ ...settings, dingtalk_webhook_url: e.target.value })
                }
              />
            </div>

            {proactiveSettings && (
              <fieldset className="provider-fieldset">
                <legend className="field-label">常驻守护、定时提醒与免打扰护栏</legend>
                <span className="field-hint">
                  关闭主窗口后自动驻留菜单栏/系统托盘持续巡检，合盖休眠唤醒时自动合并补发到期提醒。
                </span>
                <div className="provider-card">
                  <label className="checkbox-label">
                    <input
                      type="checkbox"
                      className="checkbox-input"
                      checked={proactiveSettings.daemon_enabled}
                      onChange={(e) =>
                        setProactiveSettings({
                          ...proactiveSettings,
                          daemon_enabled: e.target.checked,
                        })
                      }
                    />
                    <span>开启后台常驻增量巡检与双向防漏单守护</span>
                  </label>
                  <label className="checkbox-label">
                    <input
                      type="checkbox"
                      className="checkbox-input"
                      checked={proactiveSettings.desktop_notifications}
                      onChange={(e) =>
                        setProactiveSettings({
                          ...proactiveSettings,
                          desktop_notifications: e.target.checked,
                        })
                      }
                    />
                    <span>到点弹出操作系统原生提醒通知</span>
                  </label>
                  <label className="checkbox-label">
                    <input
                      type="checkbox"
                      className="checkbox-input"
                      checked={proactiveSettings.autostart_enabled}
                      onChange={(e) =>
                        setProactiveSettings({
                          ...proactiveSettings,
                          autostart_enabled: e.target.checked,
                        })
                      }
                    />
                    <span>登录系统时自动后台常驻守护（LaunchAgent）</span>
                  </label>
                  <label className="checkbox-label">
                    <input
                      type="checkbox"
                      className="checkbox-input"
                      checked={proactiveSettings.family_bypass_quiet_hours}
                      onChange={(e) =>
                        setProactiveSettings({
                          ...proactiveSettings,
                          family_bypass_quiet_hours: e.target.checked,
                        })
                      }
                    />
                    <span>「家人与至亲」紧急消息允许穿透夜间免打扰</span>
                  </label>
                  <div className="inline-form-grid">
                    <div className="field-group">
                      <label htmlFor="quiet-start-input" className="field-label">
                        免打扰开始时刻
                      </label>
                      <input
                        id="quiet-start-input"
                        type="text"
                        className="text-input mono"
                        value={proactiveSettings.quiet_hours_start}
                        onChange={(e) =>
                          setProactiveSettings({
                            ...proactiveSettings,
                            quiet_hours_start: e.target.value,
                          })
                        }
                      />
                    </div>
                    <div className="field-group">
                      <label htmlFor="quiet-end-input" className="field-label">
                        免打扰结束时刻
                      </label>
                      <input
                        id="quiet-end-input"
                        type="text"
                        className="text-input mono"
                        value={proactiveSettings.quiet_hours_end}
                        onChange={(e) =>
                          setProactiveSettings({
                            ...proactiveSettings,
                            quiet_hours_end: e.target.value,
                          })
                        }
                      />
                    </div>
                  </div>
                  <div className="inline-form-grid">
                    <div className="field-group">
                      <label htmlFor="morning-brief-input" className="field-label">
                        每日晨报时刻
                      </label>
                      <input
                        id="morning-brief-input"
                        type="text"
                        className="text-input mono"
                        value={proactiveSettings.morning_brief_time}
                        onChange={(e) =>
                          setProactiveSettings({
                            ...proactiveSettings,
                            morning_brief_time: e.target.value,
                          })
                        }
                      />
                    </div>
                    <div className="field-group">
                      <label htmlFor="customer-sla-input" className="field-label">
                        客户未回预警（分钟）
                      </label>
                      <input
                        id="customer-sla-input"
                        type="number"
                        min={5}
                        max={480}
                        className="text-input mono"
                        value={proactiveSettings.customer_sla_minutes}
                        onChange={(e) =>
                          setProactiveSettings({
                            ...proactiveSettings,
                            customer_sla_minutes: Number(e.target.value) || 30,
                          })
                        }
                      />
                    </div>
                  </div>
                  <div className="field-group">
                    <label htmlFor="mobile-alert-hook" className="field-label">
                      离席手机紧急提醒 Webhook（可选：飞书 / 企微机器人）
                    </label>
                    <input
                      id="mobile-alert-hook"
                      type="url"
                      className="text-input"
                      placeholder="https://open.feishu.cn/open-apis/bot/v2/hook/..."
                      value={proactiveSettings.mobile_alert_webhook_url}
                      onChange={(e) =>
                        setProactiveSettings({
                          ...proactiveSettings,
                          mobile_alert_webhook_url: e.target.value,
                        })
                      }
                    />
                  </div>
                </div>
              </fieldset>
            )}

            <div className="field-group">
              <span className="field-label">会话只读监听白名单</span>
              <span className="field-hint">
                未勾选群聊绝不写入索引，也绝不参与摘要推理。共 {sessions.length} 个会话
                {sessions.length > filteredSettingsSessions.length
                  ? `，当前显示 ${filteredSettingsSessions.length} 个（用搜索缩小范围）`
                  : ""}
                。
              </span>
              <button
                type="button"
                className="btn btn-compact"
                onClick={() => void handleApplyDenoiseAll()}
                disabled={busyAction === "denoise-all"}
              >
                {busyAction === "denoise-all" ? "开启中" : "全量降噪（跳过家人私密）"}
              </button>
              <button
                type="button"
                className="btn btn-compact"
                onClick={() => {
                  window.localStorage.removeItem("weslack_onboarded_v1");
                  setOnboarded(false);
                  setOnboardingStep(0);
                  setOnboardingSelected(new Set());
                }}
              >
                重新播放新手引导
              </button>
              <input
                type="text"
                className="text-input"
                placeholder="搜索会话名称"
                value={settingsSessionQuery}
                onChange={(e) => setSettingsSessionQuery(e.target.value)}
                aria-label="搜索会话名称"
              />
              {filteredSettingsSessions.map((s) => (
                <label key={s.session_id} className="checkbox-label">
                  <input
                    type="checkbox"
                    className="checkbox-input"
                    checked={s.whitelisted}
                    onChange={async (e) => {
                      const nextVal = e.target.checked;
                      const wl = await callBackendRpc<{ sessions: ChatSession[] }>(
                        "set_session_whitelist",
                        { session_id: s.session_id, whitelisted: nextVal },
                      );
                      if (wl.ok) {
                        setSessions(wl.data.sessions);
                      }
                    }}
                  />
                  <span>{s.title}</span>
                </label>
              ))}
            </div>

            <div className="modal-footer">
              <button
                type="button"
                className="btn"
                onClick={() => settingsDialogRef.current?.close()}
              >
                取消
              </button>
              <button
                type="submit"
                className="btn btn-primary"
                disabled={busyAction === "save-settings"}
              >
                保存本地配置
              </button>
            </div>
          </form>
        )}
      </dialog>

      {/* 原生模态框 2：中英双语自助帮助与错误码速查 */}
      <dialog
        ref={helpDialogRef}
        className="modal-sheet"
        closedby="any"
        aria-labelledby={helpTitleId}
      >
        <div className="modal-header">
          <h2 id={helpTitleId} className="modal-title">
            {helpBundle.heading}
          </h2>
          <div className="topbar-row">
            <button
              type="button"
              className={`btn btn-compact ${helpLang === "zh" ? "btn-primary" : ""}`}
              onClick={() => setHelpLang("zh")}
            >
              中文
            </button>
            <button
              type="button"
              className={`btn btn-compact ${helpLang === "en" ? "btn-primary" : ""}`}
              onClick={() => setHelpLang("en")}
            >
              EN
            </button>
            <button
              type="button"
              className="btn btn-compact"
              aria-label="关闭帮助弹窗"
              onClick={() => helpDialogRef.current?.close()}
            >
              <IconClose size={16} />
            </button>
          </div>
        </div>

        <div className="modal-body">
          <p className="body-copy">{helpBundle.intro}</p>
          <ol className="decision-box">
            {helpBundle.quickSteps.map((step, idx) => (
              <li key={idx} className="decision-item">
                <span className="status-dot" aria-hidden="true" />
                <span>{step}</span>
              </li>
            ))}
          </ol>

          <h3 className="card-title">{helpBundle.errorsHeading}</h3>
          <div className="form-stack">
            {helpBundle.articles.map((art) => (
              <div key={art.code} className="msg-item">
                <div className="card-header">
                  <span className="field-label">{art.title}</span>
                  <code>{art.code}</code>
                </div>
                <p className="muted-copy">{art.fix}</p>
              </div>
            ))}
          </div>
        </div>

        <div className="modal-footer">
          <button
            type="button"
            className="btn"
            onClick={() => {
              helpDialogRef.current?.close();
              cloudDialogRef.current?.showModal();
            }}
          >
            {helpLang === "zh" ? "开源与云托管方案" : "OSS & Cloud Plans"}
          </button>
          <button
            type="button"
            className="btn btn-primary"
            {...({ autofocus: "" } as Record<string, string>)}
            onClick={() => helpDialogRef.current?.close()}
          >
            {helpLang === "zh" ? "我知道了" : "Close Guide"}
          </button>
        </div>
      </dialog>

      {/* 原生模态框 3：开源自托管与 WeSlack Cloud Managed 方案（唯一事实源：src/catalog/plans.json） */}
      <dialog
        ref={cloudDialogRef}
        className="modal-sheet"
        closedby="any"
        aria-labelledby={cloudTitleId}
        data-testid="dialog-cloud-plans"
      >
        <div className="modal-header">
          <h2 id={cloudTitleId} className="modal-title">
            WeSlack 开源自托管与 Cloud 托管方案
          </h2>
          <button
            type="button"
            className="btn btn-compact"
            aria-label="关闭云托管方案弹窗"
            onClick={() => cloudDialogRef.current?.close()}
          >
            <IconClose size={16} />
          </button>
        </div>

        <div className="modal-body">
          <div className="msg-item msg-highlighted">
            <div className="card-header">
              <span className="field-label">数据零上云隐私承诺</span>
              <span className="mono muted-copy">目录版本 {CLOUD_CATALOG.catalog_version}</span>
            </div>
            <p className="muted-copy">{CLOUD_CATALOG.compliance_pledge}</p>
          </div>

          <div className="form-stack">
            {CLOUD_CATALOG.plans.map((plan) => {
              const isSelected = selectedPlanId === plan.id;
              return (
                <article
                  key={plan.id}
                  className={`surface-card ${isSelected ? "card-selected" : ""}`}
                >
                  <div className="card-header">
                    <h3 className="card-title">{plan.name}</h3>
                    <span className="snap-pill">{plan.badge}</span>
                  </div>

                  <div className="topbar-row">
                    <span className="brand-title mono">{plan.price_label}</span>
                    <span className="muted-copy">/ {plan.billing_unit}</span>
                    <span className="tag-badge">{plan.annual_note}</span>
                  </div>

                  <p className="body-copy">{plan.target_audience}</p>
                  <p className="muted-copy">{plan.quota_note}</p>

                  <ul className="decision-box" aria-label={`${plan.name}核心权益`}>
                    {plan.highlights.map((item, idx) => (
                      <li key={`${plan.id}-h-${idx}`} className="decision-item">
                        <span className="status-dot" aria-hidden="true" />
                        <span>{item}</span>
                      </li>
                    ))}
                  </ul>

                  <div className="card-footer">
                    {plan.cta_mode === "active_oss" ? (
                      <a
                        className="btn btn-compact"
                        href={CLOUD_CATALOG.repo_url}
                        target="_blank"
                        rel="noopener noreferrer"
                      >
                        <IconSendExternal size={16} />
                        <span>访问 GitHub 开源仓库</span>
                      </a>
                    ) : (
                      <button
                        type="button"
                        className={`btn btn-compact ${isSelected ? "btn-primary" : ""}`}
                        onClick={() => {
                          setSelectedPlanId(plan.id);
                          setWaitlistResult(null);
                          waitlistEmailRef.current?.focus();
                        }}
                      >
                        {plan.cta_label}
                      </button>
                    )}
                  </div>
                </article>
              );
            })}
          </div>

          <form
            className="surface-card"
            onSubmit={(e) => void handleSubmitCloudWaitlist(e)}
            aria-label="托管版内测预约登记"
          >
            <div className="card-header">
              <h3 className="card-title">预约 WeSlack Cloud 托管席位</h3>
              <span className="snap-pill">
                {CLOUD_CATALOG.plans.find((p) => p.id === selectedPlanId)?.name}
              </span>
            </div>

            <div className="field-group">
              <label htmlFor={waitlistEmailId} className="field-label">
                接收开通通知的工作邮箱
              </label>
              <input
                ref={waitlistEmailRef}
                id={waitlistEmailId}
                type="email"
                required
                autoComplete="email"
                className="text-input"
                placeholder="name@company.com"
                value={waitlistEmail}
                data-error={waitlistEmailErrId}
                onChange={(e) => setWaitlistEmail(e.target.value)}
              />
              <div id={waitlistEmailErrId} className="field-error">
                <IconAlert size={16} />
                <span>请输入有效的工作邮箱地址。</span>
              </div>
            </div>

            <div className="field-group">
              <label htmlFor="waitlist-scenario-select" className="field-label">
                核心使用场景
              </label>
              <div className="select-wrap">
                <select
                  id="waitlist-scenario-select"
                  className="select-control"
                  value={waitlistScenario}
                  onChange={(e) => setWaitlistScenario(e.target.value)}
                >
                  {CLOUD_CATALOG.scenarios.map((sc) => (
                    <option key={sc.value} value={sc.value}>
                      {sc.label}
                    </option>
                  ))}
                </select>
                <IconChevronDown size={16} className="select-chevron" />
              </div>
            </div>

            <label className="checkbox-label">
              <input
                type="checkbox"
                required
                className="checkbox-input"
                checked={waitlistConsent}
                onChange={(e) => setWaitlistConsent(e.target.checked)}
              />
              <span>
                我已知悉微信原始数据库 100% 留存本机，仅接收 {CLOUD_CATALOG.brand} 托管服务开通通知
              </span>
            </label>

            {waitlistResult && (
              <div className="status-banner status-banner-success" role="status">
                <p className="body-copy">{waitlistResult.summary}</p>
                <div className="topbar-row">
                  <a
                    className="btn btn-compact"
                    href={waitlistResult.githubUrl}
                    target="_blank"
                    rel="noopener noreferrer"
                  >
                    <IconSendExternal size={16} />
                    <span>在 GitHub 提交预约登记</span>
                  </a>
                </div>
              </div>
            )}

            <div className="card-footer">
              <button
                type="submit"
                className="btn btn-primary"
                disabled={busyAction === "cloud-waitlist"}
              >
                {busyAction === "cloud-waitlist" ? "提交中" : "提交托管预约"}
              </button>
              <button
                type="button"
                className="btn"
                onClick={() => cloudDialogRef.current?.close()}
              >
                返回侧边栏
              </button>
            </div>
          </form>
        </div>
      </dialog>
    </div>
  );
}
