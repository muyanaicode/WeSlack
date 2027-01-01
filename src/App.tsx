import { useMemo, useRef, type FormEvent, type KeyboardEvent, type ReactElement } from "react";
import {
  BrandLogoMark,
  IconAlert,
  IconHelp,
  IconLock,
  IconSearch,
  IconSettings,
  IconSidebarMode,
} from "./components/Icons";
import { AgentChatView } from "./features/AgentChatView";
import { ChannelsView } from "./features/ChannelsView";
import { ChiefOfStaffView } from "./features/ChiefOfStaffView";
import { CommandPaletteDialog } from "./features/CommandPaletteDialog";
import { HelpAndPlansDialogs } from "./features/HelpAndPlansDialogs";
import { LivingBrainView } from "./features/LivingBrainView";
import { MemoryHubView } from "./features/MemoryHubView";
import { MemorySheet360Dialog } from "./features/MemorySheet360Dialog";
import { OnboardingOverlay } from "./features/OnboardingOverlay";
import { SalesDeliverablesDialog } from "./features/SalesDeliverablesDialog";
import { SettingsDialog } from "./features/SettingsDialog";
import { TokenMeterBar } from "./features/TokenMeterBar";
import { createWeSlackActions } from "./hooks/useWeSlackActions";
import { CLOUD_CATALOG, useWeSlackState } from "./hooks/useWeSlackState";
import { callBackendRpc } from "./lib/bridge";
import { copyTextWithFallback } from "./lib/clipboard";
import { describeDataDestination } from "./lib/formatters";
import { ConfirmActionDialog, UndoToastRegion } from "./ui/Primitives";
import {
  ContextualTooltip,
  DevicePairingOtpDialog,
  LiveMetricNumber,
} from "./ui/primitives/index";
import type {
  AnalysisEntry,
  ChatSession,
  CrmQuoteDeliveryReceipt,
} from "./types";

export function App(): ReactElement {
  const s = useWeSlackState();
  const a = createWeSlackActions(s);

  const handleAnalyzePaste = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    const trimmed = s.pasteText.trim();
    if (!trimmed) {
      s.setPasteStatus("请先粘贴需要清洗或深析的文本内容。");
      s.pasteTextRef.current?.focus();
      return;
    }
    s.setBusyAction("analyze-paste");
    s.setPasteStatus("正在提取结构化事实、决策、风险与待办...");
    const res = await callBackendRpc<{ entry: AnalysisEntry; entries: AnalysisEntry[] }>(
      "analyze_text",
      { chat: s.pasteChat.trim(), text: trimmed },
    );
    s.setBusyAction(null);
    if (!res.ok) {
      s.setPasteStatus(res.error.message);
      s.setErrorState(res.error);
      return;
    }
    s.setErrorState(null);
    s.setEntries(res.data.entries);
    s.setExpandedEntryId(res.data.entry.id);
    s.setPasteText("");
    s.setPasteStatus("已生成事实台账并存入本机记录。");
    s.pushToast("已提取定版事实台账");
  };

  const handleTriggerCrmQuote = async (entry: AnalysisEntry) => {
    const endpoint = s.providerSettings?.crm_connector?.endpoint_url?.trim() ?? "";
    const dryRun = endpoint.length === 0;
    s.setBusyAction(`crm-quote-${entry.id}`);
    const res = await callBackendRpc<{
      receipt: CrmQuoteDeliveryReceipt;
      entries?: AnalysisEntry[];
    }>("trigger_crm_quote", { id: entry.id, dry_run: dryRun });
    s.setBusyAction(null);
    if (!res.ok) {
      s.setErrorState(res.error);
      return;
    }
    if (res.data.entries) s.setEntries(res.data.entries);
    if (res.data.receipt.quote) {
      const q = res.data.receipt.quote;
      s.pushToast(
        `已生成客户报价单 ${q.quote_no}（${q.currency} ${Math.round(q.final_total).toLocaleString("en-US")}）`,
      );
    } else {
      s.pushToast("已生成隐藏隐私后的报价预览（可在设置高级选项接入报价系统）");
    }
  };

  const forcedOnboardingPreview =
    new URLSearchParams(window.location.search).get("onboarding") === "1";
  const showOnboarding = (!s.onboarded || forcedOnboardingPreview) && !s.loading && !s.errorState;
  const destination = useMemo(
    () => describeDataDestination(s.providerSettings),
    [s.providerSettings],
  );
  const pulseCount = useMemo(() => {
    if (s.dailyPulse) return s.dailyPulse.cards.length;
    return Math.min(
      5,
      s.focusItems.filter((item) => {
        const k = item.proactive?.dedup_key ?? "";
        return (
          !k.startsWith("company-run:") &&
          !k.startsWith("cloud-approval:") &&
          !k.startsWith("decision-ledger:")
        );
      }).length,
    );
  }, [s.dailyPulse, s.focusItems]);
  const scopedMessages = useMemo(
    () =>
      s.highlightedMessageIds.size > 0
        ? s.messages.filter((m) => s.highlightedMessageIds.has(m.message_id))
        : s.messages,
    [s.messages, s.highlightedMessageIds],
  );
  const sheetProfile = useMemo(
    () =>
      s.sheetProfileId
        ? (s.memoryProfiles.find((m) => m.memory_id === s.sheetProfileId) ??
            (s.sheetTransientProfile?.memory_id === s.sheetProfileId
              ? s.sheetTransientProfile
              : null))
        : null,
    [s.sheetProfileId, s.memoryProfiles, s.sheetTransientProfile],
  );

  // Latest-ref event bridge keeps callback identities stable so React.memo views skip unrelated re-renders.
  const latestRef = useRef({ s, a, handleAnalyzePaste, handleTriggerCrmQuote });
  latestRef.current = { s, a, handleAnalyzePaste, handleTriggerCrmQuote };

  const cb = useMemo(
    () => ({
      selectSession: (sid: string) => void latestRef.current.s.handleSelectSession(sid),
      selectAgentChat: (cid: string) => void latestRef.current.a.handleSelectAgentChat(cid),
      createAgentChat: (sid: string, cid: string, spid?: string) => void latestRef.current.a.handleCreateAgentChat(sid, cid, spid),
      openDedicatedChats: () => latestRef.current.s.setAgentSubView("chat"),
      agentChoiceChange: (id: string) => latestRef.current.s.setAgentChoice(id),
      agentDraftChange: (text: string) => latestRef.current.s.setAgentDraft(text),
      sendAgentMessage: (e: FormEvent<HTMLFormElement>) => void latestRef.current.a.handleSendAgentMessage(e),
      sendChiefDirectPrompt: (txt: string) => void latestRef.current.a.handleSendChiefDirectPrompt(txt),
      sendPersonalTurn: (
        msg: string,
        opts?: { quickAction?: "summarize" | "suggest_reply" | "extract_order"; sessionId?: string },
      ) => void latestRef.current.a.sendPersonalAgentTurn(msg, opts),
      clearConversation: () => void latestRef.current.a.clearConversation(),
      saveLivingBrainFile: (key: Parameters<typeof a.saveLivingBrainFile>[0], content: string, reason?: string) =>
        void latestRef.current.a.saveLivingBrainFile(key, content, reason),
      undoBrainRevision: (revId: string) => void latestRef.current.a.undoBrainRevision(revId),
      runSleepTimeCompute: () => void latestRef.current.a.runSleepTimeCompute(true),
      refreshLivingBrain: () => void latestRef.current.a.refreshLivingBrain(),
      refreshDailyPulse: () => void latestRef.current.a.refreshDailyPulse(true),
      completePulseCard: (card: Parameters<typeof a.completePulseCard>[0]) =>
        void latestRef.current.a.completePulseCard(card),
      dismissPulseCardWithLearn: (card: Parameters<typeof a.dismissPulseCardWithLearn>[0]) =>
        void latestRef.current.a.dismissPulseCardWithLearn(card),
      upsertWatcher: (input: Parameters<typeof a.upsertWatcher>[0]) =>
        void latestRef.current.a.upsertWatcher(input),
      deleteWatcher: (watcherId: string) => void latestRef.current.a.deleteWatcher(watcherId),
      openLivingBrain: () => {
        latestRef.current.s.setPrimaryTab("brain");
        latestRef.current.s.setContextExpanded(false);
        if (!latestRef.current.s.livingBrain && !latestRef.current.s.brainLoading) {
          void latestRef.current.a.refreshLivingBrain();
        }
      },
      openHistoryArchive: () => {
        latestRef.current.s.setPrimaryTab("archive");
        latestRef.current.s.setArchiveSubTab("memory");
        latestRef.current.s.setMemorySubView("profiles");
        latestRef.current.s.setContextExpanded(false);
      },
      clearInvestigation: () => latestRef.current.s.setFastInvestigation(null),
      cancelAgentChat: (cid?: string) => void latestRef.current.a.cancelAgentChat(cid),
      respondPermission: (d: "once" | "always" | "reject") => void latestRef.current.a.handleRespondPermission(d),
      clearAlwaysAllowed: () => void latestRef.current.a.handleClearAlwaysAllowed(),
      transcribeSessionVoices: (sid: string) => void latestRef.current.a.handleTranscribeSessionVoices(sid),
      stageHandoff: (m: "copy_reply" | "clipboard_file" | "reveal_finder" | "activate_wechat" | "bundle_handoff", t?: string, f?: string, act?: boolean) =>
        void latestRef.current.s.handleStageAgentHandoff(m, t, f, act),
      generateBrief: () => void latestRef.current.a.handleGenerateBrief(),
      closeCommitment: (id: string, status: "fulfilled" | "closed") => void latestRef.current.a.closeCommitmentWithStatus(id, status),
      saveSessionDraft: (sid: string, text: string, kind?: string) => void latestRef.current.a.saveSessionDraft(sid, text, kind),
      clearSessionDraft: (sid: string) => void latestRef.current.a.clearSessionDraft(sid),
      generateFollowupPreview: (sid: string, title?: string) => latestRef.current.a.generateFollowupDraftPreview(sid, title),
      resolveSessionMedia: (sid: string) => void latestRef.current.a.resolveSessionMedia(sid),
      resolveFactConflict: (input: { memoryId: string; winningClaim: string }) => latestRef.current.a.resolveFactConflict(input),
      scanAll: () => void latestRef.current.s.handleScanAll(),
      approveTask: (id: string) => void latestRef.current.s.handleApproveAgentTask(id),
      actProactive: (id: string, act: "done" | "dismiss" | "snooze", preset?: string) => void latestRef.current.s.handleActProactiveItem(id, act, preset),
      stageMaterial: (asset: (typeof s.materials)[number], mode: "copy_text" | "clipboard_file" | "reveal_finder") =>
        void latestRef.current.a.handleStageMaterial(asset, mode),
      jumpToSession: (sid: string) => {
        void latestRef.current.s.handleSelectSession(sid);
        latestRef.current.s.setPrimaryTab("archive");
        latestRef.current.s.setArchiveSubTab("channels");
        latestRef.current.s.setChannelSubView("stream");
      },
      channelSubViewChange: (next: typeof s.channelSubView) => {
        latestRef.current.s.setChannelSubView(next);
        if (next !== "clusters") latestRef.current.s.setContextExpanded(false);
      },
      selectChannel: (cid: string) => void latestRef.current.s.handleSelectChannel(cid),
      toggleCreateChannel: () => latestRef.current.s.setShowCreateChannel((p) => !p),
      toggleAddAnchor: () => latestRef.current.s.setShowAddAnchor((p) => !p),
      channelFilterChange: (val: string) => latestRef.current.s.setChannelFilter(val),
      newChannelNameChange: (val: string) => latestRef.current.s.setNewChannelName(val),
      newChannelDomainChange: (val: string) => latestRef.current.s.setNewChannelDomain(val),
      createChannel: (e: FormEvent<HTMLFormElement>) => void latestRef.current.s.handleCreateChannel(e),
      newAnchorTypeChange: (val: typeof s.newAnchorType) => latestRef.current.s.setNewAnchorType(val),
      newAnchorValueChange: (val: string) => latestRef.current.s.setNewAnchorValue(val),
      addAnchor: (e: FormEvent<HTMLFormElement>) => void latestRef.current.s.handleAddAnchor(e),
      deleteAnchor: (aid: string) => void latestRef.current.s.handleDeleteAnchor(aid),
      confirmProposedChannel: (sp: (typeof s.channelSpans)[number]) => void latestRef.current.s.handleConfirmProposedChannel(sp),
      proposalNameChange: (sid: string, val: string) => latestRef.current.s.setProposalNames((prev) => ({ ...prev, [sid]: val })),
      proposalBindPeopleChange: (sid: string, checked: boolean) => latestRef.current.s.setProposalBindPeople((prev) => ({ ...prev, [sid]: checked })),
      assignSpanChannel: (sp: (typeof s.channelSpans)[number], cid: string, learn: boolean) => void latestRef.current.s.handleAssignSpanChannel(sp, cid, learn),
      splitSpan: (spid: string, mid: string) => void latestRef.current.s.handleSplitSpan(spid, mid),
      toggleSpanExpanded: (spid: string) =>
        latestRef.current.s.setExpandedSpanIds((prev) => {
          const next = new Set(prev);
          if (next.has(spid)) next.delete(spid);
          else next.add(spid);
          return next;
        }),
      undoChannelOp: () => void latestRef.current.s.handleUndoChannelOp(),
      rebuildChannels: () => void latestRef.current.s.handleRebuildChannels(),
      muteChannel: (cid: string) => void latestRef.current.a.handleMuteChannel(cid),
      searchInChannel: (cid: string) => {
        latestRef.current.s.setSearchChannelId(cid);
        latestRef.current.s.setPrimaryTab("archive");
        latestRef.current.s.setArchiveSubTab("memory");
        latestRef.current.s.setMemorySubView("search");
        if (latestRef.current.s.searchQuery.trim()) void latestRef.current.a.handleRunHybridSearch(undefined, cid);
      },
      transcribeVoiceMessage: (mid: string) => void latestRef.current.a.handleTranscribeVoiceMessage(mid),
      extractImageText: (mid: string) => void latestRef.current.a.handleExtractImageText(mid),
      setSessionCircle: (sid: string, circle: ChatSession["circle"]) => void latestRef.current.a.handleSetSessionCircle(sid, circle),
      setSessionRouting: (sid: string, mode: typeof s.sessions[number]["routing_mode"]) => mode && void latestRef.current.s.handleSetSessionRouting(sid, mode),
      syncVaultSessions: () => void latestRef.current.a.handleSyncVaultSessions(),
      syncBeeperSessions: () => void latestRef.current.a.handleSyncBeeperSessions(),
      syncBeeperHistory: () => void latestRef.current.a.handleSyncBeeperHistory(),
      syncVaultHistory: () => void latestRef.current.a.handleSyncVaultHistory(),
      refreshClusters: () => void latestRef.current.a.handleRefreshClusters(),
      locateClusterContext: (card: (typeof s.clusters)[number]) => {
        const cur = latestRef.current.s;
        if (cur.selectedClusterId === card.cluster_id && cur.contextExpanded) {
          cur.setContextExpanded(false);
          return;
        }
        cur.setSelectedClusterId(card.cluster_id);
        cur.setHighlightedMessageIds(new Set(card.message_ids));
        cur.setContextExpanded(true);
      },
      closeContextDrawer: () => latestRef.current.s.setContextExpanded(false),
      syncInsight: (k: "topic" | "action", id: string, prev: string) => latestRef.current.s.handleSyncInsight(k, id, prev),
      toggleTodo: (t: (typeof s.todos)[number]) => void latestRef.current.a.handleToggleTodo(t),
      startEditTodo: (t: (typeof s.todos)[number]) => {
        latestRef.current.s.setEditingTodoId(t.todo_id);
        latestRef.current.s.setEditingTodoTitle(t.title);
      },
      editTodoTitleChange: (val: string) => latestRef.current.s.setEditingTodoTitle(val),
      saveTodoTitle: (id: string) => void latestRef.current.a.handleSaveTodoTitle(id),
      cancelEditTodo: () => latestRef.current.s.setEditingTodoId(null),
      deleteTodo: (id: string) => void latestRef.current.a.handleDeleteTodo(id),
      pushTodo: (id: string, target: "feishu" | "notion" | "wecom" | "dingtalk") => void latestRef.current.s.handlePushTodo(id, target),
      exportTodoIcs: (id: string) => void latestRef.current.a.handleExportTodoIcs(id),
      memorySubViewChange: (next: typeof s.memorySubView) => latestRef.current.s.setMemorySubView(next),
      memoryKindFilterChange: (next: typeof s.memoryKindFilter) => latestRef.current.s.setMemoryKindFilter(next),
      memoryQueryChange: (val: string) => latestRef.current.s.setMemoryQuery(val),
      memoryNoteDraftChange: (id: string, val: string) => latestRef.current.s.setMemoryNoteDrafts((prev) => ({ ...prev, [id]: val })),
      newMemTitleChange: (val: string) => latestRef.current.s.setNewMemTitle(val),
      newMemKindChange: (val: typeof s.newMemKind) => latestRef.current.s.setNewMemKind(val),
      newMemSubtitleChange: (val: string) => latestRef.current.s.setNewMemSubtitle(val),
      newMemSummaryChange: (val: string) => latestRef.current.s.setNewMemSummary(val),
      newMemNotesChange: (val: string) => latestRef.current.s.setNewMemNotes(val),
      synthesizeMemories: () => void latestRef.current.a.handleSynthesizeMemories(),
      createMemoryProfile: (e: FormEvent<HTMLFormElement>) => void latestRef.current.a.handleCreateMemoryProfile(e),
      saveMemoryNote: (prof: (typeof s.memoryProfiles)[number], pin?: boolean) => void latestRef.current.a.handleSaveMemoryNote(prof, pin),
      deleteMemoryProfile: (mid: string) => void latestRef.current.a.handleDeleteMemoryProfile(mid),
      startAgentWithMemory: async (prof: (typeof s.memoryProfiles)[number]) => {
        const cur = latestRef.current;
        cur.s.setPrimaryTab("today");
        cur.s.setAgentSubView("inbox");
        cur.s.setAgentDraft(`结合「${prof.title}」的长期记忆与历史承诺，梳理下一步动作并拟一版人话回复。`);
      },
      syncContactMoments: (sid: string) => void latestRef.current.a.handleSyncContactMoments(sid),
      openMemorySheet: (prof: Parameters<typeof a.handleOpenMemorySheet>[0]) => latestRef.current.a.handleOpenMemorySheet(prof),
      loadTrustAndUsage: () => void latestRef.current.a.loadTrustAndUsage(),
      createSafeSnapshot: () => void latestRef.current.a.createSafeSnapshot("manual"),
      saveAiBudget: (monthlyLimitUsd: number, enforceBlock: boolean) =>
        void latestRef.current.a.saveAiBudgetConfig({
          limit_micro: Math.round(monthlyLimitUsd * 1_000_000),
          currency: "USD",
          period: "monthly",
          enforce_block: enforceBlock,
        }),
      resetLearnedRule: (ruleId: string) => void latestRef.current.a.resetLearnedRule(ruleId),
      searchMaterials: (q: string) => void latestRef.current.a.handleSearchMaterials(q),
      newMatTitleChange: (val: string) => latestRef.current.s.setNewMatTitle(val),
      newMatKindChange: (val: typeof s.newMatKind) => latestRef.current.s.setNewMatKind(val),
      newMatFilePathChange: (val: string) => latestRef.current.s.setNewMatFilePath(val),
      newMatContentChange: (val: string) => latestRef.current.s.setNewMatContent(val),
      newMatTagsChange: (val: string) => latestRef.current.s.setNewMatTags(val),
      scanDirInputChange: (val: string) => latestRef.current.s.setScanDirInput(val),
      addMaterial: (e: FormEvent<HTMLFormElement>) => void latestRef.current.a.handleAddMaterial(e),
      scanMaterialDir: (e: FormEvent<HTMLFormElement>) => void latestRef.current.a.handleScanMaterialDir(e),
      syncWechatFavorites: () => void latestRef.current.a.handleSyncWechatFavorites(),
      deleteMaterial: (id: string) => void latestRef.current.a.handleDeleteMaterial(id),
      pasteChatChange: (val: string) => latestRef.current.s.setPasteChat(val),
      pasteTextChange: (val: string) => latestRef.current.s.setPasteText(val),
      analyzePaste: (e: FormEvent<HTMLFormElement>) => void latestRef.current.handleAnalyzePaste(e),
      pasteKeyDown: (e: KeyboardEvent<HTMLTextAreaElement>) => {
        if ((e.ctrlKey || e.metaKey) && e.key === "Enter" && !e.nativeEvent.isComposing) {
          e.preventDefault();
          latestRef.current.s.pasteFormRef.current?.requestSubmit();
        }
      },
      archiveQueryChange: (val: string) => {
        const cur = latestRef.current;
        cur.s.setArchiveQuery(val);
        window.clearTimeout(cur.s.archiveTimerRef.current);
        cur.s.archiveTimerRef.current = window.setTimeout(() => void cur.a.handleSearchArchiveEntries(val), 250);
      },
      searchArchiveEntries: (q: string) => void latestRef.current.a.handleSearchArchiveEntries(q),
      toggleEntryExpanded: (id: number | null) => latestRef.current.s.setExpandedEntryId(id),
      promoteEntryTodos: (id: number) => void latestRef.current.a.handlePromoteEntryTodos(id),
      promoteEntryToMemory: (id: number) => void latestRef.current.a.handlePromoteEntryToMemory(id),
      triggerCrmQuote: (item: AnalysisEntry) => void latestRef.current.handleTriggerCrmQuote(item),
      deleteEntry: (id: number) => latestRef.current.s.handleDeleteEntry(id),
      copyDraft: (k: string, txt: string) => void latestRef.current.a.handleCopyDraft(k, txt),
      clearSearchChannel: () => {
        latestRef.current.s.setSearchChannelId("");
        void latestRef.current.a.handleRunHybridSearch(undefined, "");
      },
      searchQueryChange: (val: string) => latestRef.current.s.setSearchQuery(val),
      runHybridSearch: (e?: FormEvent, cid?: string) => void latestRef.current.a.handleRunHybridSearch(e, cid),
      toggleShellMode: () => {
        const cur = latestRef.current.s;
        cur.updateShellMode(cur.shellMode === "sidecar" ? "studio" : "sidecar");
      },
      openSettings: (scroll?: boolean) => latestRef.current.a.openSettingsModal(scroll),
      navigateTab: (next: typeof s.tab) => {
        latestRef.current.s.setTab(next);
        latestRef.current.s.setContextExpanded(false);
      },
      paletteSelectChannel: (cid: string) => {
        latestRef.current.s.setPrimaryTab("archive");
        latestRef.current.s.setArchiveSubTab("channels");
        latestRef.current.s.setChannelSubView("stream");
        void latestRef.current.s.handleSelectChannel(cid);
      },
      paletteSelectSession: (sid: string) => {
        latestRef.current.s.setPrimaryTab("archive");
        latestRef.current.s.setArchiveSubTab("channels");
        latestRef.current.s.setChannelSubView("clusters");
        void latestRef.current.s.handleSelectSession(sid);
      },
      paletteSelectMemory: (q: string) => {
        latestRef.current.s.setPrimaryTab("archive");
        latestRef.current.s.setArchiveSubTab("memory");
        latestRef.current.s.setMemorySubView("profiles");
        latestRef.current.s.setMemoryQuery(q);
      },
      copyQuote: (text: string) => void latestRef.current.a.handleCopyDraft("cmd-quote", text),
      settingsChange: (next: typeof s.settings) => latestRef.current.s.setSettings(next),
      providerDraftChange: (next: typeof s.providerDraft) => latestRef.current.s.setProviderDraft(next),
      applyPreset: (preset: (typeof s.providerPresets)[number]) => latestRef.current.a.handleApplyProviderPreset(preset),
      refreshLocalRuntime: () => void latestRef.current.a.handleRefreshLocalRuntime(),
      controlLocalRuntime: (act: "start" | "stop", mp?: string) => void latestRef.current.a.handleControlLocalRuntime(act, mp),
      rehearsePodFromSettings: (sid: string) => void latestRef.current.a.handleRehearseHardwarePod(sid, undefined, undefined, false),
      proactiveSettingsChange: (next: typeof s.proactiveSettings) => latestRef.current.s.setProactiveSettings(next),
      settingsSessionQueryChange: (val: string) => latestRef.current.s.setSettingsSessionQuery(val),
      toggleSessionWhitelist: async (sid: string, whitelisted: boolean) => {
        const wl = await callBackendRpc<{ sessions: ChatSession[] }>("set_session_whitelist", { session_id: sid, whitelisted });
        if (wl.ok) latestRef.current.s.setSessions(wl.data.sessions);
      },
      applyDenoiseAll: () => void latestRef.current.a.handleApplyDenoiseAll(),
      replayOnboarding: () => {
        const cur = latestRef.current.s;
        window.localStorage.removeItem("weslack_onboarded_v1");
        cur.setOnboarded(false);
        cur.setOnboardingStep(0);
        cur.setOnboardingSelected(new Set());
        cur.settingsDialogRef.current?.close();
      },
      rebuildVectors: () => void latestRef.current.a.handleRebuildVectors(),
      themePrefChange: (next: typeof s.themePref) => latestRef.current.s.setThemePref(next),
      shellModeChange: (next: typeof s.shellMode) => latestRef.current.s.updateShellMode(next),
      resetTelemetry: () => latestRef.current.s.handleResetTelemetry(),
      openCloudModal: () => {
        latestRef.current.s.setCloudOpen(true);
        latestRef.current.s.cloudDialogRef.current?.showModal();
      },
      saveSettings: (e: FormEvent<HTMLFormElement>) =>
        void latestRef.current.a.handleSaveSettings(e),
      helpLangChange: (lang: "zh" | "en") => latestRef.current.s.setHelpLang(lang),
      selectPlanId: (id: string) => latestRef.current.s.setSelectedPlanId(id),
      waitlistEmailChange: (val: string) => latestRef.current.s.setWaitlistEmail(val),
      waitlistScenarioChange: (val: string) => latestRef.current.s.setWaitlistScenario(val),
      waitlistConsentChange: (val: boolean) => latestRef.current.s.setWaitlistConsent(val),
      clearWaitlistResult: () => latestRef.current.s.setWaitlistResult(null),
      submitCloudWaitlist: (e: FormEvent<HTMLFormElement>) =>
        void latestRef.current.a.handleSubmitCloudWaitlist(e),
      notify: (msg: string) => latestRef.current.s.pushToast(msg),
    }),
    [],
  );

  return (
    <div
      className={`sidecar-shell ${
        s.shellMode === "sidecar" ? "sidecar-shell-compact" : "sidecar-shell-wide"
      }`}
      data-shell-mode={s.shellMode}
    >
      {showOnboarding && (
        <OnboardingOverlay
          step={s.onboardingStep}
          sessions={s.sessions}
          busy={s.onboardingBusy}
          busyAction={s.busyAction}
          ownerVoiceProfile={s.ownerVoiceProfile}
          dailyPulse={s.dailyPulse}
          ahaHighlight={s.onboardingAhaCard}
          onSyncSessions={async () => {
            s.setBusyAction("onboarding-sync");
            await callBackendRpc("sync_vault_sessions", { limit: 5000 });
            await s.loadBootstrap(true);
            s.setBusyAction(null);
          }}
          onQuickMagicStart={async () => {
            s.setOnboardingBusy(true);
            await Promise.all([
              a.refreshLivingBrain(),
              a.refreshDailyPulse(true),
            ]);
            s.setOnboardingBusy(false);
            s.setOnboardingStep(1);
          }}
          onComplete={() => {
            window.localStorage.setItem("weslack_onboarded_v1", "1");
            s.setOnboarded(true);
            s.setOnboardingStep(0);
            s.setPrimaryTab("today");
            s.setAgentSubView("inbox");
          }}
        />
      )}

      <header className="topbar">
        <div className="topbar-row">
          <div className="brand-group">
            <BrandLogoMark size={20} className="brand-logo-mark" />
            <h1 className="brand-title">WeSlack</h1>
            <span className="snap-pill" data-testid="daemon-status-pill">
              <span className="snap-live-dot" aria-hidden="true" />
              {pulseCount > 0 ? (
                <span>
                  {s.daemonStatus?.running ? "分身在线 · 今日 " : "待命 · 今日 "}
                  <LiveMetricNumber
                    value={pulseCount}
                    ariaLabel={`今日 ${pulseCount} 件待拍板`}
                  />
                  {" 件待拍板"}
                </span>
              ) : (
                <span>{s.daemonStatus?.running ? "分身在线 · 静默值守中" : "分身待命 · 静默值守中"}</span>
              )}
            </span>
            {s.shellMode === "studio" && (
              <ContextualTooltip content={`${destination.text}点击可切换本机离线或自己的模型账号。`}>
                <button
                  type="button"
                  className={`trust-pill ${destination.remote ? "trust-pill-remote" : ""}`}
                  data-testid="data-destination"
                  onClick={() => a.openSettingsModal(true)}
                >
                  <IconLock size={16} />
                  <span>{destination.shortText}</span>
                </button>
              </ContextualTooltip>
            )}
          </div>

          <div className="topbar-actions">
            <button
              type="button"
              className="btn btn-compact cmd-search-btn"
              data-testid="open-cmd-palette-btn"
              title="打开全局指令盘与跨群检索（⌘K）"
              onClick={s.openCommandPalette}
            >
              <IconSearch size={16} />
              <span>指令</span>
              <kbd className="kbd-badge">⌘K</kbd>
            </button>
            <button
              type="button"
              className={s.shellMode === "sidecar" ? "btn btn-compact" : "btn btn-primary btn-compact"}
              data-testid="toggle-shell-mode-btn"
              title="一键磁吸到微信旁并打开话术栏 / 退回宽屏工作台（⌘\）"
              onClick={() => s.updateShellMode(s.shellMode === "sidecar" ? "studio" : "sidecar")}
            >
              <IconSidebarMode size={16} />
              <span>{s.shellMode === "sidecar" ? "退回宽屏" : "磁吸微信"}</span>
            </button>
            <button
              type="button"
              className="btn btn-compact"
              aria-label="打开本地设置"
              onClick={() => a.openSettingsModal(false)}
            >
              <IconSettings size={16} />
              {s.shellMode === "studio" && <span>设置</span>}
            </button>
            <button
              type="button"
              className="btn btn-compact"
              aria-label="打开双语自助指南"
              onClick={() => s.helpDialogRef.current?.showModal()}
            >
              <IconHelp size={16} />
              {s.shellMode === "studio" && <span>帮助</span>}
            </button>
          </div>
        </div>

        <nav className="segmented-nav" role="tablist" aria-label="今日分身、大脑与微信档案">
          <button
            type="button"
            role="tab"
            className="tab-btn"
            aria-selected={s.primaryTab === "today"}
            data-testid="tab-agent"
            onClick={() => {
              s.setPrimaryTab("today");
              s.setAgentSubView("inbox");
              s.setContextExpanded(false);
            }}
          >
            <span>今日分身</span>
            {pulseCount > 0 && (
              <span className="count-pill">
                <LiveMetricNumber value={pulseCount} />
              </span>
            )}
            <span className="tab-kbd" aria-hidden="true">⌘1</span>
          </button>
          <button
            type="button"
            role="tab"
            className="tab-btn"
            aria-selected={s.primaryTab === "brain"}
            data-testid="tab-memory"
            onClick={cb.openLivingBrain}
          >
            <span>分身大脑</span>
            <span className="tab-kbd" aria-hidden="true">⌘2</span>
          </button>
          <button
            type="button"
            role="tab"
            className="tab-btn"
            aria-selected={s.primaryTab === "archive"}
            data-testid="tab-channels"
            onClick={() => {
              s.setPrimaryTab("archive");
              s.setContextExpanded(false);
            }}
          >
            <span>微信档案</span>
            <span className="tab-kbd" aria-hidden="true">⌘3</span>
          </button>
        </nav>
      </header>

      {s.daemonStatus?.last_sync_error && !s.errorState && (
        <section className="status-banner" aria-live="polite">
          <span className="body-copy">微信同步提示：{s.daemonStatus.last_sync_error}</span>
        </section>
      )}

      {s.loading ? (
        <section className="surface-card" aria-busy="true" data-testid="state-loading">
          <h2 className="card-title">正在打开你的微信分身…</h2>
          <div className="skeleton-stack" aria-hidden="true">
            <div className="skeleton-bar skeleton-bar-lg" />
            <div className="skeleton-bar" />
            <div className="skeleton-bar skeleton-bar-sm" />
          </div>
        </section>
      ) : s.errorState ? (
        <section className="status-banner status-banner-error" role="alert" data-testid="state-error">
          <div className="banner-title-row">
            <IconAlert size={16} />
            <span>暂时遇到一点小问题，按下面一步就能恢复</span>
          </div>
          <p className="body-copy">{s.errorState.message}</p>
          <p className="muted-copy">{s.errorState.hint}</p>
          <div className="topbar-row">
            {s.errorState.error_code === "ERR_SESSION_NOT_WHITELISTED" && s.activeSessionId ? (
              <button
                type="button"
                className="btn btn-primary btn-compact"
                onClick={async () => {
                  const res = await callBackendRpc<{ sessions: ChatSession[] }>(
                    "set_session_whitelist",
                    { session_id: s.activeSessionId, whitelisted: true },
                  );
                  if (res.ok) {
                    s.setSessions(res.data.sessions);
                    await s.handleSelectSession(s.activeSessionId);
                  }
                }}
              >
                允许查看此聊天
              </button>
            ) : (
              <button
                type="button"
                className="btn btn-primary btn-compact"
                data-testid="error-retry-btn"
                onClick={() => void s.loadBootstrap(true)}
              >
                重新连接并重试
              </button>
            )}
            <button type="button" className="btn btn-compact" onClick={() => a.openSettingsModal(false)}>
              打开设置
            </button>
          </div>
          <details className="raw-details">
            <summary className="raw-summary">查看排查编号</summary>
            <span className="mono muted-copy">{s.errorState.error_code}</span>
          </details>
        </section>
      ) : (
        <main className="workspace-single">
          <div className="primary-column">
            {s.primaryTab === "today" && (
              <>
                {s.agentSubView === "chat" ? (
                  <>
                    <div className="subview-bar">
                      <button
                        type="button"
                        className="btn btn-compact"
                        data-testid="back-to-chief-btn"
                        onClick={() => {
                          s.setAgentSubView("inbox");
                          void a.handleSelectAgentChat(s.chiefChatId);
                        }}
                      >
                        返回主分身驾驶舱
                      </button>
                      <span className="muted-copy">历史专项子对话（共 {s.agentChats.length} 个）</span>
                    </div>
                    <AgentChatView
                      shellMode={s.shellMode}
                      sessions={s.sessions}
                      activeSessionId={s.activeSessionId}
                      activeChannelId={s.activeChannelId}
                      agentChats={s.agentChats}
                      activeChatId={s.activeChatId}
                      agentTurns={s.agentTurns}
                      agentDraft={s.agentDraft}
                      agentContext={s.agentContext}
                      agentAlwaysAllowed={s.agentAlwaysAllowed}
                      agentExecutors={s.agentExecutors}
                      agentChoice={s.agentChoice}
                      busyAction={s.busyAction}
                      hasUnsentDraft={s.hasUnsentDraft}
                      onSelectSession={cb.selectSession}
                      onSelectChat={cb.selectAgentChat}
                      onCreateChat={cb.createAgentChat}
                      onAgentChoiceChange={cb.agentChoiceChange}
                      onAgentDraftChange={cb.agentDraftChange}
                      onSendMessage={cb.sendAgentMessage}
                      onCancelAgentChat={cb.cancelAgentChat}
                      onRespondPermission={cb.respondPermission}
                      onClearAlwaysAllowed={cb.clearAlwaysAllowed}
                      onTranscribeSessionVoices={cb.transcribeSessionVoices}
                      onStageHandoff={cb.stageHandoff}
                      onNotify={cb.notify}
                    />
                  </>
                ) : (
                  <ChiefOfStaffView
                    shellMode={s.shellMode}
                    chiefChatId={s.chiefChatId}
                    activeChatId={s.activeChatId}
                    agentTurns={s.agentTurns}
                    agentDraft={s.agentDraft}
                    busyAction={s.busyAction}
                    focusItems={s.focusItems}
                    dailyPulse={s.dailyPulse}
                    livingBrain={s.livingBrain}
                    personalTurns={s.personalTurns}
                    ownerVoiceProfile={s.ownerVoiceProfile}
                    agentPersona={s.agentPersona}
                    personalBrief={s.personalBrief}
                    dailyRhythmBrief={s.dailyRhythmBrief}
                    commitmentsRadar={s.commitmentsRadar}
                    sessionDrafts={s.sessionDrafts}
                    fastInvestigation={s.fastInvestigation}
                    agentAlwaysAllowed={s.agentAlwaysAllowed}
                    sessions={s.sessions}
                    activeSessionId={s.activeSessionId}
                    snap={s.snap}
                    onSyncSnap={s.snapNow}
                    onSelectSession={cb.selectSession}
                    onAgentDraftChange={cb.agentDraftChange}
                    onSendDirectPrompt={cb.sendChiefDirectPrompt}
                    onSendPersonalTurn={cb.sendPersonalTurn}
                    onClearConversation={cb.clearConversation}
                    onUndoBrainRevision={cb.undoBrainRevision}
                    onRefreshDailyPulse={cb.refreshDailyPulse}
                    onCompletePulseCard={cb.completePulseCard}
                    onDismissPulseCardWithLearn={cb.dismissPulseCardWithLearn}
                    onOpenLivingBrain={cb.openLivingBrain}
                    onOpenDeliverables={s.openDeliverablesDialog}
                    onCancelAgentChat={cb.cancelAgentChat}
                    onRespondPermission={cb.respondPermission}
                    onClearAlwaysAllowed={cb.clearAlwaysAllowed}
                    onClearInvestigation={cb.clearInvestigation}
                    onCloseCommitment={cb.closeCommitment}
                    onSaveSessionDraft={cb.saveSessionDraft}
                    onClearSessionDraft={cb.clearSessionDraft}
                    onGenerateFollowupPreview={cb.generateFollowupPreview}
                    onOpenMemorySheet={cb.openMemorySheet}
                    onJumpToSession={cb.jumpToSession}
                    onApproveTask={cb.approveTask}
                    onActProactive={cb.actProactive}
                    onStageHandoff={cb.stageHandoff}
                    onNotify={cb.notify}
                  />
                )}
              </>
            )}

            {s.primaryTab === "brain" && (
              <LivingBrainView
                shellMode={s.shellMode}
                livingBrain={s.livingBrain}
                ownerVoiceProfile={s.ownerVoiceProfile}
                brainLoading={s.brainLoading}
                sleepRunning={s.sleepRunning}
                busyAction={s.busyAction}
                onRefreshBrain={cb.refreshLivingBrain}
                onSaveLivingBrainFile={cb.saveLivingBrainFile}
                onUndoBrainRevision={cb.undoBrainRevision}
                onRunSleepTimeCompute={cb.runSleepTimeCompute}
                onUpsertWatcher={cb.upsertWatcher}
                onDeleteWatcher={cb.deleteWatcher}
                onOpenHistoryArchive={cb.openHistoryArchive}
              />
            )}

            {s.primaryTab === "archive" && (
              <div className="form-stack" data-testid="wechat-archive-shell">
                <div className="archive-subnav" role="navigation" aria-label="微信档案分类">
                  <div className="archive-subnav-tabs" role="tablist" aria-label="档案视图切换">
                    <button
                      type="button"
                      role="tab"
                      className="tab-btn"
                      aria-selected={s.archiveSubTab === "channels"}
                      data-testid="archive-subtab-channels"
                      onClick={() => s.setArchiveSubTab("channels")}
                    >
                      <span>微信对话与脉络</span>
                    </button>
                    <button
                      type="button"
                      role="tab"
                      className="tab-btn"
                      aria-selected={s.archiveSubTab === "memory"}
                      data-testid="archive-subtab-memory"
                      onClick={() => s.setArchiveSubTab("memory")}
                    >
                      <span>历史档案与全库检索</span>
                    </button>
                  </div>
                  <span className="muted-copy">按需查阅原始聊天与历史资料</span>
                </div>

                {s.archiveSubTab === "channels" && (
                  <ChannelsView
                shellMode={s.shellMode}
                subView={s.channelSubView}
                onSubViewChange={cb.channelSubViewChange}
                channels={s.channels}
                activeChannelId={s.activeChannelId}
                channelSpans={s.channelSpans}
                channelTodos={s.channelTodos}
                lastChannelOp={s.lastChannelOp}
                expandedSpanIds={s.expandedSpanIds}
                proposalNames={s.proposalNames}
                proposalBindPeople={s.proposalBindPeople}
                showCreateChannel={s.showCreateChannel}
                showAddAnchor={s.showAddAnchor}
                channelFilter={s.channelFilter}
                newChannelName={s.newChannelName}
                newChannelDomain={s.newChannelDomain}
                newAnchorType={s.newAnchorType}
                newAnchorValue={s.newAnchorValue}
                sessions={s.sessions}
                activeSessionId={s.activeSessionId}
                clusters={s.clusters}
                todos={s.todos}
                editingTodoId={s.editingTodoId}
                editingTodoTitle={s.editingTodoTitle}
                selectedClusterId={s.selectedClusterId}
                contextExpanded={s.contextExpanded}
                scopedMessages={scopedMessages}
                vaultStatus={s.vaultStatus}
                busyAction={s.busyAction}
                sessionMediaCache={s.sessionMediaCache}
                onResolveSessionMedia={cb.resolveSessionMedia}
                onSelectChannel={cb.selectChannel}
                onToggleCreateChannel={cb.toggleCreateChannel}
                onToggleAddAnchor={cb.toggleAddAnchor}
                onChannelFilterChange={cb.channelFilterChange}
                onNewChannelNameChange={cb.newChannelNameChange}
                onNewChannelDomainChange={cb.newChannelDomainChange}
                onCreateChannel={cb.createChannel}
                onNewAnchorTypeChange={cb.newAnchorTypeChange}
                onNewAnchorValueChange={cb.newAnchorValueChange}
                onAddAnchor={cb.addAnchor}
                onDeleteAnchor={cb.deleteAnchor}
                onConfirmProposedChannel={cb.confirmProposedChannel}
                onProposalNameChange={cb.proposalNameChange}
                onProposalBindPeopleChange={cb.proposalBindPeopleChange}
                onAssignSpanChannel={cb.assignSpanChannel}
                onSplitSpan={cb.splitSpan}
                onToggleSpanExpanded={cb.toggleSpanExpanded}
                onUndoChannelOp={cb.undoChannelOp}
                onRebuildChannels={cb.rebuildChannels}
                onMuteChannel={cb.muteChannel}
                onSearchInChannel={cb.searchInChannel}
                onCreateAgentChat={cb.createAgentChat}
                onTranscribeVoiceMessage={cb.transcribeVoiceMessage}
                onExtractImageText={cb.extractImageText}
                onSelectSession={cb.selectSession}
                onSetSessionCircle={cb.setSessionCircle}
                onSetSessionRouting={cb.setSessionRouting}
                onSyncVaultSessions={cb.syncVaultSessions}
                onSyncBeeperSessions={cb.syncBeeperSessions}
                onSyncBeeperHistory={cb.syncBeeperHistory}
                onSyncVaultHistory={cb.syncVaultHistory}
                onRefreshClusters={cb.refreshClusters}
                onLocateClusterContext={cb.locateClusterContext}
                onCloseContextDrawer={cb.closeContextDrawer}
                onSyncInsight={cb.syncInsight}
                onToggleTodo={cb.toggleTodo}
                onStartEditTodo={cb.startEditTodo}
                onEditTodoTitleChange={cb.editTodoTitleChange}
                onSaveTodoTitle={cb.saveTodoTitle}
                onCancelEditTodo={cb.cancelEditTodo}
                onDeleteTodo={cb.deleteTodo}
                onPushTodo={cb.pushTodo}
                    onExportTodoIcs={cb.exportTodoIcs}
                  />
                )}

                {s.archiveSubTab === "memory" && (
                  <MemoryHubView
                shellMode={s.shellMode}
                subView={s.memorySubView}
                onSubViewChange={cb.memorySubViewChange}
                memoryProfiles={s.memoryProfiles}
                memoryKindFilter={s.memoryKindFilter}
                onMemoryKindFilterChange={cb.memoryKindFilterChange}
                memoryQuery={s.memoryQuery}
                onMemoryQueryChange={cb.memoryQueryChange}
                memoryNoteDrafts={s.memoryNoteDrafts}
                onMemoryNoteDraftChange={cb.memoryNoteDraftChange}
                newMemTitle={s.newMemTitle}
                newMemKind={s.newMemKind}
                newMemSubtitle={s.newMemSubtitle}
                newMemSummary={s.newMemSummary}
                newMemNotes={s.newMemNotes}
                onNewMemTitleChange={cb.newMemTitleChange}
                onNewMemKindChange={cb.newMemKindChange}
                onNewMemSubtitleChange={cb.newMemSubtitleChange}
                onNewMemSummaryChange={cb.newMemSummaryChange}
                onNewMemNotesChange={cb.newMemNotesChange}
                onSynthesizeMemories={cb.synthesizeMemories}
                onCreateMemoryProfile={cb.createMemoryProfile}
                onSaveMemoryNote={cb.saveMemoryNote}
                onDeleteMemoryProfile={cb.deleteMemoryProfile}
                onStartAgentWithMemory={cb.startAgentWithMemory}
                onSyncContactMoments={cb.syncContactMoments}
                onOpenMemorySheet={cb.openMemorySheet}
                materials={s.materials}
                materialQuery={s.materialQuery}
                newMatTitle={s.newMatTitle}
                newMatKind={s.newMatKind}
                newMatFilePath={s.newMatFilePath}
                newMatContent={s.newMatContent}
                newMatTags={s.newMatTags}
                scanDirInput={s.scanDirInput}
                onSearchMaterials={cb.searchMaterials}
                onNewMatTitleChange={cb.newMatTitleChange}
                onNewMatKindChange={cb.newMatKindChange}
                onNewMatFilePathChange={cb.newMatFilePathChange}
                onNewMatContentChange={cb.newMatContentChange}
                onNewMatTagsChange={cb.newMatTagsChange}
                onScanDirInputChange={cb.scanDirInputChange}
                onAddMaterial={cb.addMaterial}
                onScanMaterialDir={cb.scanMaterialDir}
                onSyncWechatFavorites={cb.syncWechatFavorites}
                onStageMaterialSend={cb.stageMaterial}
                onDeleteMaterial={cb.deleteMaterial}
                entries={s.entries}
                pasteChat={s.pasteChat}
                pasteText={s.pasteText}
                pasteStatus={s.pasteStatus}
                archiveQuery={s.archiveQuery}
                expandedEntryId={s.expandedEntryId}
                copiedDraftKey={s.copiedDraftKey}
                pasteFormRef={s.pasteFormRef}
                pasteTextRef={s.pasteTextRef}
                onPasteChatChange={cb.pasteChatChange}
                onPasteTextChange={cb.pasteTextChange}
                onAnalyzePaste={cb.analyzePaste}
                onPasteKeyDown={cb.pasteKeyDown}
                onArchiveQueryChange={cb.archiveQueryChange}
                onSearchArchiveEntries={cb.searchArchiveEntries}
                onToggleEntryExpanded={cb.toggleEntryExpanded}
                onPromoteEntryTodos={cb.promoteEntryTodos}
                onPromoteEntryToMemory={cb.promoteEntryToMemory}
                onTriggerCrmQuote={cb.triggerCrmQuote}
                onDeleteEntry={cb.deleteEntry}
                onCopyDraft={cb.copyDraft}
                channels={s.channels}
                searchChannelId={s.searchChannelId}
                searchQuery={s.searchQuery}
                searchResult={s.searchResult}
                totalIndexed={s.totalIndexed}
                searchInputRef={s.searchInputRef}
                onClearSearchChannel={cb.clearSearchChannel}
                onSearchQueryChange={cb.searchQueryChange}
                onRunHybridSearch={cb.runHybridSearch}
                    busyAction={s.busyAction}
                  />
                )}
              </div>
            )}
          </div>
        </main>
      )}

      <TokenMeterBar
        meter={s.dailyTokenMeter}
        onOpenSettings={() => a.openSettingsModal(false)}
      />

      <CommandPaletteDialog
        dialogRef={s.commandDialogRef}
        open={s.commandOpen}
        shellMode={s.shellMode}
        channels={s.channels}
        sessions={s.sessions}
        memoryProfiles={s.memoryProfiles}
        onToggleShellMode={cb.toggleShellMode}
        onGenerateBrief={cb.generateBrief}
        onPatrol={cb.scanAll}
        onOpenSettings={cb.openSettings}
        onOpenPairing={s.openPairingDialog}
        onNavigateTab={cb.navigateTab}
        onSelectChannel={cb.paletteSelectChannel}
        onSelectSession={cb.paletteSelectSession}
        onSelectMemory={cb.paletteSelectMemory}
        onCopyQuote={cb.copyQuote}
      />

      <DevicePairingOtpDialog
        dialogRef={s.pairingDialogRef}
        open={s.pairingOpen}
        onVerified={(code) => {
          window.localStorage.setItem("weslack_last_pairing_ts", String(Date.now()));
          s.pushToast(`已完成本地设备配对核验（尾号 ${code.slice(-2)}）`);
        }}
      />

      <ConfirmActionDialog
        dialogRef={s.confirmDialogRef}
        state={s.confirmState}
        onClear={() => s.setConfirmState(null)}
      />

      <MemorySheet360Dialog
        dialogRef={s.sheetDialogRef}
        profile={sheetProfile}
        commitments={s.sheetCommitments}
        journey={s.sheetJourney}
        neighbors={s.sheetNeighbors}
        noteDraft={sheetProfile ? s.memoryNoteDrafts[sheetProfile.memory_id] : undefined}
        sessionDraft={sheetProfile?.linked_session_ids[0] ? s.sessionDrafts[sheetProfile.linked_session_ids[0]] : undefined}
        busyAction={s.busyAction}
        onClose={a.handleCloseMemorySheet}
        onNoteDraftChange={(id, val) => s.setMemoryNoteDrafts((prev) => ({ ...prev, [id]: val }))}
        onSaveNote={(prof, pin) => a.handleSaveMemoryNote(prof, pin)}
        onAddCommitment={(input) => a.handleAddSheetCommitment(input)}
        onRetireCommitment={(cid, mid, status) => a.handleRetireSheetCommitment(cid, mid, status)}
        onGenerateFollowupPreview={cb.generateFollowupPreview}
        onSaveSessionDraft={cb.saveSessionDraft}
        onResolveFactConflict={cb.resolveFactConflict}
        onCopyFollowup={async (_prof, text) => {
          const ok = await copyTextWithFallback(text);
          if (!ok) console.warn("[MemorySheet360] copyTextWithFallback returned false");
        }}
        onAskChief={async (prof) => {
          s.sheetDialogRef.current?.close();
          s.setPrimaryTab("today");
          s.setAgentSubView("inbox");
          s.setAgentDraft(`结合「${prof.title}」的 360 档案与生效约定，梳理下一步动作并拟一版人话回复。`);
        }}
        onTogglePin={(prof) => void a.handleSaveMemoryNote(prof, !prof.pinned)}
        onDeleteProfile={(mid) => {
          s.sheetDialogRef.current?.close();
          void a.handleDeleteMemoryProfile(mid);
        }}
        onNotify={s.pushToast}
      />

      <SettingsDialog
        dialogRef={s.settingsDialogRef}
        open={s.settingsOpen}
        providerFieldsetRef={s.providerFieldsetRef}
        settings={s.settings}
        onSettingsChange={cb.settingsChange}
        providerDraft={s.providerDraft}
        onProviderDraftChange={cb.providerDraftChange}
        providerSettings={s.providerSettings}
        providerPresets={s.providerPresets}
        onApplyPreset={cb.applyPreset}
        localRuntime={s.localRuntime}
        hardwarePod={s.hardwarePod}
        activeSessionId={s.activeSessionId}
        onRefreshLocalRuntime={cb.refreshLocalRuntime}
        onControlLocalRuntime={cb.controlLocalRuntime}
        onRehearseHardwarePod={cb.rehearsePodFromSettings}
        onOpenPairingDialog={s.openPairingDialog}
        proactiveSettings={s.proactiveSettings}
        onProactiveSettingsChange={cb.proactiveSettingsChange}
        sessions={s.sessions}
        settingsSessionQuery={s.settingsSessionQuery}
        onSettingsSessionQueryChange={cb.settingsSessionQueryChange}
        onToggleSessionWhitelist={cb.toggleSessionWhitelist}
        onApplyDenoiseAll={cb.applyDenoiseAll}
        onReplayOnboarding={cb.replayOnboarding}
        onRebuildVectors={cb.rebuildVectors}
        themePref={s.themePref}
        onThemePrefChange={cb.themePrefChange}
        shellMode={s.shellMode}
        onShellModeChange={cb.shellModeChange}
        telemetry={s.telemetry}
        onResetTelemetry={cb.resetTelemetry}
        cloudCatalog={CLOUD_CATALOG}
        onOpenCloudModal={cb.openCloudModal}
        onSaveSettings={cb.saveSettings}
        trustState={s.trustState}
        onLoadTrustAndUsage={cb.loadTrustAndUsage}
        onCreateSnapshot={cb.createSafeSnapshot}
        onSaveAiBudget={cb.saveAiBudget}
        onResetLearnedRule={cb.resetLearnedRule}
        onNotify={cb.notify}
        busyAction={s.busyAction}
      />

      <SalesDeliverablesDialog
        dialogRef={s.deliverablesDialogRef}
        open={s.deliverablesOpen}
        settings={s.settings}
        defaultCustomerName={
          s.sessions.find((x) => x.session_id === s.activeSessionId)?.title ?? ""
        }
        onNotify={cb.notify}
      />

      <HelpAndPlansDialogs
        helpDialogRef={s.helpDialogRef}
        cloudDialogRef={s.cloudDialogRef}
        helpOpen={s.helpOpen}
        cloudOpen={s.cloudOpen}
        waitlistEmailRef={s.waitlistEmailRef}
        helpLang={s.helpLang}
        onHelpLangChange={cb.helpLangChange}
        cloudCatalog={CLOUD_CATALOG}
        selectedPlanId={s.selectedPlanId}
        onSelectPlanId={cb.selectPlanId}
        waitlistEmail={s.waitlistEmail}
        onWaitlistEmailChange={cb.waitlistEmailChange}
        waitlistScenario={s.waitlistScenario}
        onWaitlistScenarioChange={cb.waitlistScenarioChange}
        waitlistConsent={s.waitlistConsent}
        onWaitlistConsentChange={cb.waitlistConsentChange}
        waitlistResult={s.waitlistResult}
        onClearWaitlistResult={cb.clearWaitlistResult}
        onSubmitCloudWaitlist={cb.submitCloudWaitlist}
        busyAction={s.busyAction}
      />

      <UndoToastRegion
        toasts={s.toasts}
        modalOpen={s.anyModalOpen}
        onDismiss={s.dismissToast}
      />
    </div>
  );
}
