import { useEffect, useId, useRef, useState, type FormEvent, type ReactElement } from "react";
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
  AppSettings,
  BootstrapPayload,
  ChatSession,
  CloudCatalog,
  DegradationKind,
  HybridSearchResponse,
  NormalizedMessage,
  SelfHealingError,
  SidecarSnapPlan,
  ThreadClusterCard,
  VaultStatusReport,
  WebhookReceipt,
} from "./types";

const CLOUD_CATALOG: CloudCatalog = cloudCatalogJson as CloudCatalog;

type ActiveTab = "clusters" | "todos" | "search";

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

  const settingsTitleId = useId();
  const helpTitleId = useId();
  const cloudTitleId = useId();
  const feishuInputId = useId();
  const feishuErrId = useId();
  const notionInputId = useId();
  const notionErrId = useId();
  const llmUrlInputId = useId();
  const llmUrlErrId = useId();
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

  const handleSaveSettings = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    if (!settings) return;
    setBusyAction("save-settings");
    const res = await callBackendRpc<{ settings: AppSettings }>("save_settings", {
      settings,
    });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      settingsDialogRef.current?.close();
      return;
    }
    setSettings(res.data.settings);
    setErrorState(null);
    setNoticeBanner("本地白名单、模型与外部连接器配置已保存。");
    settingsDialogRef.current?.close();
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
              onClick={() => settingsDialogRef.current?.showModal()}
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
                  {s.session_id.startsWith("beeper:") ? "Beeper · " : "微信 · "}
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
              onClick={() => settingsDialogRef.current?.showModal()}
            >
              打开设置核查
            </button>
          </div>
        </section>
      ) : !activeSessionId && tab !== "search" ? (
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

            <div className="field-group">
              <label htmlFor={llmUrlInputId} className="field-label">
                OpenAI 兼容模型服务端点（BYO-Key）
              </label>
              <span id={`${llmUrlInputId}-hint`} className="field-hint">
                格式示例：https://api.deepseek.com/v1（密钥通过环境变量名引用，不明文落盘）
              </span>
              <input
                id={llmUrlInputId}
                type="url"
                required
                className="text-input"
                value={settings.llm_base_url}
                aria-describedby={`${llmUrlInputId}-hint`}
                data-error={llmUrlErrId}
                onChange={(e) => setSettings({ ...settings, llm_base_url: e.target.value })}
              />
              <div id={llmUrlErrId} className="field-error">
                <IconAlert size={16} />
                <span>请输入以 https:// 开头的有效模型 API 地址。</span>
              </div>
            </div>

            <div className="field-group">
              <label htmlFor="llm-key-env-input" className="field-label">
                模型密钥环境变量名
              </label>
              <span className="field-hint">
                运行时从环境变量读取，断网或未配置时自动采用本地语境规则提取。
              </span>
              <input
                id="llm-key-env-input"
                type="text"
                required
                className="text-input mono"
                value={settings.llm_api_key_env}
                onChange={(e) => setSettings({ ...settings, llm_api_key_env: e.target.value })}
              />
            </div>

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
