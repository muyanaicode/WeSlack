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
  IconAlert,
  IconChevronDown,
  IconClose,
  IconHelp,
  IconRefresh,
  IconSearch,
  IconSendExternal,
  IconSettings,
} from "./components/Icons";
import cloudCatalogJson from "./catalog/plans.json";
import { HELP_BUNDLES } from "./i18n/helpContent";
import { callBackendRpc } from "./lib/bridge";
import { attachDialogEnhancements, initFormValidationAriaSync } from "./lib/modernWebEnhancements";
import type {
  ActionTodo,
  AnalysisEntry,
  AppSettings,
  BootstrapPayload,
  ChatSession,
  CloudCatalog,
  CrmQuoteDeliveryReceipt,
  DegradationKind,
  HybridSearchResponse,
  NormalizedMessage,
  ProviderSlotId,
  PublicProviderSettings,
  SelfHealingError,
  SidecarSnapPlan,
  ThreadClusterCard,
  VaultStatusReport,
  WebhookReceipt,
} from "./types";

const CLOUD_CATALOG: CloudCatalog = cloudCatalogJson as CloudCatalog;

type ActiveTab = "clusters" | "deep" | "todos" | "search";

interface ProviderDraftState {
  active: ProviderSlotId;
  providers: Record<
    ProviderSlotId,
    {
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

const PROVIDER_META: Record<
  ProviderSlotId,
  { title: string; hint: string; urlPlaceholder: string; modelPlaceholder: string }
> = {
  local: {
    title: "本机离线处理（默认推荐）",
    hint: "留空地址即运行内置确定性规则引擎，数据不出本机；也可填本机回环推理地址（如 http://127.0.0.1:11434）。",
    urlPlaceholder: "留空使用内置规则引擎，或填 http://127.0.0.1:11434",
    modelPlaceholder: "local-rule-v2",
  },
  byok: {
    title: "自有模型接口（BYO-Key）",
    hint: "支持 DeepSeek、通义千问、OpenRouter、Together、vLLM、LM Studio 等任意 OpenAI 兼容接口；出站前自动脱敏手机号、卡号与密钥。",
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
        base_url: ps.providers.local.base_url,
        model: ps.providers.local.model,
        api_key_env: ps.providers.local.api_key_env,
        api_key: "",
        clear_key: false,
      },
      byok: {
        base_url: ps.providers.byok.base_url,
        model: ps.providers.byok.model,
        api_key_env: ps.providers.byok.api_key_env,
        api_key: "",
        clear_key: false,
      },
      cloud: {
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
  text: string;
  remote: boolean;
} {
  if (!ps || ps.active === "local") {
    const hasLoopback = Boolean(ps?.providers.local.base_url.trim());
    const modelName = ps?.active_model || "local-rule-v2";
    return {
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
    text: `数据流向：分析文本经本地脱敏后发送至${slotLabel} ${host}${modelSuffix} 推理，微信原始库仍留存本机。`,
    remote: true,
  };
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

export function App(): ReactElement {
  const [tab, setTab] = useState<ActiveTab>("clusters");
  const [loading, setLoading] = useState<boolean>(true);
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [errorState, setErrorState] = useState<SelfHealingError | null>(null);
  const [noticeBanner, setNoticeBanner] = useState<string | null>(null);

  const [sessions, setSessions] = useState<ChatSession[]>([]);
  const [activeSessionId, setActiveSessionId] = useState<string>("");
  const [clusters, setClusters] = useState<ThreadClusterCard[]>([]);
  const [messages, setMessages] = useState<NormalizedMessage[]>([]);
  const [todos, setTodos] = useState<ActionTodo[]>([]);
  const [settings, setSettings] = useState<AppSettings | null>(null);
  const [providerSettings, setProviderSettings] = useState<PublicProviderSettings | null>(null);
  const [providerDraft, setProviderDraft] = useState<ProviderDraftState | null>(null);
  const [entries, setEntries] = useState<AnalysisEntry[]>([]);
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
    setSettings(d.settings);
    setProviderSettings(d.provider_settings);
    setProviderDraft(toProviderDraft(d.provider_settings));
    setEntries(d.entries ?? []);
    if ((d.entries ?? []).length > 0) {
      setExpandedEntryId(d.entries[0].id);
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
      setActiveSessionId("");
      setClusters([]);
      setMessages([]);
      setTodos([]);
      setContextExpanded(false);
      return;
    }

    if (forcedState === "error") {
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

  useEffect(() => {
    void loadBootstrap(true);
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

  const handlePushTodo = async (todoId: string, target: "feishu" | "notion") => {
    const hasConfiguredUrl =
      target === "feishu"
        ? Boolean(settings?.feishu_webhook_url.trim())
        : Boolean(settings?.notion_webhook_url.trim());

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

  const handleRunHybridSearch = async (e?: FormEvent) => {
    if (e) e.preventDefault();
    setBusyAction("search");
    const res = await callBackendRpc<HybridSearchResponse>("hybrid_search", {
      query: searchQuery,
      top_k: 10,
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
    setBusyAction(null);
    setSettings(nextSettings);
    setErrorState(null);
    setNoticeBanner("本地白名单、三槽位模型与外部连接器配置已保存。");
    settingsDialogRef.current?.close();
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
  const destination = describeDataDestination(providerSettings);
  const showContextDrawer = tab === "clusters" && contextExpanded;
  const scopedMessages =
    highlightedMessageIds.size > 0
      ? messages.filter((m) => highlightedMessageIds.has(m.message_id))
      : messages;

  return (
    <div className="sidecar-shell">
      <header className="topbar">
        <div className="topbar-row">
          <div className="brand-group">
            <span className="brand-dot" aria-hidden="true" />
            <h1 className="brand-title">WeSlack</h1>
            <span className="snap-pill">
              {snap?.target_detected
                ? "已贴靠 · 全渠道只读伴随"
                : sessions.some((s) => s.session_id.startsWith("beeper:"))
                  ? "全渠道只读伴随"
                  : vaultStatus?.vault_ready
                    ? "本地消息源已就绪"
                    : "只读伴随待命"}
            </span>
          </div>

          <div className="topbar-actions">
            <button
              type="button"
              className="btn btn-compact"
              onClick={() => void handleRefreshClusters()}
              disabled={!activeSessionId || Boolean(errorState) || busyAction === "refresh"}
            >
              <IconRefresh size={16} />
              <span>{busyAction === "refresh" ? "折叠中" : "刷新聚类"}</span>
            </button>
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

        <div
          className={`destination-bar ${destination.remote ? "destination-bar-remote" : ""}`}
          data-testid="data-destination"
        >
          <span className="destination-text">{destination.text}</span>
          <button
            type="button"
            className="btn btn-compact"
            onClick={() => openSettingsModal(true)}
          >
            切换模型
          </button>
        </div>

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
              <option value="">选择需要降噪的工作群会话</option>
              {sessions.map((s) => (
                <option key={s.session_id} value={s.session_id}>
                  {s.session_id.startsWith("beeper:")
                    ? "Beeper · "
                    : s.session_id === "paste-archive"
                      ? "深析 · "
                      : "微信 · "}
                  {s.title}（{s.whitelisted ? `${s.message_count} 条已索引` : "未加入白名单"}）
                </option>
              ))}
            </select>
            <IconChevronDown size={16} className="select-chevron" />
          </div>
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

        <nav className="segmented-nav" role="tablist" aria-label="侧边栏功能视图">
          <button
            type="button"
            role="tab"
            className="tab-btn"
            aria-selected={tab === "clusters"}
            onClick={() => setTab("clusters")}
          >
            <span>话题聚类</span>
            <span className="count-pill">{clusters.length}</span>
          </button>
          <button
            type="button"
            role="tab"
            className="tab-btn"
            aria-selected={tab === "deep"}
            onClick={() => {
              setTab("deep");
              setContextExpanded(false);
            }}
          >
            <span>粘贴深析</span>
            <span className="count-pill">{entries.length}</span>
          </button>
          <button
            type="button"
            role="tab"
            className="tab-btn"
            aria-selected={tab === "todos"}
            onClick={() => {
              setTab("todos");
              setContextExpanded(false);
            }}
          >
            <span>行动待办</span>
            <span className="count-pill">{todos.filter((t) => !t.completed).length}</span>
          </button>
          <button
            type="button"
            role="tab"
            className="tab-btn"
            aria-selected={tab === "search"}
            onClick={() => {
              setTab("search");
              setContextExpanded(false);
              if (!searchResult) {
                void handleRunHybridSearch();
              }
            }}
          >
            <span>混合检索</span>
            <span className="count-pill">{totalIndexed}</span>
          </button>
        </nav>
      </header>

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
      ) : !activeSessionId && tab !== "search" && tab !== "deep" ? (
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
            {tab === "clusters" && (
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
                              setTab("todos");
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

            {tab === "deep" && (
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

            {tab === "todos" && (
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
                          <span>推送飞书多维表格</span>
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

            {tab === "search" && (
              <section className="surface-card">
                <h2 className="card-title">跨群自然语言与关键词混合检索</h2>
                <form className="search-bar" onSubmit={(e) => void handleRunHybridSearch(e)}>
                  <div className="search-input-wrap">
                    <label htmlFor="hybrid-search-input" className="visually-hidden">
                      输入中英文关键词或自然语言问题
                    </label>
                    <input
                      id="hybrid-search-input"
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
                  密钥仅以 0600 权限保存在仓库外 ~/.weslack/config.json，浏览器永远不会回读明文；密码框留空保存将保留原密钥。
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
                  仅发送本地脱敏后的结构化需求事实（不含原始聊天文本），驱动 Console CRM 自动核价立账；访问凭证以 0600 权限保存在仓库外 ~/.weslack/config.json。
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
                        CRM 访问凭证（Bearer，0600 本机落盘）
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
              <span className="field-label">会话只读监听白名单</span>
              <span className="field-hint">未勾选群聊绝不写入索引，也绝不参与摘要推理。</span>
              {sessions.map((s) => (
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
