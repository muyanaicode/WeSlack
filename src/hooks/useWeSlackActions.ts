import type { FormEvent } from "react";
import { callBackendRpc, syncSidecarBounds } from "../lib/bridge";
import { copyTextWithFallback } from "../lib/clipboard";
import {
  CIRCLE_META,
  extractSuggestedReply,
  isTextOnlyModelHint,
  toProviderDraft,
  TRIAGE_INBOX_CHANNEL_ID,
} from "../lib/formatters";
import { emitLiveSync } from "../lib/liveSync";
import type {
  SheetCommitmentItem,
  SheetCommitmentKind,
  SheetGraphNeighbor,
  SheetJourneyView,
} from "../features/MemorySheet360Dialog";
import { CLOUD_CATALOG, type useWeSlackState } from "./useWeSlackState";
import type {
  ActionTodo,
  AgendaConflict,
  AgendaSlot,
  AgentChat,
  AgentChatTurn,
  AgentContextRef,
  AgentDeliverables,
  AgentTask,
  AgentWatcher,
  AiUsageSummary,
  AnalysisEntry,
  AppSettings,
  AuditEventRecord,
  AuditVerifyReport,
  ChatSession,
  CircleTier,
  CommitmentsRadarReport,
  ContactDossierReport,
  ContactMomentItem,
  DaemonRuntimeStatus,
  DailyPulseCard,
  DailyPulseReport,
  DailyTokenMeter,
  DualStrategyReplyBundle,
  DailyRhythmBrief,
  EntityJourneyReport,
  EvidenceReport,
  FilehelperCommandReceipt,
  GraphNeighborhood,
  HardwarePodStatus,
  HybridSearchResponse,
  ImageOcrRecord,
  LearnedRulesReport,
  LivingBrainSnapshot,
  LivingThreadTurn,
  LocalRuntimeStatus,
  MaterialAsset,
  MaterialStageResult,
  MemoryProfile,
  MemorySheetTarget,
  MessageSpan,
  NormalizedMessage,
  OwnerVoiceProfile,
  PersonalAgentPersona,
  PersonalBriefReport,
  PersonalHygieneReport,
  PersonalTurnResult,
  PodRehearsalReceipt,
  ProactiveItem,
  ProactiveSettings,
  ProviderPresetItem,
  PublicProviderSettings,
  ResolvedSessionMediaItem,
  SessionDraftRecord,
  SleepTimeReport,
  SnapshotInfo,
  StandingCommitment,
  ThreadClusterCard,
  VaultStatusReport,
  VirtualChannel,
  VoiceTranscriptRecord,
  WatcherUpsertInput,
  WatchSubscription,
  WritableLivingBrainFileKey,
} from "../types";

type StateHandle = ReturnType<typeof useWeSlackState>;

export function createWeSlackActions(s: StateHandle) {
  const handleCopyDraft = async (draftKey: string, text: string) => {
    const ok = await copyTextWithFallback(text);
    if (ok) {
      s.setCopiedDraftKey(draftKey);
      s.pushToast("已复制到剪贴板");
      window.setTimeout(() => {
        s.setCopiedDraftKey((cur) => (cur === draftKey ? null : cur));
      }, 1600);
    } else {
      console.warn("[WeSlack] copyTextWithFallback returned false for key:", draftKey);
      s.pushToast("剪贴板复制失败，请手动选中复制");
    }
  };

  const handleRunHybridSearch = async (e?: FormEvent, overrideChannelId?: string) => {
    if (e) e.preventDefault();
    const chId = overrideChannelId !== undefined ? overrideChannelId : s.searchChannelId;
    s.setBusyAction("search");
    const res = await callBackendRpc<HybridSearchResponse>("hybrid_search", {
      query: s.searchQuery,
      top_k: 10,
      channel_id: chId || undefined,
    });
    s.setBusyAction(null);
    if (!res.ok) {
      s.setErrorState(res.error);
      return;
    }
    s.setSearchResult(res.data);
  };

  const openSettingsModal = (scrollToProviders = false) => {
    if (s.providerSettings) s.setProviderDraft(toProviderDraft(s.providerSettings));
    s.setSettingsOpen(true);
    s.settingsDialogRef.current?.showModal();
    if (scrollToProviders) {
      const scrollWhenMounted = (attempt = 0) => {
        const el = s.providerFieldsetRef.current;
        if (el) {
          el.scrollIntoView({ block: "start" });
        } else if (attempt < 5) {
          window.requestAnimationFrame(() => scrollWhenMounted(attempt + 1));
        }
      };
      window.requestAnimationFrame(() => scrollWhenMounted(0));
    }
  };

  const handleSaveSettings = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    if (!s.settings) return;
    s.setBusyAction("save-settings");
    const res = await callBackendRpc<{
      settings: AppSettings;
      daily_token_meter?: DailyTokenMeter | null;
    }>("save_settings", {
      settings: s.settings,
    });
    if (!res.ok) {
      s.setBusyAction(null);
      s.setErrorState(res.error);
      s.settingsDialogRef.current?.close();
      return;
    }
    if (res.data.daily_token_meter) {
      s.setDailyTokenMeter(res.data.daily_token_meter);
    }
    let nextSettings = res.data.settings;
    if (s.providerDraft) {
      const provRes = await callBackendRpc<PublicProviderSettings>("save_provider_settings", {
        provider_settings: s.providerDraft,
      });
      if (!provRes.ok) {
        s.setBusyAction(null);
        s.setErrorState(provRes.error);
        s.settingsDialogRef.current?.close();
        return;
      }
      s.setProviderSettings(provRes.data);
      s.setProviderDraft(toProviderDraft(provRes.data));
      nextSettings = {
        ...nextSettings,
        llm_base_url: provRes.data.providers.byok.base_url || nextSettings.llm_base_url,
        llm_model: provRes.data.providers.byok.model || nextSettings.llm_model,
        llm_api_key_env: provRes.data.providers.byok.api_key_env || nextSettings.llm_api_key_env,
      };
    }
    if (s.proactiveSettings) {
      const pRes = await callBackendRpc<{
        proactive_settings: ProactiveSettings;
        daemon_status: DaemonRuntimeStatus;
      }>("save_proactive_settings", { proactive_settings: s.proactiveSettings });
      if (pRes.ok) {
        s.setProactiveSettings(pRes.data.proactive_settings);
        s.setDaemonStatus(pRes.data.daemon_status);
      }
    }
    s.setBusyAction(null);
    s.setSettings(nextSettings);
    if (s.shellMode === "sidecar") {
      void syncSidecarBounds(420, Boolean(nextSettings.snap_to_wechat_right), {
        activateWechat: false,
        enableFollow: Boolean(nextSettings.snap_to_wechat_right),
      });
    }
    s.settingsDialogRef.current?.close();
    s.pushToast("本地白名单、模型与工作目录设置已保存");
  };

  const handleApplyProviderPreset = (preset: ProviderPresetItem) => {
    if (!s.providerDraft) return;
    const slot = preset.slot;
    const cur = s.providerDraft.providers[slot];
    s.setProviderDraft({
      ...s.providerDraft,
      active: slot,
      providers: {
        ...s.providerDraft.providers,
        [slot]: {
          ...cur,
          type: preset.provider_type,
          base_url: preset.base_url,
          model: preset.default_model,
          api_key_env: preset.env_var_hint || cur.api_key_env,
          vision_enabled: isTextOnlyModelHint(preset.default_model) ? false : cur.vision_enabled,
        },
      },
    });
  };

  const handleCreateAgentChat = async (sessionId: string, channelId: string, spanId?: string) => {
    s.setBusyAction("agent-chat-create");
    const res = await callBackendRpc<{
      chat: AgentChat;
      context: AgentContextRef[];
      chats: AgentChat[];
    }>("agent_chat_create", {
      session_id: sessionId,
      channel_id: channelId,
      agent: s.agentChoice,
      span_id: spanId,
    });
    s.setBusyAction(null);
    if (!res.ok) {
      s.setErrorState(res.error);
      return;
    }
    s.setAgentChats(res.data.chats);
    s.switchComposerChat(res.data.chat.chat_id);
    s.setAgentContext(res.data.context);
    s.setAgentTurns([]);
    s.setTab("agent");
    s.setAgentSubView("chat");
  };

  const handleSendAgentMessage = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    const rawText = s.agentDraft;
    const text = rawText.trim();
    if (!text) return;
    let chatId = s.activeChatId;
    if (!chatId) {
      const created = await callBackendRpc<{ chat: AgentChat; chats: AgentChat[] }>(
        "agent_chat_create",
        { session_id: s.activeSessionId, channel_id: s.activeChannelId, agent: s.agentChoice },
      );
      if (!created.ok) {
        s.setErrorState(created.error);
        return;
      }
      chatId = created.data.chat.chat_id;
      s.setAgentChats(created.data.chats);
      s.switchComposerChat(chatId);
    }
    const lockKey = `chat:${chatId}`;
    if (!s.sendLockRef.current.tryAcquire(lockKey)) return;
    s.setBusyAction("agent-send");
    try {
      const res = await callBackendRpc<{ turns: AgentChatTurn[]; chats: AgentChat[] }>(
        "agent_chat_send",
        { chat_id: chatId, text, agent: s.agentChoice },
      );
      if (!res.ok) {
        s.setErrorState(res.error);
        return;
      }
      s.afterComposerSend(chatId, rawText);
      s.setAgentTurns(res.data.turns);
      s.setAgentChats(res.data.chats);
      emitLiveSync(["turns"]);
    } finally {
      s.sendLockRef.current.release(lockKey);
      s.setBusyAction(null);
    }
  };

  const handleSavePersona = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    s.setBusyAction("save-persona");
    const res = await callBackendRpc<{ persona: PersonalAgentPersona }>("save_agent_persona", {
      persona: s.agentPersona,
    });
    s.setBusyAction(null);
    if (res.ok) {
      s.setAgentPersona(res.data.persona);
      s.pushToast("分身主理人设定已保存");
    }
  };

  const handleGenerateBrief = async () => {
    s.setBusyAction("personal-brief");
    const res = await callBackendRpc<{ brief: PersonalBriefReport }>("generate_personal_brief", {});
    s.setBusyAction(null);
    if (res.ok) {
      s.setPersonalBrief(res.data.brief);
      s.pushToast("已生成今日分身简报（已自动过滤家人私密）");
    }
  };

  const handleAddSubscription = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    if (!s.subName.trim() || !s.subQuery.trim()) return;
    s.setBusyAction("add-sub");
    const res = await callBackendRpc<{
      subscriptions: WatchSubscription[];
      items: ProactiveItem[];
    }>("upsert_subscription", {
      name: s.subName.trim(),
      intent_query: s.subQuery.trim(),
      exclude_keywords: s.subExclude.trim(),
      notify_level: "p1_important",
      enabled: true,
    });
    s.setBusyAction(null);
    if (res.ok) {
      s.setSubName("");
      s.setSubQuery("");
      s.setSubExclude("");
      s.setSubscriptions(res.data.subscriptions);
      s.setProactiveItems(res.data.items);
      s.pushToast("已开启关注订阅雷达并回扫历史会话");
    }
  };

  const handleToggleSubscription = async (sub: WatchSubscription) => {
    const res = await callBackendRpc<{
      subscriptions: WatchSubscription[];
      items: ProactiveItem[];
    }>("upsert_subscription", { ...sub, enabled: !sub.enabled });
    if (res.ok) {
      s.setSubscriptions(res.data.subscriptions);
      s.setProactiveItems(res.data.items);
    }
  };

  const handleDeleteSubscription = async (subId: string) => {
    const res = await callBackendRpc<{ subscriptions: WatchSubscription[] }>(
      "delete_subscription",
      { sub_id: subId },
    );
    if (res.ok) {
      s.setSubscriptions(res.data.subscriptions);
      s.pushToast("已删除该订阅规则");
    }
  };

  const handlePruneTasks = async () => {
    s.setBusyAction("agent-prune");
    const res = await callBackendRpc<{ cleared: number; tasks: AgentTask[] }>(
      "agent_task_prune",
      {},
    );
    s.setBusyAction(null);
    if (res.ok) {
      s.setAgentTasks(res.data.tasks);
      s.pushToast(res.data.cleared > 0 ? `已清理 ${res.data.cleared} 条过期提案` : "暂无过期提案");
    }
  };

  const handleLoadTaskDeliverables = async (taskId: string) => {
    const res = await callBackendRpc<{ deliverables: AgentDeliverables }>(
      "agent_extract_deliverables",
      { task_id: taskId },
    );
    if (res.ok) {
      s.setTaskDeliverables((prev) => ({ ...prev, [taskId]: res.data.deliverables }));
      s.pushToast(`已检测到 ${res.data.deliverables.artifact_paths.length} 份本机产出文件`);
    }
  };

  const handleMuteSession = async (sid: string) => {
    const target = s.sessions.find((x) => x.session_id === sid);
    if (!target) return;
    const res = await callBackendRpc<{ sessions: ChatSession[]; proactive_items: ProactiveItem[] }>(
      "set_session_circle",
      { session_id: sid, circle: target.circle, proactive_muted: true },
    );
    if (res.ok) {
      s.setSessions(res.data.sessions);
      s.setProactiveItems(res.data.proactive_items ?? []);
      s.pushToast(`已不再关注「${target.title}」`);
    }
  };

  const handleStageMaterial = async (
    asset: MaterialAsset,
    mode: "copy_text" | "clipboard_file" | "reveal_finder",
  ) => {
    const res = await callBackendRpc<{ staged: MaterialStageResult; materials: MaterialAsset[] }>(
      "stage_material_send",
      { asset_id: asset.asset_id, mode },
    );
    if (res.ok) {
      s.setMaterials(res.data.materials);
      if (mode === "copy_text" && res.data.staged.staged_text) {
        void copyTextWithFallback(res.data.staged.staged_text);
      }
      emitLiveSync(["materials"]);
      s.pushToast(res.data.staged.hint);
    }
  };

  const handleSelectAgentChat = async (cid: string) => {
    s.switchComposerChat(cid);
    await s.loadAgentTurns(cid);
    const target = s.agentChats.find((c) => c.chat_id === cid);
    const prev = await callBackendRpc<{ context: AgentContextRef[] }>("agent_context_preview", {
      session_id: target?.session_id ?? s.activeSessionId,
    });
    if (prev.ok) s.setAgentContext(prev.data.context);
  };

  const handleRespondPermission = async (decision: "once" | "always" | "reject") => {
    if (!s.activeChatId) return;
    const res = await callBackendRpc<{ turns: AgentChatTurn[]; always_allowed?: string[] }>(
      "agent_permission_respond",
      { chat_id: s.activeChatId, decision },
    );
    if (res.ok) {
      s.setAgentTurns(res.data.turns);
      s.setAgentAlwaysAllowed(res.data.always_allowed ?? []);
    }
  };

  const handleClearAlwaysAllowed = async () => {
    if (!s.activeChatId) return;
    const res = await callBackendRpc<{ cleared: number }>("agent_permission_clear_always", {
      chat_id: s.activeChatId,
    });
    if (res.ok) {
      s.setAgentAlwaysAllowed([]);
      s.pushToast("已恢复逐次授权确认");
    }
  };

  const handleTranscribeSessionVoices = async (sid: string) => {
    s.setBusyAction("voice-session");
    const res = await callBackendRpc<{ transcribed: number }>("transcribe_session_voices", {
      session_id: sid,
      limit: 5,
    });
    s.setBusyAction(null);
    if (res.ok) s.pushToast(`已离线转写 ${res.data.transcribed} 条微信语音`);
  };

  const handleMuteChannel = async (cid: string) => {
    const res = await callBackendRpc<{ sessions: ChatSession[]; proactive_items: ProactiveItem[] }>(
      "mute_channel",
      { channel_id: cid },
    );
    if (res.ok) {
      s.setSessions(res.data.sessions);
      s.setProactiveItems(res.data.proactive_items ?? []);
      s.pushToast("已取消关注该频道");
    }
  };

  const handleTranscribeVoiceMessage = async (mid: string) => {
    s.setBusyAction(`voice-${mid}`);
    const res = await callBackendRpc<{ record: VoiceTranscriptRecord }>("transcribe_voice_message", {
      message_id: mid,
    });
    s.setBusyAction(null);
    if (res.ok) {
      s.pushToast(`离线语音转写完成（${res.data.record.engine}）`);
      if (s.activeChannelId) void s.handleSelectChannel(s.activeChannelId);
    }
  };

  const handleExtractImageText = async (mid: string) => {
    s.setBusyAction(`ocr-${mid}`);
    const res = await callBackendRpc<{ record: ImageOcrRecord; message: NormalizedMessage }>(
      "extract_image_text",
      { message_id: mid },
    );
    s.setBusyAction(null);
    if (res.ok) {
      s.setChannelSpans((prev) =>
        prev.map((sp) => ({
          ...sp,
          messages: sp.messages.map((m) => (m.message_id === mid ? res.data.message : m)),
        })),
      );
      s.pushToast("端侧离线识图完成并已同步检索库");
    }
  };

  const handleSetSessionCircle = async (sid: string, circle: CircleTier) => {
    const res = await callBackendRpc<{
      session: ChatSession;
      sessions: ChatSession[];
      proactive_items: ProactiveItem[];
    }>("set_session_circle", { session_id: sid, circle });
    if (res.ok) {
      s.setSessions(res.data.sessions);
      s.setProactiveItems(res.data.proactive_items);
      s.pushToast(`已将「${res.data.session.title}」设为【${CIRCLE_META[circle].label}】`);
    }
  };

  const handleSyncVaultSessions = async () => {
    const res = await callBackendRpc<{
      imported: number;
      sessions: ChatSession[];
      vault_status: VaultStatusReport;
    }>("sync_vault_sessions", { limit: 30 });
    if (res.ok) {
      s.setSessions(res.data.sessions);
      s.setVaultStatus(res.data.vault_status);
      s.pushToast(`已发现 ${res.data.imported} 个本机微信会话`);
    }
  };

  const handleSyncBeeperSessions = async () => {
    const res = await callBackendRpc<{ imported: number; sessions: ChatSession[] }>(
      "sync_beeper_sessions",
      { limit: 50 },
    );
    if (res.ok) {
      s.setSessions(res.data.sessions);
      s.pushToast(`已发现 ${res.data.imported} 个 Beeper 会话`);
    }
  };

  const handleSyncBeeperHistory = async () => {
    const res = await callBackendRpc<{
      clusters: ThreadClusterCard[];
      messages: NormalizedMessage[];
      todos: ActionTodo[];
    }>("sync_beeper_history", { session_id: s.activeSessionId, limit: 120 });
    if (res.ok) {
      s.setClusters(res.data.clusters);
      s.setMessages(res.data.messages);
      s.setTodos(res.data.todos);
    }
  };

  const handleSyncVaultHistory = async () => {
    const res = await callBackendRpc<{
      clusters: ThreadClusterCard[];
      messages: NormalizedMessage[];
      todos: ActionTodo[];
      total_indexed: number;
    }>("sync_vault_history", {
      session_id: s.activeSessionId,
      limit: 120,
      refresh_incremental: false,
    });
    if (res.ok) {
      s.setClusters(res.data.clusters);
      s.setMessages(res.data.messages);
      s.setTodos(res.data.todos);
      s.setTotalIndexed(res.data.total_indexed);
      s.pushToast("已拉取最新群聊并更新话题卡片");
    }
  };

  const handleRefreshClusters = async () => {
    if (!s.activeSessionId) return;
    const res = await callBackendRpc<{ clusters: ThreadClusterCard[]; todos: ActionTodo[] }>(
      "refresh_clusters",
      { session_id: s.activeSessionId },
    );
    if (res.ok) {
      s.setClusters(res.data.clusters);
      s.setTodos(res.data.todos);
      s.pushToast("已完成话题折叠刷新");
    }
  };

  const handleToggleTodo = async (todo: ActionTodo) => {
    const res = await callBackendRpc<ActionTodo>("update_todo", {
      todo_id: todo.todo_id,
      completed: !todo.completed,
    });
    if (res.ok) {
      s.setTodos((prev) => prev.map((t) => (t.todo_id === todo.todo_id ? res.data : t)));
    }
  };

  const handleSaveTodoTitle = async (todoId: string) => {
    const res = await callBackendRpc<ActionTodo>("update_todo", {
      todo_id: todoId,
      title: s.editingTodoTitle,
    });
    if (res.ok) {
      s.setTodos((prev) => prev.map((t) => (t.todo_id === todoId ? res.data : t)));
      s.setEditingTodoId(null);
    }
  };

  const handleDeleteTodo = async (todoId: string) => {
    const res = await callBackendRpc<{ deleted: string }>("delete_todo", { todo_id: todoId });
    if (res.ok) {
      s.setTodos((prev) => prev.filter((t) => t.todo_id !== todoId));
      s.pushToast("已删除该行动待办");
    }
  };

  const handleExportTodoIcs = async (todoId: string) => {
    s.setBusyAction(`ics-${todoId}`);
    const res = await callBackendRpc<{ calendar: { hint: string } }>("export_todo_ics", {
      todo_id: todoId,
      open_in_finder: true,
    });
    s.setBusyAction(null);
    if (res.ok) s.pushToast(res.data.calendar.hint);
  };

  const handleSynthesizeMemories = async () => {
    s.setBusyAction("memory-synth");
    const res = await callBackendRpc<{ synthesized: number; memories: MemoryProfile[] }>(
      "synthesize_memories",
      {},
    );
    s.setBusyAction(null);
    if (res.ok) {
      s.setMemoryProfiles(res.data.memories);
      emitLiveSync(["memory"]);
      s.pushToast(`已刷新 ${res.data.synthesized} 份长期记忆（人工备注完整保留）`);
    }
  };

  const handleCreateMemoryProfile = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    if (!s.newMemTitle.trim()) return;
    const res = await callBackendRpc<{ memory: MemoryProfile; memories: MemoryProfile[] }>(
      "upsert_memory",
      {
        kind: s.newMemKind,
        title: s.newMemTitle.trim(),
        subtitle: s.newMemSubtitle.trim(),
        summary: s.newMemSummary.trim(),
        manual_notes: s.newMemNotes.trim(),
        pinned: true,
      },
    );
    if (res.ok) {
      s.setMemoryProfiles(res.data.memories);
      s.setNewMemTitle("");
      s.setNewMemSubtitle("");
      s.setNewMemSummary("");
      s.setNewMemNotes("");
      emitLiveSync(["memory"]);
      s.pushToast(`已存入长期记忆「${res.data.memory.title}」`);
    }
  };

  const handleSaveMemoryNote = async (prof: MemoryProfile, nextPinned?: boolean) => {
    const noteText =
      s.memoryNoteDrafts[prof.memory_id] !== undefined
        ? s.memoryNoteDrafts[prof.memory_id]
        : prof.manual_notes;
    const res = await callBackendRpc<{ memories: MemoryProfile[] }>("upsert_memory", {
      memory_id: prof.memory_id,
      kind: prof.kind,
      title: prof.title,
      manual_notes: noteText,
      pinned: nextPinned !== undefined ? nextPinned : prof.pinned,
    });
    if (res.ok) {
      s.setMemoryProfiles(res.data.memories);
      emitLiveSync(["memory"]);
      s.pushToast(`已更新「${prof.title}」长期记忆`);
    }
  };

  const handleDeleteMemoryProfile = async (mid: string) => {
    const res = await callBackendRpc<{ memories: MemoryProfile[] }>("delete_memory", {
      memory_id: mid,
    });
    if (res.ok) {
      s.setMemoryProfiles(res.data.memories);
      emitLiveSync(["memory"]);
      s.pushToast("已删除该条长期记忆");
    }
  };

  const handleSyncContactMoments = async (sid: string) => {
    s.setBusyAction(`moments-${sid}`);
    const res = await callBackendRpc<{
      synced: number;
      moments: ContactMomentItem[];
      memories: MemoryProfile[];
    }>("sync_contact_moments", { session_id: sid, limit: 6 });
    s.setBusyAction(null);
    if (res.ok) {
      s.setMemoryProfiles(res.data.memories);
      s.pushToast(`已同步 ${res.data.synced} 条非家人朋友圈动态`);
    }
  };

  const handleSearchMaterials = (q: string) => {
    s.setMaterialQuery(q);
    window.clearTimeout(s.materialTimerRef.current);
    s.materialTimerRef.current = window.setTimeout(() => {
      void (async () => {
        const res = await callBackendRpc<{ materials: MaterialAsset[] }>("list_materials", {
          query: q.trim(),
          limit: 60,
        });
        if (res.ok) s.setMaterials(res.data.materials);
      })();
    }, 180);
  };

  const handleAddMaterial = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    const res = await callBackendRpc<{ materials: MaterialAsset[] }>("upsert_material", {
      title: s.newMatTitle.trim(),
      kind: s.newMatKind,
      file_path: s.newMatFilePath.trim(),
      content_or_url: s.newMatContent.trim(),
      tags: s.newMatTags.trim(),
    });
    if (res.ok) {
      s.setMaterials(res.data.materials);
      s.setNewMatTitle("");
      s.setNewMatFilePath("");
      s.setNewMatContent("");
      s.setNewMatTags("");
      s.pushToast("随手资料已入库");
    }
  };

  const handleScanMaterialDir = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    const res = await callBackendRpc<{ indexed: number; materials: MaterialAsset[] }>(
      "scan_material_dir",
      { dir_path: s.scanDirInput.trim() },
    );
    if (res.ok) {
      s.setMaterials(res.data.materials);
      s.pushToast(`已从目录索引 ${res.data.indexed} 份资料`);
    }
  };

  const handleSyncWechatFavorites = async () => {
    s.setBusyAction("sync-favorites");
    const res = await callBackendRpc<{ imported: number; materials: MaterialAsset[] }>(
      "sync_wechat_favorites",
      { limit: 30 },
    );
    s.setBusyAction(null);
    if (res.ok) {
      s.setMaterials(res.data.materials);
      s.pushToast(`已从微信收藏夹导入 ${res.data.imported} 份资料`);
    }
  };

  const handleDeleteMaterial = async (assetId: string) => {
    const res = await callBackendRpc<{ materials: MaterialAsset[] }>("delete_material", {
      asset_id: assetId,
    });
    if (res.ok) {
      s.setMaterials(res.data.materials);
      s.pushToast("已删除该资料");
    }
  };

  const handlePromoteEntryTodos = async (id: number) => {
    const res = await callBackendRpc<{
      promoted: number;
      session_id: string;
      todos: ActionTodo[];
      sessions: ChatSession[];
    }>("promote_entry_todos", { id });
    if (res.ok) {
      s.setSessions(res.data.sessions);
      s.setActiveSessionId(res.data.session_id);
      s.setTodos(res.data.todos);
      s.pushToast(`已转入 ${res.data.promoted} 条行动待办`);
    }
  };

  const handlePromoteEntryToMemory = async (id: number) => {
    const res = await callBackendRpc<{ memory: MemoryProfile; memories: MemoryProfile[] }>(
      "promote_entry_to_memory",
      { id },
    );
    if (res.ok) {
      s.setMemoryProfiles(res.data.memories);
      s.pushToast(`已沉淀至长期记忆「${res.data.memory.title}」`);
    }
  };

  const handleSearchArchiveEntries = async (q: string) => {
    const r = await callBackendRpc<{ entries: AnalysisEntry[] }>("list_entries", {
      query: q.trim(),
      limit: 50,
    });
    if (r.ok) s.setEntries(r.data.entries);
  };

  const handleApplyDenoiseAll = async () => {
    const res = await callBackendRpc<{
      enabled: number;
      skipped: number;
      sessions: ChatSession[];
    }>("apply_denoise_all", {});
    if (res.ok) {
      s.setSessions(res.data.sessions);
      s.pushToast(`已开启 ${res.data.enabled} 个会话降噪，跳过 ${res.data.skipped} 个私密会话`);
    }
  };

  const handleRebuildVectors = async () => {
    if (!s.settings) return;
    const res = await callBackendRpc<{ rebuilt_count: number; settings: AppSettings }>(
      "rebuild_vectors",
      { embedding_dim: s.settings.embedding_dim },
    );
    if (res.ok) {
      s.setSettings(res.data.settings);
      s.pushToast(`已重建 ${res.data.rebuilt_count} 条本地检索索引`);
    }
  };

  const handleOnboardingActivate = async () => {
    const ids = [...s.onboardingSelected];
    if (ids.length === 0) return;
    s.setOnboardingBusy(true);
    for (const id of ids) {
      const res = await callBackendRpc<{ sessions: ChatSession[] }>("set_session_whitelist", {
        session_id: id,
        whitelisted: true,
      });
      if (res.ok) s.setSessions(res.data.sessions);
    }
    const rebuilt = await callBackendRpc<{
      channels: VirtualChannel[];
      spans: MessageSpan[];
      active_channel_id?: string | null;
    }>("rebuild_channels", {});
    s.setOnboardingBusy(false);
    if (rebuilt.ok) {
      s.setChannels(rebuilt.data.channels);
      s.setChannelSpans(rebuilt.data.spans);
      if (rebuilt.data.active_channel_id) s.setActiveChannelId(rebuilt.data.active_channel_id);
      const cust = rebuilt.data.channels.filter(
        (c) => c.channel_id !== TRIAGE_INBOX_CHANNEL_ID && c.kind !== "family_private",
      );
      s.setOnboardingResult({ channels: cust.length, spans: rebuilt.data.spans.length });
      s.setOnboardingStep(2);
    }
  };

  const handleSubmitCloudWaitlist = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    const chosenPlan =
      CLOUD_CATALOG.plans.find((p) => p.id === s.selectedPlanId) ?? CLOUD_CATALOG.plans[1];
    const chosenScenario =
      CLOUD_CATALOG.scenarios.find((sc) => sc.value === s.waitlistScenario)?.label ??
      s.waitlistScenario;
    const payload = {
      plan_id: chosenPlan?.id ?? s.selectedPlanId,
      plan_name: chosenPlan?.name ?? s.selectedPlanId,
      email: s.waitlistEmail.trim(),
      scenario: chosenScenario,
      submitted_at: new Date().toISOString(),
    };
    try {
      const prev = JSON.parse(
        window.localStorage.getItem("weslack_cloud_waitlist_v1") ?? "[]",
      ) as unknown[];
      prev.push(payload);
      window.localStorage.setItem("weslack_cloud_waitlist_v1", JSON.stringify(prev));
    } catch (err) {
      console.warn("[WeSlack] waitlist local persist skipped:", err);
    }
    const title = encodeURIComponent(`[WeSlack Cloud 预约] ${payload.plan_name}`);
    const body = encodeURIComponent(`意向方案：${payload.plan_name}\n联系邮箱：${payload.email}`);
    const githubUrl = `${CLOUD_CATALOG.waitlist.github_issue_url}?labels=${encodeURIComponent(CLOUD_CATALOG.waitlist.issue_label)}&title=${title}&body=${body}`;
    s.setWaitlistResult({
      summary: `已在本机记录 ${payload.plan_name} 预约意向（${payload.email}）。`,
      githubUrl,
    });
  };

  const handleControlLocalRuntime = async (action: "start" | "stop", modelPath?: string) => {
    s.setBusyAction(`local-rt-${action}`);
    const res = await callBackendRpc<{ ok: boolean; message: string; runtime: LocalRuntimeStatus }>(
      "local_runtime_control",
      { action, model_path: modelPath ?? "", port: 8080 },
    );
    s.setBusyAction(null);
    if (!res.ok) {
      s.setErrorState(res.error);
      return;
    }
    s.setLocalRuntime(res.data.runtime);
    s.pushToast(res.data.message);
  };

  const handleRefreshLocalRuntime = async () => {
    const [rtRes, podRes] = await Promise.all([
      callBackendRpc<LocalRuntimeStatus>("local_runtime_status"),
      callBackendRpc<HardwarePodStatus>("hardware_pod_status"),
    ]);
    if (rtRes.ok) s.setLocalRuntime(rtRes.data);
    if (podRes.ok) s.setHardwarePod(podRes.data);
    s.pushToast("已刷新本机推理与硬件演练状态");
  };

  const handleRehearseHardwarePod = async (
    sessionId: string,
    replyText?: string,
    filePath?: string,
    activateWechat = false,
  ) => {
    if (!sessionId) {
      s.pushToast("请先选择一个已授权白名单会话后再演练窗口核验");
      return;
    }
    s.setBusyAction(`pod-rehearse-${sessionId}`);
    const res = await callBackendRpc<{
      receipt: PodRehearsalReceipt;
      pod_status: HardwarePodStatus;
    }>("hardware_pod_rehearse", {
      session_id: sessionId,
      reply_text: replyText ?? "",
      file_path: filePath ?? "",
      stage_clipboard: Boolean(replyText || filePath),
      activate_wechat: activateWechat,
      dispatch_usb: false,
    });
    s.setBusyAction(null);
    if (!res.ok) {
      s.pushToast(res.error.message);
      return;
    }
    s.setHardwarePod(res.data.pod_status);
    const r = res.data.receipt;
    s.pushToast(
      r.interlock.passed
        ? `防错群核验通过（${r.interlock.ocr_engine}）· 拟人停顿 ${r.reading_delay_ms}ms · 已记录演练回执`
        : `${r.interlock.reason}（拟人停顿 ${r.reading_delay_ms}ms）`,
    );
  };

  const handleSanitizePersonalAgent = async () => {
    s.setBusyAction("sanitize-pa");
    const res = await callBackendRpc<{
      report: PersonalHygieneReport;
      sessions: ChatSession[];
      channels: VirtualChannel[];
      proactive_items: ProactiveItem[];
      agent_tasks: AgentTask[];
      memory_profiles: MemoryProfile[];
      owner_voice_profile: OwnerVoiceProfile;
      daemon_status: DaemonRuntimeStatus;
    }>("sanitize_personal_agent", {});
    s.setBusyAction(null);
    if (!res.ok) {
      s.setErrorState(res.error);
      return;
    }
    s.setSessions(res.data.sessions);
    s.setChannels(res.data.channels);
    s.setProactiveItems(res.data.proactive_items);
    s.setAgentTasks(res.data.agent_tasks);
    s.setMemoryProfiles(res.data.memory_profiles);
    s.setOwnerVoiceProfile(res.data.owner_voice_profile);
    s.setDaemonStatus(res.data.daemon_status);
    const r = res.data.report;
    s.pushToast(
      `已清净 ${r.resolved_proactive_items + r.dismissed_noise_tasks} 项噪音、净化 ${r.purged_garbage_memories} 条伪记忆`,
    );
  };

  const handlePollFilehelper = async () => {
    s.setBusyAction("filehelper-poll");
    const res = await callBackendRpc<{
      receipts: FilehelperCommandReceipt[];
      chief_chat_id: string;
      chief_turns: AgentChatTurn[];
      proactive_items: ProactiveItem[];
    }>("filehelper_poll", { force_latest: true, allow_live_model: true });
    s.setBusyAction(null);
    if (!res.ok) {
      s.setErrorState(res.error);
      return;
    }
    if (res.data.chief_chat_id) s.setActiveChatId(res.data.chief_chat_id);
    if (res.data.chief_turns) s.setAgentTurns(res.data.chief_turns);
    if (res.data.proactive_items) s.setProactiveItems(res.data.proactive_items);
    s.pushToast(
      res.data.receipts.length > 0
        ? `已承接 ${res.data.receipts.length} 条文件传输助手随身指令`
        : "文件传输助手暂无新增随身指令",
    );
  };

  const handleSendChiefDirectPrompt = async (promptText: string) => {
    const trimmed = promptText.trim();
    if (!trimmed) return;
    const looksLikeQuestion = /[？?]|(?:谁|什么|哪|怎么|为何|为什么|多少|几条|有没有)/.test(trimmed);
    const isReminder =
      !looksLikeQuestion &&
      /^(?:提醒我?|记得|(?:明早|明天|今晚|下午|上午|半小时后|\d+分钟后|\d+小时后).*(?:提醒|记得|开会|跟进|发|回|交|看房|联系))/.test(
        trimmed,
      );
    if (isReminder) {
      const remLockKey = "chief-reminder";
      if (!s.sendLockRef.current.tryAcquire(remLockKey)) return;
      s.setBusyAction("create-reminder");
      try {
        const rem = await callBackendRpc<{
          item: ProactiveItem;
          items: ProactiveItem[];
          daemon_status: DaemonRuntimeStatus;
        }>("create_manual_reminder", {
          title: trimmed,
          session_id: s.activeSessionId || undefined,
        });
        if (!rem.ok) {
          s.setErrorState(rem.error);
          return;
        }
        s.afterComposerSend(s.activeChatId || s.chiefChatId, promptText);
        s.setProactiveItems(rem.data.items);
        s.setDaemonStatus(rem.data.daemon_status);
        emitLiveSync(["proactive"]);
        let conflictSuffix = "";
        if (rem.data.item.remind_at_ts) {
          const cf = await callBackendRpc<{ conflicts?: AgendaConflict[] }>(
            "agenda_conflicts_check",
            { start_ts: rem.data.item.remind_at_ts, duration_minutes: 30 },
          );
          if (cf.ok && (cf.data.conflicts?.length ?? 0) > 0) {
            conflictSuffix = `（注意：与「${cf.data.conflicts?.[0]?.title ?? "已有安排"}」时间重叠）`;
          }
        }
        s.pushToast(`已设定提醒：${rem.data.item.title}${conflictSuffix}`);
      } finally {
        s.sendLockRef.current.release(remLockKey);
        s.setBusyAction(null);
      }
      return;
    }
    const targetChatId = s.activeChatId || s.chiefChatId || "chat-chief-of-staff";
    const lockKey = `chat:${targetChatId}`;
    if (!s.sendLockRef.current.tryAcquire(lockKey)) return;
    s.switchComposerChat(targetChatId);
    s.setBusyAction("agent-send");
    try {
      const res = await callBackendRpc<{ turns: AgentChatTurn[]; chats: AgentChat[] }>(
        "agent_chat_send",
        { chat_id: targetChatId, text: trimmed, agent: s.agentChoice },
      );
      if (!res.ok) {
        s.setErrorState(res.error);
        return;
      }
      s.afterComposerSend(targetChatId, promptText);
      s.setAgentTurns(res.data.turns);
      s.setAgentChats(res.data.chats);
      emitLiveSync(["turns"]);
    } finally {
      s.sendLockRef.current.release(lockKey);
      s.setBusyAction(null);
    }
  };

  const mapStandingCommitments = (list: StandingCommitment[]): SheetCommitmentItem[] =>
    list.map((item) => ({
      id: item.commitment_id,
      kind: item.kind,
      content: item.text,
      waiting_on: item.waiting_on || "owner",
      due_at_ts: item.due_at_ts ?? null,
      due_hint: item.due_at_ts ? new Date(item.due_at_ts * 1000).toLocaleDateString("zh-CN") : null,
      status: item.status === "active" ? "active" : item.status,
      source_excerpt: item.evidence_excerpt || null,
      created_ts: item.created_at_ts,
      updated_ts: item.updated_at_ts,
    }));

  const buildCommitmentsRadarFallback = (list: StandingCommitment[]): CommitmentsRadarReport => {
    const nowSec = Math.floor(Date.now() / 1000);
    const todayStart = new Date();
    todayStart.setHours(0, 0, 0, 0);
    const todayStartSec = Math.floor(todayStart.getTime() / 1000);
    const i_owe: StandingCommitment[] = [];
    const waiting_on: StandingCommitment[] = [];
    const overdue: StandingCommitment[] = [];
    const fulfilled_today: StandingCommitment[] = [];
    for (const item of list) {
      if (item.status === "fulfilled" || item.status === "closed") {
        if (item.updated_at_ts >= todayStartSec) fulfilled_today.push(item);
        continue;
      }
      if (item.status !== "active") continue;
      if (item.due_at_ts && item.due_at_ts < nowSec) overdue.push(item);
      if (item.waiting_on === "counterparty" || item.waiting_on === "external") {
        waiting_on.push(item);
      } else {
        i_owe.push(item);
      }
    }
    return {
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
    };
  };

  const todayIsoDate = (): string => {
    const d = new Date();
    const y = d.getFullYear();
    const m = String(d.getMonth() + 1).padStart(2, "0");
    const day = String(d.getDate()).padStart(2, "0");
    return `${y}-${m}-${day}`;
  };

  const loadSheetData = async (prof: MemoryProfile) => {
    const scopeId = prof.linked_session_ids[0] || prof.memory_id;
    const includeFamily = prof.circle === "family_inner";
    const [dossierRes, commitRes, journeyRes, graphRes] = await Promise.allSettled([
      callBackendRpc<ContactDossierReport>("get_contact_dossier", {
        session_id: prof.linked_session_ids[0] || undefined,
        memory_id: prof.memory_id.startsWith("transient:") ? undefined : prof.memory_id,
        query: prof.title,
      }),
      callBackendRpc<{ commitments: StandingCommitment[] } | StandingCommitment[]>(
        "commitments_list",
        { scope_id: scopeId, include_family: includeFamily },
      ),
      callBackendRpc<EntityJourneyReport>("get_entity_journey", {
        memory_id: prof.memory_id.startsWith("transient:") ? undefined : prof.memory_id,
        session_id: prof.linked_session_ids[0] || undefined,
        include_family: includeFamily,
      }),
      callBackendRpc<GraphNeighborhood>("get_graph_neighbors", {
        query: prof.title,
        hops: 1,
        include_family: includeFamily,
        limit: 16,
      }),
    ]);

    if (dossierRes.status === "fulfilled" && dossierRes.value.ok) {
      const d = dossierRes.value.data;
      if (d.profile && prof.memory_id.startsWith("transient:")) {
        s.setSheetTransientProfile(d.profile);
      }
      const combined = [...(d.commitments_i_owe ?? []), ...(d.commitments_waiting_on ?? [])];
      if (combined.length > 0) {
        s.setSheetCommitments(mapStandingCommitments(combined));
      }
      if (d.suggested_draft?.trim() && prof.linked_session_ids[0]) {
        const sid = prof.linked_session_ids[0];
        s.setSessionDrafts((prev) => ({
          ...prev,
          [sid]: {
            text: d.suggested_draft.trim(),
            sources: d.sources ?? [],
            sourceKind: "dossier",
            updatedAtTs: Math.floor(Date.now() / 1000),
          },
        }));
      }
    }

    if (commitRes.status === "fulfilled" && commitRes.value.ok) {
      const raw = commitRes.value.data;
      const list = Array.isArray(raw) ? raw : raw.commitments ?? [];
      if (list.length > 0) {
        s.setSheetCommitments(mapStandingCommitments(list));
      }
    } else if (commitRes.status === "fulfilled" && !commitRes.value.ok) {
      console.warn("[MemorySheet360] commitments_list failed:", commitRes.value.error.error_code);
    }

    if (journeyRes.status === "fulfilled" && journeyRes.value.ok) {
      const rep = journeyRes.value.data;
      const view: SheetJourneyView = {
        stall_alert: rep.stalls?.[0]?.summary ?? null,
        events: (rep.events ?? []).map((ev, idx) => ({
          id: ev.source_id || `ev-${idx}`,
          timestamp: ev.timestamp,
          author: ev.actor,
          label: ev.title,
          detail: ev.detail,
          kind: ev.kind,
        })),
      };
      s.setSheetJourney(view);
    } else if (journeyRes.status === "fulfilled" && !journeyRes.value.ok) {
      console.warn("[MemorySheet360] get_entity_journey failed:", journeyRes.value.error.error_code);
    }

    if (graphRes.status === "fulfilled" && graphRes.value.ok) {
      const g = graphRes.value.data;
      const edgeByPeer = new Map<string, { rel: string; evidence: string }>();
      for (const edge of g.edges ?? []) {
        edgeByPeer.set(edge.dst, { rel: edge.rel_label || edge.rel, evidence: edge.evidence_text });
        edgeByPeer.set(edge.src, { rel: edge.rel_label || edge.rel, evidence: edge.evidence_text });
      }
      const neighbors: SheetGraphNeighbor[] = (g.nodes ?? [])
        .filter((node) => node.ref_id !== prof.memory_id)
        .slice(0, 12)
        .map((node) => {
          const edge = edgeByPeer.get(node.id);
          return {
            id: node.id,
            title: node.label,
            relation: edge?.rel || "关联",
            evidence_text: edge?.evidence || node.summary,
            kind: node.kind,
          };
        });
      s.setSheetNeighbors(neighbors);
    } else if (graphRes.status === "fulfilled" && !graphRes.value.ok) {
      console.warn("[MemorySheet360] get_graph_neighbors failed:", graphRes.value.error.error_code);
    }
  };

  const resolveSheetProfile = (target: MemorySheetTarget): MemoryProfile | null => {
    if ("memory_id" in target) {
      return target;
    }
    const { memoryId, sessionId, title } = target;
    if (memoryId) {
      const byId = s.memoryProfiles.find((m) => m.memory_id === memoryId);
      if (byId) return byId;
    }
    if (sessionId) {
      const bySess = s.memoryProfiles.find((m) => m.linked_session_ids.includes(sessionId));
      if (bySess) return bySess;
    }
    const normTitle = title?.trim().toLowerCase();
    if (normTitle) {
      const byTitle = s.memoryProfiles.find((m) => m.title.trim().toLowerCase() === normTitle);
      if (byTitle) return byTitle;
    }
    const matchedSession = sessionId
      ? s.sessions.find((sess) => sess.session_id === sessionId)
      : undefined;
    if (!sessionId && !normTitle) return null;
    return {
      memory_id: `transient:${sessionId || normTitle}`,
      kind: matchedSession?.is_group ? "matter" : "person",
      title: matchedSession?.title || title || "微信联系人",
      subtitle: matchedSession?.is_group ? "微信群聊" : "微信联系人",
      circle: matchedSession?.circle ?? "customer_delivery",
      summary: matchedSession?.last_message_preview || "",
      key_facts: [],
      commitments: [],
      preferences: [],
      linked_session_ids: sessionId ? [sessionId] : [],
      recent_files: [],
      pinned: false,
      manual_notes: "",
      source_count: matchedSession?.message_count ?? 0,
      updated_ts: matchedSession?.last_active_ts ?? Math.floor(Date.now() / 1000),
    };
  };

  const handleOpenMemorySheet = (target: MemorySheetTarget) => {
    const prof = resolveSheetProfile(target);
    if (!prof) {
      s.pushToast("暂未找到对应的联系人档案");
      return;
    }
    const isTransient = prof.memory_id.startsWith("transient:");
    s.setSheetTransientProfile(isTransient ? prof : null);
    s.setSheetProfileId(prof.memory_id);
    s.setSheetCommitments([]);
    s.setSheetJourney(null);
    s.setSheetNeighbors([]);
    if (s.sheetDialogRef.current && !s.sheetDialogRef.current.open) {
      s.sheetDialogRef.current.showModal();
    }
    void loadSheetData(prof);
  };

  const handleCloseMemorySheet = () => {
    s.setSheetProfileId(null);
    s.setSheetTransientProfile(null);
  };

  const handleAddSheetCommitment = async (input: {
    memoryId: string;
    kind: SheetCommitmentKind;
    content: string;
    dueHint: string;
    waitingOn?: "owner" | "counterparty" | "external";
  }) => {
    const prof =
      s.memoryProfiles.find((m) => m.memory_id === input.memoryId) ?? s.sheetTransientProfile;
    const scopeId = prof?.linked_session_ids[0] || input.memoryId;
    const scopeKind = prof?.linked_session_ids[0] ? "session" : "contact";
    s.setBusyAction("sheet-commitment-add");
    const res = await callBackendRpc<{ commitment: StandingCommitment }>(
      "commitment_upsert",
      {
        scope_kind: scopeKind,
        scope_id: scopeId,
        circle: prof?.circle ?? "customer_delivery",
        kind: input.kind,
        waiting_on: input.waitingOn ?? "owner",
        text: input.dueHint ? `${input.content}（${input.dueHint}）` : input.content,
        pinned: true,
      },
    );
    s.setBusyAction(null);
    if (!res.ok) {
      s.pushToast(res.error.message);
      return;
    }
    emitLiveSync(["commitments", "memory"]);
    if (prof) await loadSheetData(prof);
    void refreshCommitmentsRadar(true);
    s.pushToast("已记录生效约定");
  };

  const refreshCommitmentsRadar = async (
    includeFulfilledToday = true,
  ): Promise<CommitmentsRadarReport | null> => {
    s.setBusyAction("commitments-radar");
    const res = await callBackendRpc<CommitmentsRadarReport>("commitments_radar", {
      include_fulfilled_today: includeFulfilledToday,
    });
    if (res.ok) {
      s.setBusyAction(null);
      s.setCommitmentsRadar(res.data);
      return res.data;
    }
    // Graceful fallback before Wave 2B wires commitments_radar
    const fallback = await callBackendRpc<
      { commitments: StandingCommitment[] } | StandingCommitment[]
    >("commitments_list", { include_family: false });
    s.setBusyAction(null);
    if (!fallback.ok) {
      console.warn("[WeSlack] commitments_radar fallback failed:", fallback.error.error_code);
      return null;
    }
    const list = Array.isArray(fallback.data) ? fallback.data : fallback.data.commitments ?? [];
    const built = buildCommitmentsRadarFallback(list);
    s.setCommitmentsRadar(built);
    return built;
  };

  const closeCommitmentWithStatus = async (
    commitmentId: string,
    status: "fulfilled" | "closed",
    closeReason = "owner_completed",
    memoryId?: string,
  ): Promise<boolean> => {
    s.setBusyAction(`commitment-close-${commitmentId}`);
    const res = await callBackendRpc<{ commitment?: StandingCommitment }>("commitment_close", {
      commitment_id: commitmentId,
      status,
      close_reason: closeReason,
    });
    s.setBusyAction(null);
    if (!res.ok) {
      s.pushToast(res.error.message);
      return false;
    }
    emitLiveSync(["commitments", "memory"]);
    void refreshCommitmentsRadar(true);
    if (memoryId) {
      const prof =
        s.memoryProfiles.find((m) => m.memory_id === memoryId) ?? s.sheetTransientProfile;
      if (prof) await loadSheetData(prof);
    }
    s.pushToast(status === "fulfilled" ? "已标记该约定完成履约" : "已收起该条约定");
    return true;
  };

  const handleRetireSheetCommitment = async (
    commitmentId: string,
    memoryId: string,
    status: "fulfilled" | "closed" = "fulfilled",
  ) => {
    await closeCommitmentWithStatus(commitmentId, status, "owner_retired_in_sheet", memoryId);
  };

  const runChiefInvestigate = async (query: string): Promise<EvidenceReport | null> => {
    const clean = query.trim();
    if (!clean) return null;
    s.setBusyAction("chief-investigate");
    const res = await callBackendRpc<EvidenceReport>("chief_investigate", {
      query: clean,
      max_rounds: 2,
      include_family: false,
    });
    s.setBusyAction(null);
    if (!res.ok) {
      s.pushToast(res.error.message);
      return null;
    }
    s.setFastInvestigation(res.data);
    return res.data;
  };

  const cancelAgentChat = async (chatId?: string): Promise<boolean> => {
    const targetId = chatId || s.activeChatId || s.chiefChatId;
    if (!targetId) return false;
    s.setBusyAction("agent-cancel");
    const res = await callBackendRpc<{ cancelled: boolean }>("agent_chat_cancel", {
      chat_id: targetId,
    });
    s.setBusyAction(null);
    if (!res.ok) {
      s.pushToast(res.error.message);
      return false;
    }
    await s.loadAgentTurns(targetId);
    s.pushToast("已停止当前生成");
    return true;
  };

  const loadSessionDraft = async (sessionId: string): Promise<SessionDraftRecord | null> => {
    if (!sessionId) return null;
    const res = await callBackendRpc<{ draft: SessionDraftRecord | null }>("session_draft_get", {
      session_id: sessionId,
    });
    if (!res.ok || !res.data.draft) return null;
    const rec = res.data.draft;
    if (rec.draft_text.trim()) {
      s.setSessionDrafts((prev) => ({
        ...prev,
        [sessionId]: {
          text: rec.draft_text,
          sources: prev[sessionId]?.sources ?? [],
          sourceKind: rec.source_kind,
          updatedAtTs: rec.updated_at_ts,
        },
      }));
    }
    return rec;
  };

  const saveSessionDraft = async (
    sessionId: string,
    draftText: string,
    sourceKind = "manual",
  ): Promise<boolean> => {
    if (!sessionId) return false;
    s.setSessionDrafts((prev) => ({
      ...prev,
      [sessionId]: {
        text: draftText,
        sources: prev[sessionId]?.sources ?? [],
        sourceKind,
        updatedAtTs: Math.floor(Date.now() / 1000),
      },
    }));
    const res = await callBackendRpc<{ draft: SessionDraftRecord }>("session_draft_save", {
      session_id: sessionId,
      draft_text: draftText,
      source_kind: sourceKind,
    });
    if (!res.ok) {
      console.warn("[WeSlack] session_draft_save failed:", res.error.error_code);
      return false;
    }
    return true;
  };

  const clearSessionDraft = async (sessionId: string): Promise<boolean> => {
    if (!sessionId) return false;
    s.setSessionDrafts((prev) => {
      const next = { ...prev };
      delete next[sessionId];
      return next;
    });
    const res = await callBackendRpc<{ cleared: boolean }>("session_draft_clear", {
      session_id: sessionId,
    });
    if (!res.ok) {
      console.warn("[WeSlack] session_draft_clear failed:", res.error.error_code);
      return false;
    }
    return true;
  };

  const generateFollowupDraftPreview = async (
    sessionId: string,
    sessionTitle?: string,
  ): Promise<{ draft: string; sources: string[]; bundle?: DualStrategyReplyBundle | null } | null> => {
    if (!sessionId) return null;
    s.setBusyAction(`followup-${sessionId}`);
    const res = await callBackendRpc<{
      draft_text?: string;
      draft?: string;
      sources?: string[];
      source_kind?: string;
      bundle?: DualStrategyReplyBundle | null;
    }>("followup_draft_generate", { session_id: sessionId, save: true });
    s.setBusyAction(null);
    if (!res.ok) {
      s.pushToast(res.error.message);
      return null;
    }
    const bundle = res.data.bundle ?? null;
    const draft = (res.data.draft_text ?? res.data.draft ?? bundle?.suggested_reply ?? "").trim();
    const sources = Array.isArray(res.data.sources) ? res.data.sources : (bundle?.sources ?? []);
    if (!draft) {
      s.pushToast("暂未生成可编辑回复");
      return null;
    }
    s.setSessionDrafts((prev) => ({
      ...prev,
      [sessionId]: {
        text: draft,
        sources,
        sourceKind: res.data.source_kind ?? bundle?.source_kind ?? "followup",
        updatedAtTs: Math.floor(Date.now() / 1000),
        bundle,
      },
    }));
    s.pushToast(`已按你的口吻为「${sessionTitle || "该聊天"}」生成双策略建议，可先核对再复制`);
    return { draft, sources, bundle };
  };

  const handleGenerateFollowupDraft = async (sessionId: string, sessionTitle?: string) => {
    await generateFollowupDraftPreview(sessionId, sessionTitle);
  };

  const refreshAgendaAvailability = async (
    dateStr?: string,
    durationMinutes = 30,
  ): Promise<AgendaSlot[]> => {
    const targetDate = dateStr || todayIsoDate();
    const res = await callBackendRpc<{ date: string; slots: AgendaSlot[] }>("agenda_availability", {
      date: targetDate,
      duration_minutes: durationMinutes,
    });
    if (!res.ok) {
      console.warn("[WeSlack] agenda_availability failed:", res.error.error_code);
      return [];
    }
    const slots = res.data.slots ?? [];
    s.setAgendaSlots(slots);
    return slots;
  };

  const checkAgendaConflict = async (
    startTs: number,
    durationMinutes = 30,
  ): Promise<AgendaConflict[]> => {
    const res = await callBackendRpc<{ conflicts: AgendaConflict[] }>("agenda_conflicts_check", {
      start_ts: startTs,
      duration_minutes: durationMinutes,
    });
    if (!res.ok) return [];
    return res.data.conflicts ?? [];
  };

  const refreshDailyRhythmBrief = async (
    mode: "auto" | "morning" | "evening" = "auto",
    forceRefresh = false,
  ): Promise<DailyRhythmBrief | null> => {
    s.setBusyAction("personal-brief");
    const res = await callBackendRpc<DailyRhythmBrief>("get_daily_rhythm_brief", {
      mode,
      force_refresh: forceRefresh,
    });
    if (res.ok) {
      s.setBusyAction(null);
      s.setDailyRhythmBrief(res.data);
      if (res.data.agenda_slots?.length) {
        s.setAgendaSlots(res.data.agenda_slots);
      }
      s.pushToast("已更新今日分身简报");
      return res.data;
    }
    // Graceful fallback before Wave 2B wires get_daily_rhythm_brief
    const [briefRes, slots] = await Promise.all([
      callBackendRpc<{ brief: PersonalBriefReport }>("generate_personal_brief", {}),
      refreshAgendaAvailability(undefined, 30),
    ]);
    s.setBusyAction(null);
    if (!briefRes.ok) {
      s.pushToast(briefRes.error.message);
      return null;
    }
    const b = briefRes.data.brief;
    s.setPersonalBrief(b);
    const synthesized: DailyRhythmBrief = {
      brief_id: `brief-${todayIsoDate()}`,
      date_key: todayIsoDate(),
      mode,
      generated_at_ts: Math.floor(Date.now() / 1000),
      headline: b.headline,
      must_decide: b.pending_confirmations.map((title) => ({ title })),
      agenda_slots: slots,
      conflicts: [],
      waiting_nudges: b.urgent_commitments.map((title) => ({ title })),
      fact_conflicts: b.conflict_warnings.map((title) => ({ title })),
      closed_today: [],
      slipped_today: [],
      family_care_local: [],
    };
    s.setDailyRhythmBrief(synthesized);
    s.pushToast("已生成今日分身简报");
    return synthesized;
  };

  const resolveSessionMedia = async (
    sessionId: string,
    limit = 60,
  ): Promise<ResolvedSessionMediaItem[]> => {
    if (!sessionId) return [];
    const res = await callBackendRpc<{
      session_id: string;
      count: number;
      items: ResolvedSessionMediaItem[];
    }>("resolve_session_media", { session_id: sessionId, limit });
    if (!res.ok) {
      console.warn("[WeSlack] resolve_session_media failed:", res.error.error_code);
      return [];
    }
    const items = res.data.items ?? [];
    s.setSessionMediaCache((prev) => ({ ...prev, [sessionId]: items }));
    return items;
  };

  const createSafeSnapshot = async (kind = "manual"): Promise<SnapshotInfo | null> => {
    s.setBusyAction("snapshot-create");
    const res = await callBackendRpc<SnapshotInfo>("snapshot_create", { kind });
    s.setBusyAction(null);
    if (!res.ok) {
      s.pushToast(res.error.message);
      return null;
    }
    s.setTrustState((prev) => ({ ...prev, lastSnapshotPath: res.data.path }));
    s.pushToast(
      res.data.integrity_ok
        ? `已完成本机安全备份（${res.data.filename}）`
        : `已生成备份文件 ${res.data.filename}`,
    );
    return res.data;
  };

  const loadTrustAndUsage = async (days = 30): Promise<void> => {
    s.setTrustState((prev) => ({ ...prev, loading: true }));
    const [auditRes, verifyRes, usageRes, rulesRes] = await Promise.allSettled([
      callBackendRpc<{ events: AuditEventRecord[] }>("audit_events_list", { limit: 30 }),
      callBackendRpc<AuditVerifyReport>("audit_verify", {}),
      callBackendRpc<AiUsageSummary>("get_ai_usage_summary", { days }),
      callBackendRpc<LearnedRulesReport>("learned_rules_list", {}),
    ]);
    s.setTrustState((prev) => ({
      ...prev,
      auditEvents:
        auditRes.status === "fulfilled" && auditRes.value.ok ? auditRes.value.data.events ?? [] : prev.auditEvents,
      auditVerified:
        verifyRes.status === "fulfilled" && verifyRes.value.ok ? verifyRes.value.data : prev.auditVerified,
      aiUsage:
        usageRes.status === "fulfilled" && usageRes.value.ok ? usageRes.value.data : prev.aiUsage,
      learnedRules:
        rulesRes.status === "fulfilled" && rulesRes.value.ok ? rulesRes.value.data.rules ?? [] : prev.learnedRules,
      totalFeedbackEvents:
        rulesRes.status === "fulfilled" && rulesRes.value.ok
          ? rulesRes.value.data.total_feedback_events ?? 0
          : prev.totalFeedbackEvents,
      styleSummary:
        rulesRes.status === "fulfilled" && rulesRes.value.ok
          ? rulesRes.value.data.style_summary ?? ""
          : prev.styleSummary,
      loading: false,
    }));
  };

  const saveAiBudgetConfig = async (input: {
    scope_type?: string;
    limit_micro: number;
    currency?: string;
    period?: string;
    enforce_block?: boolean;
  }): Promise<boolean> => {
    s.setBusyAction("save-ai-budget");
    const res = await callBackendRpc<{ saved: boolean; summary?: AiUsageSummary }>(
      "save_ai_budget",
      {
        scope_type: input.scope_type ?? "global",
        limit_micro: input.limit_micro,
        currency: input.currency ?? "USD",
        period: input.period ?? "monthly",
        enforce_block: input.enforce_block ?? false,
      },
    );
    s.setBusyAction(null);
    if (!res.ok) {
      s.pushToast(res.error.message);
      return false;
    }
    if (res.data.summary) {
      s.setTrustState((prev) => ({ ...prev, aiUsage: res.data.summary ?? prev.aiUsage }));
    }
    s.pushToast("已保存每月 AI 花费上限提醒");
    return true;
  };

  const resetLearnedRule = async (ruleId: string): Promise<boolean> => {
    if (!ruleId) return false;
    s.setBusyAction(`reset-rule-${ruleId}`);
    const res = await callBackendRpc<{ ok: boolean }>("reset_learned_rule", {
      rule_id: ruleId,
    });
    s.setBusyAction(null);
    if (!res.ok) {
      s.pushToast("已记录重置请求，待后台同步生效");
      return false;
    }
    s.setTrustState((prev) => ({
      ...prev,
      learnedRules: prev.learnedRules.filter((r) => r.rule_id !== ruleId),
    }));
    s.pushToast("已恢复该类提醒");
    return true;
  };

  const resolveFactConflict = async (input: {
    memoryId: string;
    factId?: string;
    winningClaim: string;
  }): Promise<boolean> => {
    s.setBusyAction(`resolve-conflict-${input.memoryId}`);
    const res = await callBackendRpc<{ ok: boolean; memory_id: string }>("resolve_fact_conflict", {
      memory_id: input.memoryId,
      fact_id: input.factId,
      winning_claim: input.winningClaim,
    });
    s.setBusyAction(null);
    if (!res.ok) {
      s.pushToast(res.error.message);
      return false;
    }
    s.setMemoryProfiles((prev) =>
      prev.map((m) =>
        m.memory_id === input.memoryId
          ? {
              ...m,
              conflict_alerts: (m.conflict_alerts ?? []).filter(
                (a) => !a.includes(input.winningClaim),
              ),
            }
          : m,
      ),
    );
    emitLiveSync(["memory"]);
    s.pushToast("已确认以最新说法为准");
    return true;
  };

  const handleToggleSessionPause = async (sessionId: string, currentlyPaused: boolean) => {
    if (!sessionId) return;
    s.setBusyAction(`pause-${sessionId}`);
    const hours = s.proactiveSettings?.owner_takeover_pause_hours ?? 6;
    const method = currentlyPaused ? "session_agent_resume" : "session_agent_pause";
    const res = await callBackendRpc<{
      session_id?: string;
      agent_paused_until?: number;
      pause_reason?: string;
    }>(
      method,
      currentlyPaused
        ? { session_id: sessionId }
        : { session_id: sessionId, hours, reason: "owner_manual_pause" },
    );
    s.setBusyAction(null);
    if (!res.ok) {
      s.pushToast(res.error.message);
      return;
    }
    const nextPausedUntil = currentlyPaused
      ? 0
      : (res.data.agent_paused_until ?? Math.floor(Date.now() / 1000) + hours * 3600);
    s.setSessions((prev) =>
      prev.map((sess) =>
        sess.session_id === sessionId
          ? {
              ...sess,
              agent_paused_until: nextPausedUntil,
              pause_reason: currentlyPaused ? "" : (res.data.pause_reason ?? "owner_manual_pause"),
            }
          : sess,
      ),
    );
    emitLiveSync(["proactive", "channels"]);
    s.pushToast(
      currentlyPaused ? "已恢复该会话自动跟进" : `已暂停该会话自动跟进 ${hours} 小时`,
    );
  };

  const refreshLivingBrain = async (): Promise<LivingBrainSnapshot | null> => {
    s.setBrainLoading(true);
    const res = await callBackendRpc<LivingBrainSnapshot>("get_living_brain", {});
    s.setBrainLoading(false);
    if (!res.ok) {
      console.warn("[WeSlack] get_living_brain failed:", res.error.error_code);
      return null;
    }
    s.setLivingBrain(res.data);
    return res.data;
  };

  const refreshDailyPulse = async (forceRefresh = true): Promise<DailyPulseReport | null> => {
    s.setBusyAction("daily-pulse");
    const res = await callBackendRpc<DailyPulseReport>("get_daily_pulse", {
      force_refresh: forceRefresh,
    });
    s.setBusyAction(null);
    if (!res.ok) {
      console.warn("[WeSlack] get_daily_pulse failed:", res.error.error_code);
      return null;
    }
    s.setDailyPulse(res.data);
    return res.data;
  };

  const undoBrainRevision = async (revisionId: string): Promise<boolean> => {
    if (!revisionId) return false;
    s.setBusyAction(`undo-brain-${revisionId}`);
    const res = await callBackendRpc<{ ok: boolean; restored_key: string; summary: string }>(
      "undo_brain_revision",
      { revision_id: revisionId },
    );
    s.setBusyAction(null);
    if (!res.ok) {
      s.pushToast(res.error.message || "撤回未成功，请刷新后重试");
      return false;
    }
    s.setPersonalTurns((prev) =>
      prev.map((t) =>
        t.diff_receipt?.revision_id === revisionId ? { ...t, undone: true } : t,
      ),
    );
    void s.refreshLivingBrainSilent();
    void s.refreshDailyPulseSilent(true);
    emitLiveSync(["memory", "proactive"]);
    s.pushToast(res.data.summary || "已撤销这次分身大脑改动");
    return true;
  };

  const saveLivingBrainFile = async (
    key: WritableLivingBrainFileKey,
    content: string,
    reason = "主理人手动编辑",
  ): Promise<{ ok: boolean; revision_id: string; char_count: number; char_budget: number } | null> => {
    s.setBusyAction(`save-brain-${key}`);
    const res = await callBackendRpc<{
      ok: boolean;
      revision_id: string;
      char_count: number;
      char_budget: number;
    }>("save_living_brain_file", { key, content, reason });
    s.setBusyAction(null);
    if (!res.ok) {
      s.pushToast(res.error.message || "保存失败，请检查字数后重试");
      return null;
    }
    void s.refreshLivingBrainSilent();
    void s.refreshDailyPulseSilent(false);
    emitLiveSync(["memory"]);
    const revId = res.data.revision_id;
    s.pushToast("已保存分身大脑设定", revId ? { label: "撤销", onUndo: () => void undoBrainRevision(revId) } : undefined);
    return res.data;
  };

  const runSleepTimeCompute = async (force = true): Promise<SleepTimeReport | null> => {
    s.setSleepRunning(true);
    s.setBusyAction("sleep-compute");
    const res = await callBackendRpc<SleepTimeReport>("run_sleep_time_compute", { force });
    s.setSleepRunning(false);
    s.setBusyAction(null);
    if (!res.ok) {
      s.pushToast(res.error.message || "整理提纯暂未完成，请稍后重试");
      return null;
    }
    void s.refreshLivingBrainSilent();
    void s.refreshDailyPulseSilent(true);
    void refreshCommitmentsRadar(true);
    emitLiveSync(["memory", "commitments", "proactive"]);
    s.pushToast(
      res.data.summary ||
        `已提纯记忆（发现 ${res.data.commitments_mined} 条约定、整理 ${res.data.facts_consolidated} 条关键事实）`,
    );
    return res.data;
  };

  const refreshWatchers = async (): Promise<AgentWatcher[]> => {
    const res = await callBackendRpc<{ watchers: AgentWatcher[] }>("watchers_list", {});
    if (!res.ok) {
      console.warn("[WeSlack] watchers_list failed:", res.error.error_code);
      return [];
    }
    s.setLivingBrain((prev) => (prev ? { ...prev, watchers: res.data.watchers } : prev));
    return res.data.watchers;
  };

  const upsertWatcher = async (input: WatcherUpsertInput): Promise<AgentWatcher | null> => {
    s.setBusyAction("watcher-upsert");
    const res = await callBackendRpc<{
      ok: boolean;
      watcher: AgentWatcher;
      revision_id?: string;
    }>("watcher_upsert", { ...input });
    s.setBusyAction(null);
    if (!res.ok) {
      s.pushToast(res.error.message || "保存盯梢规则失败，请重试");
      return null;
    }
    void s.refreshLivingBrainSilent();
    void s.refreshDailyPulseSilent(true);
    emitLiveSync(["memory", "proactive"]);
    const revId = res.data.revision_id;
    s.pushToast(
      `已保存盯梢规则：${res.data.watcher.title}`,
      revId ? { label: "撤销", onUndo: () => void undoBrainRevision(revId) } : undefined,
    );
    return res.data.watcher;
  };

  const deleteWatcher = async (watcherId: string): Promise<boolean> => {
    if (!watcherId) return false;
    s.setBusyAction(`watcher-del-${watcherId}`);
    const res = await callBackendRpc<{ ok: boolean }>("watcher_delete", {
      watcher_id: watcherId,
    });
    s.setBusyAction(null);
    if (!res.ok) {
      s.pushToast(res.error.message || "删除盯梢规则失败，请重试");
      return false;
    }
    s.setLivingBrain((prev) =>
      prev
        ? { ...prev, watchers: prev.watchers.filter((w) => w.watcher_id !== watcherId) }
        : prev,
    );
    void s.refreshDailyPulseSilent(true);
    emitLiveSync(["memory", "proactive"]);
    s.pushToast("已移除这条盯梢规则");
    return true;
  };

  const sendPersonalAgentTurn = async (
    message: string,
    options?: {
      quickAction?: "summarize" | "suggest_reply" | "extract_order";
      sessionId?: string;
    },
  ): Promise<PersonalTurnResult | null> => {
    const trimmed = message.trim();
    const quickAction = options?.quickAction;
    if (!trimmed && !quickAction) return null;
    const targetChatId = s.activeChatId || s.chiefChatId || "chat-chief-of-staff";
    const lockKey = `personal-turn:${targetChatId}`;
    if (!s.sendLockRef.current.tryAcquire(lockKey)) return null;

    const displayUserText =
      trimmed ||
      (quickAction === "summarize"
        ? "总结当前会话"
        : quickAction === "suggest_reply"
          ? "生成回复建议"
          : "提取订单");
    const nowTs = Math.floor(Date.now() / 1000);
    const userTurnId = `pt-u-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
    const pendingTurnId = `pt-a-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
    const userTurn: LivingThreadTurn = {
      turn_id: userTurnId,
      role: "user",
      text: displayUserText,
      created_ts: nowTs,
      status: "done",
    };
    const pendingTurn: LivingThreadTurn = {
      turn_id: pendingTurnId,
      role: "agent",
      text: "",
      created_ts: nowTs,
      status: "running",
    };
    s.setPersonalTurns((prev) => [...prev.slice(-38), userTurn, pendingTurn]);
    s.afterComposerSend(targetChatId, message);
    s.setBusyAction("personal-turn");

    try {
      const res = await callBackendRpc<PersonalTurnResult>("personal_agent_turn", {
        message: displayUserText,
        chat_id: targetChatId,
        session_id: options?.sessionId || s.activeSessionId || undefined,
        quick_action: quickAction,
      });
      if (!res.ok) {
        s.setPersonalTurns((prev) =>
          prev.map((t) =>
            t.turn_id === pendingTurnId
              ? {
                  ...t,
                  status: "failed",
                  text: `${res.error.message} ${res.error.hint || "请稍后重试。"}`.trim(),
                }
              : t,
          ),
        );
        return null;
      }

      const data = res.data;
      const suggested = extractSuggestedReply(data.reply_text);
      s.setPersonalTurns((prev) =>
        prev.map((t) =>
          t.turn_id === pendingTurnId
            ? {
                turn_id: data.turn_id || pendingTurnId,
                role: "agent",
                text: data.reply_text,
                created_ts: Math.floor(Date.now() / 1000),
                route: data.route,
                status: "done",
                diff_receipt: data.diff_receipt ?? null,
                investigation: data.investigation ?? null,
                delegated_chat_id: data.delegated_chat_id ?? null,
                dual_reply_bundle: data.dual_reply_bundle ?? null,
                suggested_reply: suggested,
              }
            : t,
        ),
      );
      void s.refreshDailyTokenMeterSilent();

      if (data.diff_receipt) {
        void s.refreshLivingBrainSilent();
        emitLiveSync(["memory"]);
      }
      if (data.pulse_refresh_needed) {
        void s.refreshDailyPulseSilent(true);
        void refreshCommitmentsRadar(true);
        emitLiveSync(["proactive", "commitments"]);
      }

      if (data.route === "deep_delegate") {
        const delegateId = data.delegated_chat_id || targetChatId;
        s.switchComposerChat(delegateId);
        const sent = await callBackendRpc<{ turns: AgentChatTurn[]; chats: AgentChat[] }>(
          "agent_chat_send",
          { chat_id: delegateId, text: displayUserText, agent: s.agentChoice },
        );
        if (sent.ok) {
          s.setAgentTurns(sent.data.turns);
          s.setAgentChats(sent.data.chats);
          emitLiveSync(["turns"]);
        } else {
          s.pushToast(sent.error.message);
        }
      }
      return data;
    } finally {
      s.sendLockRef.current.release(lockKey);
      s.setBusyAction(null);
    }
  };

  const clearConversation = async (): Promise<void> => {
    const targetChatId = s.activeChatId || s.chiefChatId || "chat-chief-of-staff";
    s.setPersonalTurns([]);
    s.setAgentTurns([]);
    s.setFastInvestigation(null);
    const res = await callBackendRpc<{ cleared: number; chat_id: string }>(
      "clear_agent_chat_turns",
      { chat_id: targetChatId },
    );
    if (!res.ok) {
      console.warn("[WeSlack] clear_agent_chat_turns failed:", res.error.error_code);
    }
    s.pushToast("已清空当前分身对话记录（微信原始聊天与长期记忆均保留）");
  };

  const completePulseCard = async (card: DailyPulseCard): Promise<void> => {
    s.setDailyPulse((prev) =>
      prev ? { ...prev, cards: prev.cards.filter((c) => c.card_id !== card.card_id) } : prev,
    );
    if (card.task_id) {
      await s.handleCompleteAgentTask(card.task_id);
    } else if (card.commitment_id) {
      await closeCommitmentWithStatus(card.commitment_id, "fulfilled", "owner_pulse_done");
    } else if (card.proactive_item_id || card.source_id) {
      await s.handleActProactiveItem(card.proactive_item_id || card.source_id || "", "done");
    }
    void s.refreshDailyPulseSilent(true);
  };

  const dismissPulseCardWithLearn = async (card: DailyPulseCard): Promise<void> => {
    s.setDailyPulse((prev) =>
      prev
        ? {
            ...prev,
            cards: prev.cards.filter(
              (c) =>
                c.card_id !== card.card_id &&
                !(card.session_id && c.session_id === card.session_id && c.badge === card.badge),
            ),
          }
        : prev,
    );
    if (card.task_id) {
      await s.handleDismissAgentTask(card.task_id);
    } else if (card.commitment_id) {
      await closeCommitmentWithStatus(card.commitment_id, "closed", "owner_pulse_dismissed");
    } else if (card.proactive_item_id || card.source_id) {
      await s.handleActProactiveItem(card.proactive_item_id || card.source_id || "", "dismiss");
    }
    const targetName = card.session_title || card.contact_name || "这类消息";
    const ruleMsg = `别再报这类提醒：${targetName}（${card.badge}）`;
    const learned = await callBackendRpc<PersonalTurnResult>("personal_agent_turn", {
      message: ruleMsg,
      chat_id: s.chiefChatId || "chat-chief-of-staff",
    });
    if (learned.ok && learned.data.diff_receipt) {
      const receipt = learned.data.diff_receipt;
      s.setPersonalTurns((prev) => [
        ...prev.slice(-39),
        {
          turn_id: learned.data.turn_id || `pt-learn-${Date.now()}`,
          role: "agent",
          text: learned.data.reply_text || `记住了，以后不再报「${targetName}」这类打扰。`,
          created_ts: Math.floor(Date.now() / 1000),
          route: "nl_config",
          status: "done",
          diff_receipt: receipt,
        },
      ]);
      void s.refreshLivingBrainSilent();
      if (receipt.revision_id) {
        s.pushToast(`已学会：以后少报「${targetName}」这类消息`, {
          label: "撤销",
          onUndo: () => void undoBrainRevision(receipt.revision_id),
        });
      }
    }
    void s.refreshDailyPulseSilent(true);
  };

  return {
    refreshLivingBrain,
    refreshDailyPulse,
    saveLivingBrainFile,
    undoBrainRevision,
    runSleepTimeCompute,
    refreshWatchers,
    upsertWatcher,
    deleteWatcher,
    sendPersonalAgentTurn,
    clearConversation,
    completePulseCard,
    dismissPulseCardWithLearn,
    handleSanitizePersonalAgent,
    handlePollFilehelper,
    handleSendChiefDirectPrompt,
    handleOpenMemorySheet,
    handleCloseMemorySheet,
    handleAddSheetCommitment,
    handleRetireSheetCommitment,
    handleGenerateFollowupDraft,
    handleToggleSessionPause,
    runChiefInvestigate,
    cancelAgentChat,
    loadSessionDraft,
    saveSessionDraft,
    clearSessionDraft,
    generateFollowupDraftPreview,
    refreshCommitmentsRadar,
    closeCommitmentWithStatus,
    refreshDailyRhythmBrief,
    refreshAgendaAvailability,
    checkAgendaConflict,
    resolveSessionMedia,
    createSafeSnapshot,
    loadTrustAndUsage,
    saveAiBudgetConfig,
    resetLearnedRule,
    resolveFactConflict,
    handleCopyDraft,
    handleControlLocalRuntime,
    handleRefreshLocalRuntime,
    handleRehearseHardwarePod,
    handleRunHybridSearch,
    openSettingsModal,
    handleSaveSettings,
    handleApplyProviderPreset,
    handleCreateAgentChat,
    handleSendAgentMessage,
    handleSavePersona,
    handleGenerateBrief,
    handleAddSubscription,
    handleToggleSubscription,
    handleDeleteSubscription,
    handlePruneTasks,
    handleLoadTaskDeliverables,
    handleMuteSession,
    handleStageMaterial,
    handleSelectAgentChat,
    handleRespondPermission,
    handleClearAlwaysAllowed,
    handleTranscribeSessionVoices,
    handleMuteChannel,
    handleTranscribeVoiceMessage,
    handleExtractImageText,
    handleSetSessionCircle,
    handleSyncVaultSessions,
    handleSyncBeeperSessions,
    handleSyncBeeperHistory,
    handleSyncVaultHistory,
    handleRefreshClusters,
    handleToggleTodo,
    handleSaveTodoTitle,
    handleDeleteTodo,
    handleExportTodoIcs,
    handleSynthesizeMemories,
    handleCreateMemoryProfile,
    handleSaveMemoryNote,
    handleDeleteMemoryProfile,
    handleSyncContactMoments,
    handleSearchMaterials,
    handleAddMaterial,
    handleScanMaterialDir,
    handleSyncWechatFavorites,
    handleDeleteMaterial,
    handlePromoteEntryTodos,
    handlePromoteEntryToMemory,
    handleSearchArchiveEntries,
    handleApplyDenoiseAll,
    handleRebuildVectors,
    handleOnboardingActivate,
    handleSubmitCloudWaitlist,
  };
}
