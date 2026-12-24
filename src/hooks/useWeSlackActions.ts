import type { FormEvent } from "react";
import { callBackendRpc } from "../lib/bridge";
import { copyTextWithFallback } from "../lib/clipboard";
import { CIRCLE_META, toProviderDraft, TRIAGE_INBOX_CHANNEL_ID } from "../lib/formatters";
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
  AgentChat,
  AgentChatTurn,
  AgentContextRef,
  AgentDeliverables,
  AgentTask,
  AnalysisEntry,
  AppSettings,
  ChatSession,
  CircleTier,
  ContactMomentItem,
  DaemonRuntimeStatus,
  EntityJourneyReport,
  FilehelperCommandReceipt,
  GraphNeighborhood,
  HardwarePodStatus,
  HybridSearchResponse,
  ImageOcrRecord,
  LocalRuntimeStatus,
  MaterialAsset,
  MaterialStageResult,
  MemoryProfile,
  MessageSpan,
  NormalizedMessage,
  OwnerVoiceProfile,
  PersonalAgentPersona,
  PersonalBriefReport,
  PersonalHygieneReport,
  PodRehearsalReceipt,
  ProactiveItem,
  ProactiveSettings,
  ProviderPresetItem,
  PublicProviderSettings,
  StandingCommitment,
  ThreadClusterCard,
  VaultStatusReport,
  VirtualChannel,
  VoiceTranscriptRecord,
  WatchSubscription,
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
    const res = await callBackendRpc<{ settings: AppSettings }>("save_settings", {
      settings: s.settings,
    });
    if (!res.ok) {
      s.setBusyAction(null);
      s.setErrorState(res.error);
      s.settingsDialogRef.current?.close();
      return;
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
    s.settingsDialogRef.current?.close();
    s.pushToast("本地白名单、模型与连接器配置已保存");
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
        s.pushToast(`已设定提醒：${rem.data.item.title}`);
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
      due_hint: item.due_at_ts ? new Date(item.due_at_ts * 1000).toLocaleDateString("zh-CN") : null,
      status: item.status === "active" ? "active" : "retired",
      source_excerpt: item.evidence_excerpt || null,
      created_ts: item.created_at_ts,
      updated_ts: item.updated_at_ts,
    }));

  const loadSheetData = async (prof: MemoryProfile) => {
    const scopeId = prof.linked_session_ids[0] || prof.memory_id;
    const includeFamily = prof.circle === "family_inner";
    const [commitRes, journeyRes, graphRes] = await Promise.allSettled([
      callBackendRpc<{ commitments: StandingCommitment[] } | StandingCommitment[]>(
        "commitments_list",
        { scope_id: scopeId, include_family: includeFamily },
      ),
      callBackendRpc<EntityJourneyReport>("get_entity_journey", {
        memory_id: prof.memory_id,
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

    if (commitRes.status === "fulfilled" && commitRes.value.ok) {
      const raw = commitRes.value.data;
      const list = Array.isArray(raw) ? raw : raw.commitments ?? [];
      s.setSheetCommitments(mapStandingCommitments(list));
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

  const handleOpenMemorySheet = (prof: MemoryProfile) => {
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
  };

  const handleAddSheetCommitment = async (input: {
    memoryId: string;
    kind: SheetCommitmentKind;
    content: string;
    dueHint: string;
  }) => {
    const prof = s.memoryProfiles.find((m) => m.memory_id === input.memoryId);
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
    s.pushToast("已记录生效约定");
  };

  const handleRetireSheetCommitment = async (commitmentId: string, memoryId: string) => {
    s.setBusyAction(`sheet-retire-${commitmentId}`);
    const res = await callBackendRpc<StandingCommitment>("commitment_close", {
      commitment_id: commitmentId,
      status: "closed",
      close_reason: "owner_retired_in_sheet",
    });
    s.setBusyAction(null);
    if (!res.ok) {
      s.pushToast(res.error.message);
      return;
    }
    emitLiveSync(["commitments", "memory"]);
    const prof = s.memoryProfiles.find((m) => m.memory_id === memoryId);
    if (prof) await loadSheetData(prof);
    s.pushToast("已收起该条约定");
  };

  const handleGenerateFollowupDraft = async (sessionId: string, sessionTitle?: string) => {
    if (!sessionId) return;
    s.setBusyAction(`followup-${sessionId}`);
    const res = await callBackendRpc<{ draft_text?: string; draft?: string }>(
      "followup_draft_generate",
      { session_id: sessionId, save: false },
    );
    s.setBusyAction(null);
    if (!res.ok) {
      s.pushToast(res.error.message);
      return;
    }
    const text = (res.data.draft_text ?? res.data.draft ?? "").trim();
    if (!text) {
      s.pushToast("暂无可拟复内容");
      return;
    }
    const copied = await copyTextWithFallback(text);
    s.pushToast(
      copied
        ? `已拟复「${sessionTitle || "该会话"}」跟进话术并复制（绝不自动发出）`
        : "已生成拟复话术，请手动复制",
    );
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

  return {
    handleSanitizePersonalAgent,
    handlePollFilehelper,
    handleSendChiefDirectPrompt,
    handleOpenMemorySheet,
    handleCloseMemorySheet,
    handleAddSheetCommitment,
    handleRetireSheetCommitment,
    handleGenerateFollowupDraft,
    handleToggleSessionPause,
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
