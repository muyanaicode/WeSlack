import { useCallback, useEffect, useMemo, useRef, useState, type FormEvent } from "react";
import cloudCatalogJson from "../catalog/plans.json";
import {
  callBackendRpc,
  isTauriRuntime,
  subscribeMagneticSnapEvents,
  subscribeNotificationPayloads,
  subscribeProactiveEvents,
  syncSidecarBounds,
  unsnapSidecarWindow,
} from "../lib/bridge";
import { copyTextWithFallback } from "../lib/clipboard";
import {
  afterSendDraft,
  createSendLock,
  loadPersistedDrafts,
  savePersistedDrafts,
  switchChatDraft,
} from "../lib/composerDrafts";
import {
  buildUnifiedDecisionStream,
  partitionFocusStream,
  pickOnboardingAhaCard,
  selectLiveWeChatReminders,
  type DecisionFilter,
} from "../lib/decisionStream";
import { emitLiveSync, subscribeLiveSync } from "../lib/liveSync";
import {
  CIRCLE_META,
  connectorDisplayName,
  formatDateTimeShort,
  toProviderDraft,
  TRIAGE_INBOX_CHANNEL_ID,
  type ActiveTab,
  type AgentSubView,
  type ChannelSubView,
  type MemorySubView,
  type ProviderDraftState,
  type ShellMode,
} from "../lib/formatters";
import {
  readUxTelemetry,
  recordUxSignal,
  resetUxTelemetry,
  type UxTelemetryCounters,
} from "../lib/frictionTelemetry";
import { attachDialogEnhancements, initFormValidationAriaSync } from "../lib/modernWebEnhancements";
import type {
  SheetCommitmentItem,
  SheetGraphNeighbor,
  SheetJourneyView,
} from "../features/MemorySheet360Dialog";
import type { ConfirmDialogState, UndoToastItem } from "../ui/Primitives";
import { dismissAllToasts, notifyToast } from "../ui/primitives/index";
import type {
  ActionTodo,
  AgendaSlot,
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
  ChatSession,
  CloudCatalog,
  CommitmentsRadarReport,
  DaemonRuntimeStatus,
  DailyPulseReport,
  DailyRhythmBrief,
  DailyTokenMeter,
  EvidenceReport,
  HardwarePodStatus,
  HybridSearchResponse,
  LivingBrainSnapshot,
  LivingThreadTurn,
  LocalRuntimeStatus,
  MaterialAsset,
  MaterialKind,
  MemoryEntityKind,
  MemoryProfile,
  MessageSpan,
  NormalizedMessage,
  OwnerVoiceProfile,
  PersonalAgentPersona,
  PersonalBriefReport,
  ProactiveItem,
  ProactiveSettings,
  ProviderPresetItem,
  PublicProviderSettings,
  ResolvedSessionMediaItem,
  SelfHealingError,
  SessionDraftStateEntry,
  SessionRoutingMode,
  SidecarSnapPlan,
  ThreadClusterCard,
  TrustAndUsageState,
  UnifiedCounters,
  VaultStatusReport,
  VirtualChannel,
  WatchSubscription,
  WebhookReceipt,
} from "../types";

export const CLOUD_CATALOG: CloudCatalog = cloudCatalogJson as CloudCatalog;

export function useWeSlackState() {
  const [tab, setTabRaw] = useState<ActiveTab>("agent");
  const [primaryTab, setPrimaryTabState] = useState<"today" | "brain" | "archive">("today");
  const [archiveSubTab, setArchiveSubTab] = useState<"channels" | "memory">("channels");
  const [agentSubView, setAgentSubView] = useState<AgentSubView>("inbox");
  const [channelSubView, setChannelSubView] = useState<ChannelSubView>("stream");
  const [memorySubView, setMemorySubView] = useState<MemorySubView>("profiles");
  const [livingBrain, setLivingBrain] = useState<LivingBrainSnapshot | null>(null);
  const [dailyPulse, setDailyPulse] = useState<DailyPulseReport | null>(null);
  const [personalTurns, setPersonalTurns] = useState<LivingThreadTurn[]>([]);
  const [brainLoading, setBrainLoading] = useState<boolean>(false);
  const [sleepRunning, setSleepRunning] = useState<boolean>(false);

  const setTab = useCallback((next: ActiveTab) => {
    setTabRaw(next);
    if (next === "agent") {
      setPrimaryTabState("today");
    } else if (next === "channels") {
      setPrimaryTabState("archive");
      setArchiveSubTab("channels");
    } else if (next === "memory") {
      setPrimaryTabState("archive");
      setArchiveSubTab("memory");
    }
  }, []);

  const setPrimaryTab = useCallback((next: "today" | "brain" | "archive") => {
    setPrimaryTabState(next);
    if (next === "today") {
      setTabRaw("agent");
    } else if (next === "archive") {
      setTabRaw((prev) => (prev === "memory" ? "memory" : "channels"));
    }
  }, []);
  const [shellMode, setShellMode] = useState<ShellMode>(() => {
    const saved = window.localStorage.getItem("weslack_shell_mode_v1");
    return saved === "sidecar" ? "sidecar" : "studio";
  });
  const [loading, setLoading] = useState<boolean>(true);
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [errorState, setErrorState] = useState<SelfHealingError | null>(null);
  const [toasts, setToasts] = useState<UndoToastItem[]>([]);
  const [confirmState, setConfirmState] = useState<ConfirmDialogState | null>(null);
  const [telemetry, setTelemetry] = useState<UxTelemetryCounters>(() => readUxTelemetry());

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
  const [chiefChatId, setChiefChatId] = useState<string>("chat-chief-of-staff");
  const [activeChatId, setActiveChatId] = useState<string>("chat-chief-of-staff");
  const [ownerVoiceProfile, setOwnerVoiceProfile] = useState<OwnerVoiceProfile | null>(null);
  const [agentTurns, setAgentTurns] = useState<AgentChatTurn[]>([]);
  const [agentDraft, setAgentDraft] = useState<string>("");
  const [draftKeys, setDraftKeys] = useState<string[]>(() =>
    Object.keys(loadPersistedDrafts()),
  );
  const [unifiedCounters, setUnifiedCounters] = useState<UnifiedCounters | null>(null);
  const [dailyTokenMeter, setDailyTokenMeter] = useState<DailyTokenMeter | null>(null);
  const [commitmentsRadar, setCommitmentsRadar] = useState<CommitmentsRadarReport | null>(null);
  const [dailyRhythmBrief, setDailyRhythmBrief] = useState<DailyRhythmBrief | null>(null);
  const [agendaSlots, setAgendaSlots] = useState<AgendaSlot[]>([]);
  const [sessionDrafts, setSessionDrafts] = useState<Record<string, SessionDraftStateEntry>>({});
  const [fastInvestigation, setFastInvestigation] = useState<EvidenceReport | null>(null);
  const [trustState, setTrustState] = useState<TrustAndUsageState>({
    auditEvents: [],
    auditVerified: null,
    aiUsage: null,
    learnedRules: [],
    totalFeedbackEvents: 0,
    styleSummary: "",
    lastSnapshotPath: null,
    loading: false,
  });
  const [sessionMediaCache, setSessionMediaCache] = useState<
    Record<string, ResolvedSessionMediaItem[]>
  >({});
  const [sheetProfileId, setSheetProfileId] = useState<string | null>(null);
  const [sheetTransientProfile, setSheetTransientProfile] = useState<MemoryProfile | null>(null);
  const [sheetCommitments, setSheetCommitments] = useState<SheetCommitmentItem[]>([]);
  const [sheetJourney, setSheetJourney] = useState<SheetJourneyView | null>(null);
  const [sheetNeighbors, setSheetNeighbors] = useState<SheetGraphNeighbor[]>([]);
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
  const [localRuntime, setLocalRuntime] = useState<LocalRuntimeStatus | null>(null);
  const [hardwarePod, setHardwarePod] = useState<HardwarePodStatus | null>(null);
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
  const [onboardingResult, setOnboardingResult] = useState<{ channels: number; spans: number } | null>(
    null,
  );
  const [decisionFilter, setDecisionFilter] = useState<DecisionFilter>("all");
  const [focusedDecisionIdx, setFocusedDecisionIdx] = useState<number>(0);
  const [highlightedReminderId, setHighlightedReminderId] = useState<string | null>(null);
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
  const [searchQuery, setSearchQuery] = useState<string>("");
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

  const [settingsOpen, setSettingsOpen] = useState<boolean>(false);
  const [helpOpen, setHelpOpen] = useState<boolean>(false);
  const [cloudOpen, setCloudOpen] = useState<boolean>(false);
  const [commandOpen, setCommandOpen] = useState<boolean>(false);
  const [pairingOpen, setPairingOpen] = useState<boolean>(false);
  const [deliverablesOpen, setDeliverablesOpen] = useState<boolean>(false);
  const settingsDialogRef = useRef<HTMLDialogElement | null>(null);
  const helpDialogRef = useRef<HTMLDialogElement | null>(null);
  const cloudDialogRef = useRef<HTMLDialogElement | null>(null);
  const commandDialogRef = useRef<HTMLDialogElement | null>(null);
  const confirmDialogRef = useRef<HTMLDialogElement | null>(null);
  const sheetDialogRef = useRef<HTMLDialogElement | null>(null);
  const pairingDialogRef = useRef<HTMLDialogElement | null>(null);
  const deliverablesDialogRef = useRef<HTMLDialogElement | null>(null);
  const draftsRef = useRef<Record<string, string>>(loadPersistedDrafts());
  const sendLockRef = useRef(createSendLock());
  const activeChatIdRef = useRef<string>("chat-chief-of-staff");
  const agentDraftRef = useRef<string>("");
  const waitlistEmailRef = useRef<HTMLInputElement | null>(null);
  const pasteFormRef = useRef<HTMLFormElement | null>(null);
  const pasteTextRef = useRef<HTMLTextAreaElement | null>(null);
  const providerFieldsetRef = useRef<HTMLFieldSetElement | null>(null);
  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const archiveTimerRef = useRef<number | undefined>(undefined);
  const materialTimerRef = useRef<number | undefined>(undefined);
  const countersInFlightRef = useRef<Promise<void> | null>(null);
  const countersDirtyRef = useRef<boolean>(false);
  const proactiveInFlightRef = useRef<Promise<void> | null>(null);
  const proactiveDirtyRef = useRef<boolean>(false);
  const channelsDirtyRef = useRef<boolean>(false);
  const hiddenSyncDirtyRef = useRef<boolean>(false);
  const turnsInFlightRef = useRef<boolean>(false);
  const tabRef = useRef<ActiveTab>(tab);
  tabRef.current = tab;

  const pushToast = useCallback(
    (message: string, undo?: { label?: string; onUndo: () => void }) => {
      const id = `toast-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
      setToasts((prev) => [
        ...prev.slice(-3),
        { id, message, undoLabel: undo?.label, onUndo: undo?.onUndo },
      ]);
      notifyToast(message, {
        undoLabel: undo?.label,
        onUndo: undo?.onUndo
          ? () => {
              undo.onUndo();
              setToasts((prev) => prev.filter((t) => t.id !== id));
            }
          : undefined,
      });
    },
    [],
  );

  const dismissToast = useCallback((id: string) => {
    setToasts((prev) => prev.filter((t) => t.id !== id));
    dismissAllToasts();
  }, []);

  const requestConfirm = useCallback((cfg: ConfirmDialogState) => {
    setConfirmState(cfg);
    window.requestAnimationFrame(() => {
      confirmDialogRef.current?.showModal();
    });
  }, []);

  const pendingActivateWechatRef = useRef<boolean>(false);

  const snapNow = useCallback(
    async (activateWechat = true) => {
      if (!isTauriRuntime()) {
        pushToast("已开启贴边话术视图（桌面客户端内将自动磁吸到微信旁）");
        return;
      }
      const plan = await syncSidecarBounds(420, true, {
        activateWechat,
        enableFollow: true,
      });
      if (plan) {
        setSnap(plan);
        if (plan.target_detected) {
          pushToast(
            plan.snapped_edge === "left" || plan.snapped_edge === "left-clamped"
              ? "已磁吸到微信左侧，话术栏已就绪"
              : "已磁吸到微信右侧，话术栏已就绪",
          );
        } else {
          pushToast("已切至贴边话术栏；打开桌面微信后将自动磁吸贴紧");
        }
      }
    },
    [pushToast],
  );

  const updateShellMode = useCallback(
    (next: ShellMode) => {
      setShellMode(next);
      window.localStorage.setItem("weslack_shell_mode_v1", next);
      setTelemetry(recordUxSignal("sidecarModeSwitches"));
      if (next === "sidecar") {
        setPrimaryTab("today");
        setAgentSubView("inbox");
        pendingActivateWechatRef.current = true;
        if (settings && !settings.snap_to_wechat_right) {
          const nextSettings = {
            ...settings,
            snap_to_wechat_right: true,
            auto_snap_wechat: true,
          };
          setSettings(nextSettings);
          void callBackendRpc("save_settings", { settings: nextSettings }).then((res) => {
            if (!res.ok) {
              console.warn("[WeSlack] persist snap_to_wechat_right failed:", res.error.error_code);
            }
          });
        }
        if (!isTauriRuntime()) {
          pendingActivateWechatRef.current = false;
          pushToast("已开启贴边话术视图（桌面客户端内将自动磁吸到微信旁）");
        }
      } else {
        pendingActivateWechatRef.current = false;
        void unsnapSidecarWindow();
      }
    },
    [settings, setPrimaryTab, pushToast],
  );

  const openCommandPalette = useCallback(() => {
    setTelemetry(recordUxSignal("cmdKOpens"));
    setCommandOpen(true);
    if (commandDialogRef.current && !commandDialogRef.current.open) {
      commandDialogRef.current.showModal();
    }
  }, []);

  const openPairingDialog = useCallback(() => {
    setPairingOpen(true);
    if (pairingDialogRef.current && !pairingDialogRef.current.open) {
      pairingDialogRef.current.showModal();
    }
  }, []);

  const openDeliverablesDialog = useCallback(() => {
    setDeliverablesOpen(true);
    if (deliverablesDialogRef.current && !deliverablesDialogRef.current.open) {
      deliverablesDialogRef.current.showModal();
    }
  }, []);

  const anyModalOpen =
    settingsOpen ||
    helpOpen ||
    cloudOpen ||
    commandOpen ||
    pairingOpen ||
    deliverablesOpen ||
    Boolean(sheetProfileId) ||
    Boolean(confirmState);

  const isAnyModalOpen = () =>
    Boolean(
      settingsDialogRef.current?.open ||
        helpDialogRef.current?.open ||
        cloudDialogRef.current?.open ||
        commandDialogRef.current?.open ||
        confirmDialogRef.current?.open ||
        sheetDialogRef.current?.open ||
        pairingDialogRef.current?.open ||
        deliverablesDialogRef.current?.open,
    );

  const familySessionIds = useMemo(() => {
    const ids = new Set<string>();
    for (const sess of sessions) {
      if (sess.circle === "family_inner") ids.add(sess.session_id);
    }
    for (const chat of agentChats) {
      if (chat.session_id && ids.has(chat.session_id)) ids.add(chat.chat_id);
    }
    return ids;
  }, [sessions, agentChats]);

  const familySessionKey = useMemo(
    () => Array.from(familySessionIds).sort().join("\0"),
    [familySessionIds],
  );
  const lastSavedFamilyKeyRef = useRef<string | null>(null);
  const familySessionIdsRef = useRef<ReadonlySet<string>>(familySessionIds);
  useEffect(() => {
    familySessionIdsRef.current = familySessionIds;
    if (lastSavedFamilyKeyRef.current === familySessionKey) return;
    lastSavedFamilyKeyRef.current = familySessionKey;
    savePersistedDrafts(draftsRef.current, familySessionIds);
  }, [familySessionKey, familySessionIds]);

  useEffect(() => {
    activeChatIdRef.current = activeChatId;
  }, [activeChatId]);

  useEffect(() => {
    agentDraftRef.current = agentDraft;
  }, [agentDraft]);

  const syncDraftStore = useCallback((nextDrafts: Record<string, string>) => {
    draftsRef.current = nextDrafts;
    setDraftKeys(Object.keys(nextDrafts).filter((k) => nextDrafts[k]?.trim().length > 0));
    savePersistedDrafts(nextDrafts, familySessionIdsRef.current);
  }, []);

  const updateActiveDraft = useCallback(
    (nextText: string) => {
      agentDraftRef.current = nextText;
      setAgentDraft(nextText);
      const cid = activeChatIdRef.current;
      if (!cid) return;
      const next = { ...draftsRef.current };
      if (nextText.trim().length > 0) next[cid] = nextText;
      else delete next[cid];
      syncDraftStore(next);
    },
    [syncDraftStore],
  );

  const switchComposerChat = useCallback(
    (toChatId: string) => {
      const fromId = activeChatIdRef.current;
      const res = switchChatDraft(draftsRef.current, fromId, agentDraftRef.current, toChatId);
      activeChatIdRef.current = toChatId;
      agentDraftRef.current = res.nextText;
      setActiveChatId(toChatId);
      setAgentDraft(res.nextText);
      syncDraftStore(res.nextDrafts);
    },
    [syncDraftStore],
  );

  const setDraftForChat = useCallback(
    (chatId: string, text: string) => {
      if (chatId === activeChatIdRef.current) {
        updateActiveDraft(text);
        return;
      }
      const next = { ...draftsRef.current };
      if (text.trim().length > 0) next[chatId] = text;
      else delete next[chatId];
      syncDraftStore(next);
    },
    [syncDraftStore, updateActiveDraft],
  );

  const afterComposerSend = useCallback(
    (sentToChatId: string, sentText: string) => {
      const res = afterSendDraft(
        activeChatIdRef.current,
        sentToChatId,
        agentDraftRef.current,
        sentText,
        draftsRef.current,
      );
      if (res.clearInput) {
        agentDraftRef.current = "";
        setAgentDraft("");
      }
      syncDraftStore(res.nextDrafts);
    },
    [syncDraftStore],
  );

  const hasUnsentDraft = useCallback(
    (chatId: string) => draftKeys.includes(chatId),
    [draftKeys],
  );

  const refreshUnifiedCounters = useCallback(async () => {
    if (countersInFlightRef.current) {
      countersDirtyRef.current = true;
      return countersInFlightRef.current;
    }
    const run = (async () => {
      try {
        do {
          countersDirtyRef.current = false;
          const res = await callBackendRpc<UnifiedCounters>("unified_counters", {});
          if (res.ok) {
            setUnifiedCounters(res.data);
          } else {
            console.warn("[WeSlack] unified_counters refresh skipped:", res.error.error_code);
          }
        } while (countersDirtyRef.current);
      } finally {
        countersInFlightRef.current = null;
      }
    })();
    countersInFlightRef.current = run;
    return run;
  }, []);

  const refreshCommitmentsRadarSilent = useCallback(async () => {
    const res = await callBackendRpc<CommitmentsRadarReport>("commitments_radar", {
      include_fulfilled_today: true,
    });
    if (res.ok) {
      setCommitmentsRadar(res.data);
      return;
    }
    const fb = await callBackendRpc<
      { commitments: Array<import("../types").StandingCommitment> } | Array<import("../types").StandingCommitment>
    >("commitments_list", { include_family: false });
    if (!fb.ok) return;
    const list = Array.isArray(fb.data) ? fb.data : fb.data.commitments ?? [];
    const nowSec = Math.floor(Date.now() / 1000);
    const start = new Date();
    start.setHours(0, 0, 0, 0);
    const todayStart = Math.floor(start.getTime() / 1000);
    const i_owe = list.filter((c) => c.status === "active" && c.waiting_on !== "counterparty" && c.waiting_on !== "external");
    const waiting_on = list.filter((c) => c.status === "active" && (c.waiting_on === "counterparty" || c.waiting_on === "external"));
    const overdue = list.filter((c) => c.status === "active" && Boolean(c.due_at_ts && c.due_at_ts < nowSec));
    const fulfilled_today = list.filter((c) => (c.status === "fulfilled" || c.status === "closed") && c.updated_at_ts >= todayStart);
    setCommitmentsRadar({
      i_owe,
      waiting_on,
      overdue,
      fulfilled_today,
      counts: {
        i_owe: i_owe.length,
        waiting_on: waiting_on.length,
        overdue: overdue.length,
        fulfilled_today: fulfilled_today.length,
      },
    });
  }, []);

  const refreshDailyPulseSilent = useCallback(async (forceRefresh = false) => {
    const res = await callBackendRpc<DailyPulseReport>("get_daily_pulse", {
      force_refresh: forceRefresh,
    });
    if (res.ok) {
      setDailyPulse(res.data);
    }
  }, []);

  const refreshLivingBrainSilent = useCallback(async () => {
    const res = await callBackendRpc<LivingBrainSnapshot>("get_living_brain", {});
    if (res.ok) {
      setLivingBrain(res.data);
    }
  }, []);

  const refreshDailyTokenMeterSilent = useCallback(async () => {
    const res = await callBackendRpc<DailyTokenMeter>("get_daily_token_meter", {});
    if (res.ok) {
      setDailyTokenMeter(res.data);
    }
  }, []);

  // 磁吸微信真跟随：单一协调入口，避免切换贴边时重复触发多次 sync_sidecar_bounds。
  useEffect(() => {
    if (!isTauriRuntime()) return;
    const enabled = shellMode === "sidecar" && (settings?.snap_to_wechat_right ?? true);
    let disposed = false;
    if (enabled) {
      const shouldActivate = pendingActivateWechatRef.current;
      pendingActivateWechatRef.current = false;
      void syncSidecarBounds(420, true, {
        activateWechat: shouldActivate,
        enableFollow: true,
      }).then((plan) => {
        if (disposed || !plan) return;
        setSnap(plan);
        if (shouldActivate) {
          if (plan.target_detected) {
            pushToast(
              plan.snapped_edge === "left" || plan.snapped_edge === "left-clamped"
                ? "已磁吸到微信左侧，话术栏已就绪"
                : "已磁吸到微信右侧，话术栏已就绪",
            );
          } else {
            pushToast("已切至贴边话术栏；打开桌面微信后将自动磁吸贴紧");
          }
        }
      });
    } else if (shellMode === "sidecar" && settings && !settings.snap_to_wechat_right) {
      pendingActivateWechatRef.current = false;
      void syncSidecarBounds(420, false, { activateWechat: false, enableFollow: false }).then((plan) => {
        if (!disposed && plan) setSnap(plan);
      });
    }
    return () => {
      disposed = true;
    };
  }, [settings?.snap_to_wechat_right, shellMode, pushToast]);

  useEffect(() => {
    return subscribeMagneticSnapEvents(
      (plan) => setSnap(plan),
      (plan) => {
        setSnap(plan);
        setShellMode("sidecar");
        window.localStorage.setItem("weslack_shell_mode_v1", "sidecar");
        setPrimaryTab("today");
        setAgentSubView("inbox");
      },
    );
  }, [setPrimaryTab]);

  useEffect(() => {
    return subscribeLiveSync((domains) => {
      if (
        domains.some((d) =>
          d === "proactive" ||
          d === "tasks" ||
          d === "channels" ||
          d === "memory" ||
          d === "commitments",
        )
      ) {
        void refreshUnifiedCounters();
      }
      if (domains.some((d) => d === "proactive" || d === "tasks" || d === "commitments")) {
        void refreshDailyPulseSilent(false);
      }
      if (domains.includes("commitments")) {
        void refreshCommitmentsRadarSilent();
      }
      if (domains.includes("memory")) {
        void refreshLivingBrainSilent();
      }
    });
  }, [
    refreshUnifiedCounters,
    refreshCommitmentsRadarSilent,
    refreshDailyPulseSilent,
    refreshLivingBrainSilent,
  ]);

  useEffect(() => {
    initFormValidationAriaSync();
  }, []);

  useEffect(() => {
    const watchDialog = (
      dialog: HTMLDialogElement | null,
      setter: (open: boolean) => void,
    ) => {
      if (!dialog) return () => {};
      setter(dialog.open);
      const observer = new MutationObserver(() => setter(dialog.open));
      observer.observe(dialog, { attributes: true, attributeFilter: ["open"] });
      const onClose = () => setter(false);
      dialog.addEventListener("close", onClose);
      return () => {
        observer.disconnect();
        dialog.removeEventListener("close", onClose);
      };
    };
    const cleanSettings = attachDialogEnhancements(settingsDialogRef.current);
    const cleanHelp = attachDialogEnhancements(helpDialogRef.current);
    const cleanCloud = attachDialogEnhancements(cloudDialogRef.current);
    const cleanDeliverables = attachDialogEnhancements(deliverablesDialogRef.current);
    const unwatch = [
      watchDialog(settingsDialogRef.current, setSettingsOpen),
      watchDialog(helpDialogRef.current, setHelpOpen),
      watchDialog(cloudDialogRef.current, setCloudOpen),
      watchDialog(commandDialogRef.current, setCommandOpen),
      watchDialog(pairingDialogRef.current, setPairingOpen),
      watchDialog(deliverablesDialogRef.current, setDeliverablesOpen),
    ];
    return () => {
      for (const fn of unwatch) fn();
      cleanSettings();
      cleanHelp();
      cleanCloud();
      cleanDeliverables();
    };
  }, []);

  useEffect(() => {
    const root = document.documentElement;
    if (themePref === "system") delete root.dataset.theme;
    else root.dataset.theme = themePref;
    let colorSchemeMeta = document.querySelector<HTMLMetaElement>('meta[name="color-scheme"]');
    if (!colorSchemeMeta) {
      colorSchemeMeta = document.createElement("meta");
      colorSchemeMeta.name = "color-scheme";
      document.head.appendChild(colorSchemeMeta);
    }
    colorSchemeMeta.content = themePref === "system" ? "light dark" : themePref;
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
    setChannels(d.channels ?? []);
    setActiveChannelId(d.active_channel_id ?? d.channels?.[0]?.channel_id ?? "");
    setChannelSpans(d.channel_spans ?? []);
    setChannelTodos([]);
    setLastChannelOp(d.last_channel_op ?? null);
    setSettings(d.settings);
    setProviderSettings(d.provider_settings);
    setProviderDraft(toProviderDraft(d.provider_settings));
    setProviderPresets(d.provider_presets ?? []);
    if (d.agent_persona) setAgentPersona(d.agent_persona);
    setEntries(d.entries ?? []);
    if ((d.entries ?? []).length > 0) setExpandedEntryId(d.entries[0].id);
    setProactiveItems(d.proactive_items ?? []);
    setAgentTasks(d.agent_tasks ?? []);
    setAgentChats(d.agent_chats ?? []);
    const resolvedChiefId = d.chief_chat_id || "chat-chief-of-staff";
    setChiefChatId(resolvedChiefId);
    setActiveChatId((prev) => prev || resolvedChiefId);
    if (d.chief_turns) setAgentTurns(d.chief_turns);
    if (d.owner_voice_profile) setOwnerVoiceProfile(d.owner_voice_profile);
    setMemoryProfiles(d.memory_profiles ?? []);
    setAgentSkills(d.agent_skills ?? []);
    if (d.local_runtime) setLocalRuntime(d.local_runtime);
    if (d.hardware_pod) setHardwarePod(d.hardware_pod);
    if (d.unified_counters) setUnifiedCounters(d.unified_counters);
    if (d.daily_token_meter) setDailyTokenMeter(d.daily_token_meter);
    if (d.living_brain) setLivingBrain(d.living_brain);
    if (d.daily_pulse) setDailyPulse(d.daily_pulse);
    setSubscriptions(d.subscriptions ?? []);
    setMaterials(d.materials ?? []);
    if (d.proactive_settings) setProactiveSettings(d.proactive_settings);
    const nowTs = Date.now() / 1000;
    setTodayEvents(
      (d.proactive_items ?? [])
        .filter(
          (item) =>
            nowTs - item.created_at_ts < 86400 &&
            (item.priority === "p0_urgent" || item.priority === "p1_important"),
        )
        .slice(0, 10),
    );
    if (d.daemon_status) setDaemonStatus(d.daemon_status);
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
        hint: "点击下方「授权加入监听白名单」，或打开「设置」勾选该群聊后再刷新。",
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
      setCloudOpen(true);
      cloudDialogRef.current.showModal();
    }
    void refreshCommitmentsRadarSilent();
    void refreshDailyPulseSilent(false);
    void refreshLivingBrainSilent();
  };

  const refreshChannelsSilent = useCallback(async () => {
    const chRes = await callBackendRpc<{
      channels: VirtualChannel[];
      last_channel_op?: ChannelBindOp | null;
    }>("list_channels", {});
    if (chRes.ok) {
      setChannels(chRes.data.channels);
      setLastChannelOp(chRes.data.last_channel_op ?? null);
      channelsDirtyRef.current = false;
    }
  }, []);

  const refreshProactiveFeedSilent = useCallback(async () => {
    if (proactiveInFlightRef.current) {
      proactiveDirtyRef.current = true;
      return proactiveInFlightRef.current;
    }
    const run = (async () => {
      try {
        do {
          proactiveDirtyRef.current = false;
          const res = await callBackendRpc<{
            items: ProactiveItem[];
            agent_tasks?: AgentTask[];
            daemon_status: DaemonRuntimeStatus;
          }>("list_proactive_feed", { include_resolved: false });
          if (res.ok) {
            setProactiveItems(res.data.items);
            setDaemonStatus(res.data.daemon_status);
            if (Array.isArray(res.data.agent_tasks)) {
              setAgentTasks(res.data.agent_tasks);
            }
            const nowTs = Date.now() / 1000;
            setTodayEvents(
              res.data.items
                .filter(
                  (item) =>
                    nowTs - (item.notified_at_ts ?? item.created_at_ts) < 86400 &&
                    (item.priority === "p0_urgent" || item.priority === "p1_important"),
                )
                .slice(0, 10),
            );
          }
          if (tabRef.current === "channels") {
            await refreshChannelsSilent();
          } else {
            channelsDirtyRef.current = true;
          }
          void refreshDailyPulseSilent(false);
        } while (proactiveDirtyRef.current);
      } finally {
        proactiveInFlightRef.current = null;
      }
    })();
    proactiveInFlightRef.current = run;
    return run;
  }, [refreshChannelsSilent, refreshDailyPulseSilent]);

  useEffect(() => {
    if (tab === "channels" && channelsDirtyRef.current && !document.hidden) {
      void refreshChannelsSilent();
    }
  }, [tab, refreshChannelsSilent]);

  useEffect(() => {
    void loadBootstrap(true);
    const unsub = subscribeProactiveEvents(() => {
      if (document.hidden) {
        hiddenSyncDirtyRef.current = true;
        channelsDirtyRef.current = true;
        return;
      }
      void refreshProactiveFeedSilent();
      emitLiveSync(["proactive", "tasks", "channels"]);
    });
    const onVisibilityChange = () => {
      if (document.hidden) return;
      if (hiddenSyncDirtyRef.current) {
        hiddenSyncDirtyRef.current = false;
        void refreshProactiveFeedSilent();
        emitLiveSync(["proactive", "tasks", "channels"]);
      } else if (tabRef.current === "channels" && channelsDirtyRef.current) {
        void refreshChannelsSilent();
      }
    };
    document.addEventListener("visibilitychange", onVisibilityChange);
    const unsubNotify = subscribeNotificationPayloads(
      (notes) => {
        void refreshProactiveFeedSilent();
        const first = notes[0];
        if (first) {
          const targetId = first.item_ids?.[0] ?? null;
          pushToast(`微信提醒：${first.subtitle || first.title}`, {
            label: "立即查看",
            onUndo: () => {
              setTab("agent");
              setAgentSubView("inbox");
              setDecisionFilter("all");
              if (targetId) setHighlightedReminderId(targetId);
            },
          });
        }
      },
      (itemId) => {
        setTab("agent");
        setAgentSubView("inbox");
        setDecisionFilter("all");
        setContextExpanded(false);
        if (itemId) setHighlightedReminderId(itemId);
        void refreshProactiveFeedSilent();
      },
    );
    return () => {
      document.removeEventListener("visibilitychange", onVisibilityChange);
      unsub();
      unsubNotify();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    void (async () => {
      const res = await callBackendRpc<{
        executors: AgentExecutor[];
        acp_executors?: AgentExecutor[];
      }>("agent_executors", {});
      if (!res.ok) return;
      const list = res.data.acp_executors?.length ? res.data.acp_executors : res.data.executors;
      setAgentExecutors(list);
      if (!list.find((e) => e.id === agentChoice)?.available) {
        const fallback = list.find((e) => e.available);
        if (fallback) setAgentChoice(fallback.id);
      }
    })();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const loadAgentTurns = useCallback(async (chatId: string) => {
    if (!chatId) {
      setAgentTurns([]);
      return;
    }
    if (turnsInFlightRef.current) return;
    turnsInFlightRef.current = true;
    try {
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
    } finally {
      turnsInFlightRef.current = false;
    }
  }, []);

  const hasRunningTurn = useMemo(
    () => agentTurns.some((t) => t.role === "agent" && t.status === "running"),
    [agentTurns],
  );

  useEffect(() => {
    if (tab !== "agent" || !activeChatId) return;
    const timer = window.setInterval(() => {
      if (document.hidden) return;
      void loadAgentTurns(activeChatId);
    }, hasRunningTurn ? 4000 : 20000);
    return () => window.clearInterval(timer);
  }, [tab, activeChatId, hasRunningTurn, loadAgentTurns]);

  const handleRefreshAgentTasks = useCallback(async () => {
    const res = await callBackendRpc<{ tasks: AgentTask[] }>("agent_tasks", {});
    if (res.ok) setAgentTasks(res.data.tasks);
  }, []);

  const hasRunningTask = useMemo(
    () => agentTasks.some((t) => t.status === "running"),
    [agentTasks],
  );

  useEffect(() => {
    if (!hasRunningTask) return;
    const timer = window.setInterval(() => {
      if (document.hidden) return;
      void handleRefreshAgentTasks();
    }, 8000);
    return () => window.clearInterval(timer);
  }, [hasRunningTask, handleRefreshAgentTasks]);

  const decisionItems = useMemo(
    () =>
      buildUnifiedDecisionStream({
        agentTasks,
        todayEvents,
        proactiveItems,
        filter: decisionFilter,
        executors: agentExecutors,
      }),
    [agentTasks, todayEvents, proactiveItems, decisionFilter, agentExecutors],
  );

  const { focusItems, backlogItems } = useMemo(
    () => partitionFocusStream(decisionItems),
    [decisionItems],
  );

  const liveWeChatReminders = useMemo(
    () => selectLiveWeChatReminders(proactiveItems),
    [proactiveItems],
  );

  const onboardingAhaCard = useMemo(
    () =>
      pickOnboardingAhaCard({
        decisionItems,
        todos,
        memoryProfiles,
        channels,
      }),
    [decisionItems, todos, memoryProfiles, channels],
  );

  const handleStageAgentHandoff = async (
    mode: "copy_reply" | "clipboard_file" | "reveal_finder" | "activate_wechat" | "bundle_handoff",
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
      const ok = await copyTextWithFallback(text);
      if (!ok) {
        console.warn("[WeSlack] browser clipboard fallback returned false");
      }
    }
    setTelemetry(recordUxSignal("primaryHandoffs"));
    setErrorState(null);
    pushToast(res.data.staged?.hint ?? "已装填剪贴板，切回微信按 ⌘V 即可发出");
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
    emitLiveSync(["tasks", "proactive"]);
    pushToast("已交由本机分身自主执行，产出后自动回到待拍板流");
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
    setAgentTasks(res.data.tasks);
    if (res.data.proactive_items) setProactiveItems(res.data.proactive_items);
    emitLiveSync(["tasks", "proactive"]);
    pushToast("已标记办妥并同步消警");
  };

  const handleDismissAgentTask = async (taskId: string) => {
    const prevTasks = agentTasks;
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
    emitLiveSync(["tasks", "proactive"]);
    setTelemetry(recordUxSignal("dismissedCards"));
    pushToast("已移出待办列表", {
      label: "撤销",
      onUndo: () => {
        setAgentTasks(prevTasks);
        void handleRefreshAgentTasks();
      },
    });
  };

  const handleActProactiveItem = async (
    itemId: string,
    action: "done" | "dismiss" | "snooze",
    snoozePreset?: string,
  ) => {
    const snapshotItems = proactiveItems;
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
    setProactiveItems(res.data.items);
    setTodayEvents((prev) => prev.filter((x) => x.item_id !== itemId));
    setDaemonStatus(res.data.daemon_status);
    emitLiveSync(["proactive", "tasks"]);
    if (action === "dismiss") setTelemetry(recordUxSignal("dismissedCards"));
    const label =
      action === "snooze"
        ? snoozePreset === "tomorrow_morning"
          ? "已延后至明早 09:00 提醒"
          : "已延后 30 分钟提醒"
        : action === "done"
          ? "已标记办妥"
          : "已移出待办";
    // 公司待批卡的裁决已 POST 到工厂，不可撤销；不展示假「撤销」。
    const isCompanyDecision =
      proactiveItems.some(
        (item) =>
          item.item_id === itemId &&
          (item.dedup_key.startsWith("company-run:") ||
            item.dedup_key.startsWith("cloud-approval:") ||
            item.dedup_key.startsWith("decision-ledger:")),
      ) && (action === "done" || action === "dismiss");
    if (isCompanyDecision) {
      pushToast(label);
      return;
    }
    pushToast(label, {
      label: "撤销",
      onUndo: () => {
        setProactiveItems(snapshotItems);
        void refreshProactiveFeedSilent();
      },
    });
  };

  // Global keyboard workflows: Cmd+K floating palette, Cmd+\ sidecar toggle, Cmd+1..3, Cmd+Z undo, j/k/e/Cmd+Enter
  const keydownCtxRef = useRef({
    shellMode,
    tab,
    agentSubView,
    focusItems,
    focusedDecisionIdx,
    toasts,
    updateShellMode,
    openCommandPalette,
    dismissToast,
    handleApproveAgentTask,
    handleStageAgentHandoff,
    handleCompleteAgentTask,
    handleActProactiveItem,
  });
  keydownCtxRef.current = {
    shellMode,
    tab,
    agentSubView,
    focusItems,
    focusedDecisionIdx,
    toasts,
    updateShellMode,
    openCommandPalette,
    dismissToast,
    handleApproveAgentTask,
    handleStageAgentHandoff,
    handleCompleteAgentTask,
    handleActProactiveItem,
  };

  useEffect(() => {
    const primaryOrder: Array<"today" | "brain" | "archive"> = ["today", "brain", "archive"];
    const onGlobalKeyDown = (ev: globalThis.KeyboardEvent) => {
      if (ev.isComposing || ev.altKey) return;
      const ctx = keydownCtxRef.current;
      const modalOpen = isAnyModalOpen();
      const key = ev.key.toLowerCase();

      if ((ev.metaKey || ev.ctrlKey) && key === "k") {
        ev.preventDefault();
        if (commandDialogRef.current?.open) {
          commandDialogRef.current.close();
        } else if (!modalOpen) {
          ctx.openCommandPalette();
        }
        return;
      }

      if (modalOpen) return;

      if ((ev.metaKey || ev.ctrlKey) && ev.key === "\\") {
        ev.preventDefault();
        ctx.updateShellMode(ctx.shellMode === "sidecar" ? "studio" : "sidecar");
        return;
      }

      const target = ev.target as HTMLElement | null;
      const inEditable = Boolean(
        target &&
          (target.tagName === "INPUT" ||
            target.tagName === "TEXTAREA" ||
            target.tagName === "SELECT" ||
            target.isContentEditable),
      );
      if (inEditable) return;

      if ((ev.metaKey || ev.ctrlKey) && key === "z" && ctx.toasts.length > 0) {
        const latestUndo = ctx.toasts.findLast((t) => t.onUndo);
        if (latestUndo?.onUndo) {
          ev.preventDefault();
          setTelemetry(recordUxSignal("undoSaves"));
          latestUndo.onUndo();
          ctx.dismissToast(latestUndo.id);
          return;
        }
      }

      if (ev.metaKey || ev.ctrlKey) {
        const num = Number(ev.key);
        if (num >= 1 && num <= primaryOrder.length) {
          ev.preventDefault();
          setPrimaryTab(primaryOrder[num - 1]);
          setContextExpanded(false);
          return;
        }
        if (ev.key === "Enter" && ctx.tab === "agent" && ctx.agentSubView === "inbox") {
          const item = ctx.focusItems[ctx.focusedDecisionIdx];
          if (!item) return;
          ev.preventDefault();
          if (item.task?.status === "proposed") {
            void ctx.handleApproveAgentTask(item.task.task_id);
          } else if (item.suggestedReply) {
            void ctx.handleStageAgentHandoff("copy_reply", item.suggestedReply, undefined, true);
          } else if (item.task) {
            void ctx.handleCompleteAgentTask(item.task.task_id);
          } else if (item.proactive) {
            void ctx.handleActProactiveItem(item.proactive.item_id, "done");
          }
          return;
        }
        return;
      }

      if (ctx.tab === "agent" && ctx.agentSubView === "inbox" && ctx.focusItems.length > 0) {
        if (key === "j") {
          ev.preventDefault();
          setTelemetry(recordUxSignal("keyboardNavSteps"));
          setFocusedDecisionIdx((prev) => (prev + 1) % ctx.focusItems.length);
        } else if (key === "k") {
          ev.preventDefault();
          setTelemetry(recordUxSignal("keyboardNavSteps"));
          setFocusedDecisionIdx(
            (prev) => (prev - 1 + ctx.focusItems.length) % ctx.focusItems.length,
          );
        } else if (key === "e") {
          ev.preventDefault();
          const item = ctx.focusItems[ctx.focusedDecisionIdx];
          if (item?.task) void ctx.handleCompleteAgentTask(item.task.task_id);
          else if (item?.proactive) void ctx.handleActProactiveItem(item.proactive.item_id, "done");
        }
      }
    };
    window.addEventListener("keydown", onGlobalKeyDown);
    return () => window.removeEventListener("keydown", onGlobalKeyDown);
  }, []);

  const handleScanAll = async () => {
    setBusyAction("scan-all");
    const [tickRes, evRes, taskRes] = await Promise.all([
      callBackendRpc<{
        report: { new_proactive_items: number; cdc_synced_messages: number };
        items: ProactiveItem[];
        daemon_status: DaemonRuntimeStatus;
      }>("run_proactive_tick", { refresh_sources: true, send_os_notification: false }),
      callBackendRpc<{ created: number }>("events_scan", {}),
      callBackendRpc<{ created: number; tasks: AgentTask[] }>("agent_task_scan", {}),
    ]);
    setBusyAction(null);
    if (tickRes.ok) {
      setProactiveItems(tickRes.data.items);
      setDaemonStatus(tickRes.data.daemon_status);
    }
    if (taskRes.ok) setAgentTasks(taskRes.data.tasks);
    if (!tickRes.ok && !evRes.ok && !taskRes.ok) {
      setErrorState(tickRes.error);
      return;
    }
    const newCount =
      (tickRes.ok ? tickRes.data.report.new_proactive_items : 0) +
      (evRes.ok ? evRes.data.created : 0) +
      (taskRes.ok ? taskRes.data.created : 0);
    pushToast(newCount > 0 ? `巡检完成，新发现 ${newCount} 项待拍板事项` : "巡检完成，暂无新增高优事项");
  };

  const handleSelectChannel = async (channelId: string) => {
    setActiveChannelId(channelId);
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
    setChannels(res.data.channels);
    setActiveChannelId(res.data.channel.channel_id);
    setChannelSpans(res.data.spans);
    setNewChannelName("");
    setNewChannelDomain("");
    setShowCreateChannel(false);
    pushToast(`已新建频道 #${res.data.channel.display_name}`);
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
    setChannels(res.data.channels);
    setLastChannelOp(res.data.op);
    setActiveChannelId(res.data.channel.channel_id);
    setChannelSpans(res.data.spans);
    pushToast(`已建档 #${res.data.channel.display_name}`, {
      label: "撤销",
      onUndo: () => void handleUndoChannelOp(),
    });
  };

  const handleAssignSpanChannel = async (
    span: MessageSpan,
    targetChannelId: string,
    learnContext = true,
  ) => {
    if (!targetChannelId || targetChannelId === span.channel_id) return;
    setBusyAction(`assign-${span.span_id}`);
    const res = await callBackendRpc<{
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
    setChannels(res.data.channels);
    setLastChannelOp(res.data.op);
    if (activeChannelId === TRIAGE_INBOX_CHANNEL_ID) setChannelSpans(res.data.triage_spans);
    else if (activeChannelId === targetChannelId) setChannelSpans(res.data.spans);
    else await handleSelectChannel(activeChannelId);
    pushToast("已更新话轮归属", { label: "撤销", onUndo: () => void handleUndoChannelOp() });
  };

  const handleSplitSpan = async (spanId: string, splitAtMessageId: string) => {
    setBusyAction(`split-${splitAtMessageId}`);
    const res = await callBackendRpc<{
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
    setChannels(res.data.channels);
    setLastChannelOp(res.data.op);
    setChannelSpans(res.data.spans);
    pushToast("已拆出独立话轮", { label: "撤销", onUndo: () => void handleUndoChannelOp() });
  };

  const handleAddAnchor = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    if (!activeChannelId || !newAnchorValue.trim()) return;
    setBusyAction("add-anchor");
    const res = await callBackendRpc<{ channels: VirtualChannel[]; spans: MessageSpan[] }>(
      "upsert_channel_anchor",
      {
        channel_id: activeChannelId,
        anchor_type: newAnchorType,
        anchor_value: newAnchorValue.trim(),
      },
    );
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setNewAnchorValue("");
    setShowAddAnchor(false);
    setChannels(res.data.channels);
    setChannelSpans(res.data.spans);
    pushToast("已添加识别锚点并重新归位");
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
    setChannels(res.data.channels);
    if (activeChannelId) await handleSelectChannel(activeChannelId);
  };

  const handleSetSessionRouting = async (sessionId: string, mode: SessionRoutingMode) => {
    setBusyAction(`routing-${sessionId}`);
    const res = await callBackendRpc<{
      session: ChatSession;
      sessions: ChatSession[];
      channels: VirtualChannel[];
    }>("set_session_routing", { session_id: sessionId, routing_mode: mode });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setSessions(res.data.sessions);
    setChannels(res.data.channels);
    if (activeChannelId) await handleSelectChannel(activeChannelId);
    pushToast(`已更新「${res.data.session.title}」分诊模式`);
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
    setChannels(res.data.channels);
    setActiveChannelId(res.data.active_channel_id);
    setChannelSpans(res.data.spans);
    setLastChannelOp(res.data.last_channel_op ?? null);
    pushToast("已撤销上次频道归位操作");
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
    setChannels(res.data.channels);
    if (res.data.active_channel_id) setActiveChannelId(res.data.active_channel_id);
    setChannelSpans(res.data.spans);
    pushToast("已完成跨群话题频道重算");
  };

  const handleSelectSession = async (sessionId: string) => {
    setActiveSessionId(sessionId);
    setContextExpanded(false);
    if (!sessionId) {
      setClusters([]);
      setMessages([]);
      setTodos([]);
      return;
    }
    setBusyAction("switching");
    const res = await callBackendRpc<{
      clusters: ThreadClusterCard[];
      messages: NormalizedMessage[];
      todos: ActionTodo[];
    }>("select_session", { session_id: sessionId });
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setErrorState(null);
    setClusters(res.data.clusters);
    setMessages(res.data.messages);
    setTodos(res.data.todos);
  };

  const handleQuickCommandOrReminder = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    const cmd = quickCommand.trim();
    if (!cmd) return;
    const isReminder = /^(?:提醒|明早|明天|今天|今晚|下午|上午|半小时后|\d+分钟后|\d+小时后)/.test(
      cmd,
    );
    if (isReminder) {
      setBusyAction("create-reminder");
      const res = await callBackendRpc<{
        item: ProactiveItem;
        items: ProactiveItem[];
        daemon_status: DaemonRuntimeStatus;
      }>("create_manual_reminder", {
        title: cmd,
        session_id: activeSessionId || undefined,
      });
      setBusyAction(null);
      if (!res.ok) {
        setErrorState(res.error);
        return;
      }
      setQuickCommand("");
      setProactiveItems(res.data.items);
      setDaemonStatus(res.data.daemon_status);
      const dueLabel = res.data.item.remind_at_ts
        ? formatDateTimeShort(res.data.item.remind_at_ts)
        : "已入队";
      pushToast(`已设定提醒：${res.data.item.title}（${dueLabel}）`);
      return;
    }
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
      turns: AgentChatTurn[];
      chats: AgentChat[];
    }>("agent_chat_send", { chat_id: chatId, text: cmd, agent: agentChoice });
    setBusyAction(null);
    if (!sent.ok) {
      setErrorState(sent.error);
      return;
    }
    setQuickCommand("");
    setAgentTurns(sent.data.turns);
    setAgentChats(sent.data.chats);
  };

  const handleSyncInsight = (kind: "topic" | "action", id: string, preview: string) => {
    requestConfirm({
      title: "脱敏同步团队看板",
      description: "将以下派生摘要同步至团队看板，原始微信聊天记录绝不上传：",
      previewText: preview,
      confirmLabel: "确认同步团队",
      onConfirm: async () => {
        setBusyAction(`sync-${id}`);
        const res = await callBackendRpc<{ event_id: string }>("sync_insight", {
          kind,
          id,
          session_id: activeSessionId,
        });
        setBusyAction(null);
        if (!res.ok) {
          setErrorState(res.error);
          return;
        }
        pushToast("已脱敏同步至团队看板");
      },
    });
  };

  const handlePushTodo = async (
    todoId: string,
    target: "feishu" | "notion" | "wecom" | "dingtalk",
  ) => {
    const hasUrl =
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
      { todo_id: todoId, target, dry_run: !hasUrl },
    );
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setTodos((prev) => prev.map((t) => (t.todo_id === todoId ? res.data.todo : t)));
    const name = connectorDisplayName(target);
    pushToast(
      res.data.receipt.mode === "template_preview"
        ? `已生成 ${name} 同步预览（在设置填入机器人地址即可实时送达）`
        : `已实时同步至 ${name}`,
    );
  };

  const handlePushPersonalBrief = async (target: "feishu" | "wecom" | "dingtalk") => {
    const hasUrl =
      target === "feishu"
        ? Boolean(settings?.feishu_webhook_url.trim())
        : target === "wecom"
          ? Boolean(settings?.wecom_webhook_url?.trim())
          : Boolean(settings?.dingtalk_webhook_url?.trim());
    setBusyAction(`brief-push-${target}`);
    const res = await callBackendRpc<{ brief: PersonalBriefReport; receipt: WebhookReceipt }>(
      "push_personal_brief",
      { target, dry_run: !hasUrl },
    );
    setBusyAction(null);
    if (!res.ok) {
      setErrorState(res.error);
      return;
    }
    setPersonalBrief(res.data.brief);
    const name = connectorDisplayName(target);
    pushToast(
      res.data.receipt.mode === "template_preview"
        ? `已生成 ${name} 今日简报预览（配置机器人地址后即可自动群发）`
        : `已将今日简报送达 ${name}`,
    );
  };

  const handleDeleteEntry = (id: number) => {
    requestConfirm({
      title: "删除本地台账记录",
      description: "删除后该条粘贴深析记录将从本机移除，原始微信消息不受影响。",
      confirmLabel: "确认删除",
      danger: true,
      onConfirm: async () => {
        const res = await callBackendRpc<{ deleted: boolean }>("delete_entry", { id });
        if (!res.ok) {
          setErrorState(res.error);
          return;
        }
        setEntries((prev) => prev.filter((item) => item.id !== id));
        if (expandedEntryId === id) setExpandedEntryId(null);
        pushToast("已删除该条本地台账记录");
      },
    });
  };

  const handleResetTelemetry = () => {
    setTelemetry(resetUxTelemetry());
    pushToast("已重置本地交互统计");
  };

  return {
    tab, setTab, primaryTab, setPrimaryTab, archiveSubTab, setArchiveSubTab,
    agentSubView, setAgentSubView, channelSubView, setChannelSubView,
    memorySubView, setMemorySubView,
    livingBrain, setLivingBrain, dailyPulse, setDailyPulse,
    personalTurns, setPersonalTurns, brainLoading, setBrainLoading,
    sleepRunning, setSleepRunning, refreshDailyPulseSilent, refreshLivingBrainSilent,
    shellMode, updateShellMode, snapNow, loading, busyAction, setBusyAction,
    errorState, setErrorState, toasts, pushToast, dismissToast, confirmState, setConfirmState,
    telemetry, handleResetTelemetry, channels, setChannels, activeChannelId, setActiveChannelId,
    channelSpans, setChannelSpans, channelTodos, lastChannelOp, expandedSpanIds, setExpandedSpanIds,
    proposalNames, setProposalNames, proposalBindPeople, setProposalBindPeople, showCreateChannel,
    setShowCreateChannel, showAddAnchor, setShowAddAnchor, channelFilter, setChannelFilter,
    newChannelName, setNewChannelName, newChannelDomain, setNewChannelDomain, newAnchorType,
    setNewAnchorType, newAnchorValue, setNewAnchorValue, searchChannelId, setSearchChannelId,
    sessions, setSessions, activeSessionId, setActiveSessionId, clusters, setClusters, messages,
    setMessages, todos, setTodos, settings, setSettings, providerSettings, setProviderSettings,
    providerDraft, setProviderDraft, entries, setEntries, proactiveItems, setProactiveItems,
    todayEvents, agentTasks, setAgentTasks, agentExecutors, agentChoice, setAgentChoice,
    agentChats, setAgentChats, chiefChatId, setChiefChatId, activeChatId, setActiveChatId,
    ownerVoiceProfile, setOwnerVoiceProfile, agentTurns, setAgentTurns,
    focusItems, backlogItems, liveWeChatReminders, highlightedReminderId, setHighlightedReminderId,
    agentDraft, setAgentDraft: updateActiveDraft, hasUnsentDraft, switchComposerChat,
    setDraftForChat, afterComposerSend, sendLockRef,
    unifiedCounters, setUnifiedCounters, refreshUnifiedCounters,
    dailyTokenMeter, setDailyTokenMeter, refreshDailyTokenMeterSilent,
    commitmentsRadar, setCommitmentsRadar,
    dailyRhythmBrief, setDailyRhythmBrief,
    agendaSlots, setAgendaSlots,
    sessionDrafts, setSessionDrafts,
    fastInvestigation, setFastInvestigation,
    trustState, setTrustState,
    sessionMediaCache, setSessionMediaCache,
    sheetProfileId, setSheetProfileId, sheetTransientProfile, setSheetTransientProfile,
    sheetCommitments, setSheetCommitments,
    sheetJourney, setSheetJourney, sheetNeighbors, setSheetNeighbors, sheetDialogRef,
    agentContext, setAgentContext, agentAlwaysAllowed,
    setAgentAlwaysAllowed, agentSkills, quickCommand, setQuickCommand, taskDeliverables,
    setTaskDeliverables, memoryProfiles, setMemoryProfiles, memoryKindFilter, setMemoryKindFilter,
    memoryQuery, setMemoryQuery, memoryNoteDrafts, setMemoryNoteDrafts, newMemTitle, setNewMemTitle,
    newMemKind, setNewMemKind, newMemSubtitle, setNewMemSubtitle, newMemSummary, setNewMemSummary,
    newMemNotes, setNewMemNotes, providerPresets, localRuntime, setLocalRuntime, hardwarePod,
    setHardwarePod, agentPersona, setAgentPersona, personalBrief,
    setPersonalBrief, settingsSessionQuery, setSettingsSessionQuery, subscriptions, setSubscriptions,
    materials, setMaterials, proactiveSettings, setProactiveSettings, daemonStatus, setDaemonStatus,
    onboarded, setOnboarded, onboardingStep, setOnboardingStep, onboardingSelected,
    setOnboardingSelected, onboardingBusy, setOnboardingBusy, onboardingResult, setOnboardingResult,
    decisionFilter, setDecisionFilter, focusedDecisionIdx, setFocusedDecisionIdx, subName, setSubName,
    subQuery, setSubQuery, subExclude, setSubExclude, materialQuery, setMaterialQuery, newMatTitle,
    setNewMatTitle, newMatKind, setNewMatKind, newMatFilePath, setNewMatFilePath, newMatContent,
    setNewMatContent, newMatTags, setNewMatTags, scanDirInput, setScanDirInput, pasteChat,
    setPasteChat, pasteText, setPasteText, pasteStatus, setPasteStatus, archiveQuery, setArchiveQuery,
    expandedEntryId, setExpandedEntryId, copiedDraftKey, setCopiedDraftKey, snap, vaultStatus,
    setVaultStatus, totalIndexed, setTotalIndexed, selectedClusterId, setSelectedClusterId,
    contextExpanded, setContextExpanded, highlightedMessageIds, setHighlightedMessageIds,
    editingTodoId, setEditingTodoId, editingTodoTitle, setEditingTodoTitle, searchQuery,
    setSearchQuery, searchResult, setSearchResult, helpLang, setHelpLang, themePref, setThemePref,
    selectedPlanId, setSelectedPlanId, waitlistEmail, setWaitlistEmail, waitlistScenario,
    setWaitlistScenario, waitlistConsent, setWaitlistConsent, waitlistResult, setWaitlistResult,
    settingsDialogRef, helpDialogRef, cloudDialogRef, commandDialogRef, confirmDialogRef,
    pairingDialogRef, openPairingDialog, deliverablesDialogRef, openDeliverablesDialog,
    settingsOpen, setSettingsOpen, helpOpen, setHelpOpen, cloudOpen, setCloudOpen,
    commandOpen, setCommandOpen, pairingOpen, setPairingOpen, deliverablesOpen, setDeliverablesOpen, anyModalOpen,
    waitlistEmailRef, pasteFormRef, pasteTextRef, providerFieldsetRef, searchInputRef, archiveTimerRef,
    materialTimerRef,
    decisionItems, onboardingAhaCard, isAnyModalOpen, openCommandPalette, loadBootstrap,
    handleScanAll, handleSelectChannel, handleCreateChannel, handleConfirmProposedChannel,
    handleAssignSpanChannel, handleSplitSpan, handleAddAnchor, handleDeleteAnchor,
    handleSetSessionRouting, handleUndoChannelOp, handleRebuildChannels, handleSelectSession,
    handleQuickCommandOrReminder, handleStageAgentHandoff, handleApproveAgentTask,
    handleCompleteAgentTask, handleDismissAgentTask, handleActProactiveItem, handleRefreshAgentTasks,
    loadAgentTurns, handleSyncInsight, handlePushTodo, handlePushPersonalBrief, handleDeleteEntry,
    CIRCLE_META,
  };
}
