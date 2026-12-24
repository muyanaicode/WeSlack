import type { FormEvent, KeyboardEvent, ReactElement } from "react";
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
import { MemoryHubView } from "./features/MemoryHubView";
import { MemorySheet360Dialog } from "./features/MemorySheet360Dialog";
import { OnboardingOverlay } from "./features/OnboardingOverlay";
import { SettingsDialog } from "./features/SettingsDialog";
import { createWeSlackActions } from "./hooks/useWeSlackActions";
import { CLOUD_CATALOG, useWeSlackState } from "./hooks/useWeSlackState";
import { callBackendRpc } from "./lib/bridge";
import { copyTextWithFallback } from "./lib/clipboard";
import { describeDataDestination, TRIAGE_INBOX_CHANNEL_ID } from "./lib/formatters";
import { ConfirmActionDialog, UndoToastRegion } from "./ui/Primitives";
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
        `已生成 CRM 报价单 ${q.quote_no}（${q.currency} ${Math.round(q.final_total).toLocaleString("en-US")}）`,
      );
    } else {
      s.pushToast("已生成脱敏 CRM 报价预览（可在设置填入远端接口实跑）");
    }
  };

  const forcedOnboardingPreview =
    new URLSearchParams(window.location.search).get("onboarding") === "1";
  const showOnboarding = (!s.onboarded || forcedOnboardingPreview) && !s.loading && !s.errorState;
  const onboardingCandidates = s.sessions
    .filter((sess) => !sess.blacklisted && !sess.whitelisted && sess.circle !== "family_inner")
    .sort((x, y) => y.message_count - x.message_count)
    .slice(0, 8);
  const destination = describeDataDestination(s.providerSettings);
  const triageChannel = s.channels.find((c) => c.channel_id === TRIAGE_INBOX_CHANNEL_ID) ?? null;
  const channelsBadgeCount =
    triageChannel && triageChannel.span_count > 0
      ? triageChannel.span_count
      : s.channels.filter((c) => c.channel_id !== TRIAGE_INBOX_CHANNEL_ID).length;
  const scopedMessages =
    s.highlightedMessageIds.size > 0
      ? s.messages.filter((m) => s.highlightedMessageIds.has(m.message_id))
      : s.messages;
  const sheetProfile = s.sheetProfileId
    ? (s.memoryProfiles.find((m) => m.memory_id === s.sheetProfileId) ?? null)
    : null;
  const pausedSessionsCount =
    s.unifiedCounters?.paused_sessions ??
    s.sessions.filter((sess) => (sess.agent_paused_until ?? 0) > Date.now() / 1000).length;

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
          candidates={onboardingCandidates}
          selectedIds={s.onboardingSelected}
          busy={s.onboardingBusy}
          busyAction={s.busyAction}
          result={s.onboardingResult}
          ahaHighlight={s.onboardingAhaCard}
          onSyncSessions={async () => {
            s.setBusyAction("onboarding-sync");
            await callBackendRpc("sync_vault_sessions", { limit: 5000 });
            await s.loadBootstrap(true);
            s.setBusyAction(null);
          }}
          onBeginPick={() => {
            s.setOnboardingSelected(new Set(onboardingCandidates.map((x) => x.session_id)));
            s.setOnboardingStep(1);
          }}
          onToggleSession={(sid) =>
            s.setOnboardingSelected((prev) => {
              const next = new Set(prev);
              if (next.has(sid)) next.delete(sid);
              else next.add(sid);
              return next;
            })
          }
          onActivate={() => void a.handleOnboardingActivate()}
          onComplete={() => {
            window.localStorage.setItem("weslack_onboarded_v1", "1");
            s.setOnboarded(true);
            s.setOnboardingStep(0);
            s.setTab("agent");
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
              <span>
                {s.daemonStatus?.running
                  ? `分身在线 · 今日待拍板 ${s.focusItems.length}`
                  : `待命 · 今日待拍板 ${s.focusItems.length}`}
              </span>
            </span>
            {s.shellMode === "studio" && (
              <button
                type="button"
                className={`trust-pill ${destination.remote ? "trust-pill-remote" : ""}`}
                data-testid="data-destination"
                title={`${destination.text}（点击切换模型槽位）`}
                onClick={() => a.openSettingsModal(true)}
              >
                <IconLock size={16} />
                <span>{destination.shortText}</span>
              </button>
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
              className="btn btn-compact"
              data-testid="toggle-shell-mode-btn"
              title="切换微信贴边窄栏 / 宽屏深度工作台（⌘\）"
              onClick={() => s.updateShellMode(s.shellMode === "sidecar" ? "studio" : "sidecar")}
            >
              <IconSidebarMode size={16} />
              <span>{s.shellMode === "sidecar" ? "工作台" : "贴边"}</span>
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

        <nav className="segmented-nav" role="tablist" aria-label="主分身与底层可查账本">
          <button
            type="button"
            role="tab"
            className="tab-btn"
            aria-selected={s.tab === "agent"}
            data-testid="tab-agent"
            onClick={() => {
              s.setTab("agent");
              s.setAgentSubView("inbox");
              s.setContextExpanded(false);
            }}
          >
            <span>主分身</span>
            <span className="count-pill">{s.focusItems.length}</span>
            <span className="tab-kbd" aria-hidden="true">⌘1</span>
          </button>
          <button
            type="button"
            role="tab"
            className="tab-btn"
            aria-selected={s.tab === "channels"}
            data-testid="tab-channels"
            onClick={() => {
              s.setTab("channels");
              s.setContextExpanded(false);
            }}
          >
            <span>脉络账本</span>
            <span className="count-pill">{channelsBadgeCount}</span>
            <span className="tab-kbd" aria-hidden="true">⌘2</span>
          </button>
          <button
            type="button"
            role="tab"
            className="tab-btn"
            aria-selected={s.tab === "memory"}
            data-testid="tab-memory"
            onClick={() => {
              s.setTab("memory");
              s.setContextExpanded(false);
            }}
          >
            <span>记忆账本</span>
            <span className="count-pill">{s.memoryProfiles.length}</span>
            <span className="tab-kbd" aria-hidden="true">⌘3</span>
          </button>
        </nav>
      </header>

      {s.daemonStatus?.last_sync_error && !s.errorState && (
        <section className="status-banner" aria-live="polite">
          <span className="body-copy">数据源同步提示：{s.daemonStatus.last_sync_error}</span>
        </section>
      )}

      {s.loading ? (
        <section className="surface-card" aria-busy="true" data-testid="state-loading">
          <h2 className="card-title">正在读取本地只读消息索引</h2>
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
            <span>异常自愈提示（{s.errorState.error_code}）</span>
          </div>
          <p className="body-copy">{s.errorState.message}</p>
          <p className="muted-copy">{s.errorState.hint}</p>
          <div className="topbar-row">
            {s.errorState.error_code === "ERR_SESSION_NOT_WHITELISTED" && s.activeSessionId && (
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
                授权加入监听白名单
              </button>
            )}
            <button type="button" className="btn btn-compact" onClick={() => a.openSettingsModal(false)}>
              打开设置核查
            </button>
          </div>
        </section>
      ) : (
        <main className="workspace-single">
          <div className="primary-column">
            {s.tab === "agent" && (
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
                      onSelectSession={(sid) => void s.handleSelectSession(sid)}
                      onSelectChat={(cid) => void a.handleSelectAgentChat(cid)}
                      onCreateChat={(sid, cid) => void a.handleCreateAgentChat(sid, cid)}
                      onAgentChoiceChange={s.setAgentChoice}
                      onAgentDraftChange={s.setAgentDraft}
                      onSendMessage={(e) => void a.handleSendAgentMessage(e)}
                      onRespondPermission={(d) => void a.handleRespondPermission(d)}
                      onClearAlwaysAllowed={() => void a.handleClearAlwaysAllowed()}
                      onTranscribeSessionVoices={(sid) => void a.handleTranscribeSessionVoices(sid)}
                      onStageHandoff={(m, t, f, act) => void s.handleStageAgentHandoff(m, t, f, act)}
                    />
                  </>
                ) : (
                  <ChiefOfStaffView
                    shellMode={s.shellMode}
                    chiefChatId={s.chiefChatId}
                    activeChatId={s.activeChatId}
                    agentChats={s.agentChats}
                    agentTurns={s.agentTurns}
                    agentDraft={s.agentDraft}
                    agentAlwaysAllowed={s.agentAlwaysAllowed}
                    agentExecutors={s.agentExecutors}
                    agentChoice={s.agentChoice}
                    ownerVoiceProfile={s.ownerVoiceProfile}
                    agentPersona={s.agentPersona}
                    agentSkills={s.agentSkills}
                    personalBrief={s.personalBrief}
                    focusItems={s.focusItems}
                    backlogItems={s.backlogItems}
                    liveWeChatReminders={s.liveWeChatReminders}
                    highlightedReminderId={s.highlightedReminderId}
                    focusedIdx={s.focusedDecisionIdx}
                    decisionFilter={s.decisionFilter}
                    quickCommand={s.quickCommand}
                    taskDeliverables={s.taskDeliverables}
                    subscriptions={s.subscriptions}
                    subName={s.subName}
                    subQuery={s.subQuery}
                    subExclude={s.subExclude}
                    busyAction={s.busyAction}
                    onSelectChat={(cid) => void a.handleSelectAgentChat(cid)}
                    onOpenDedicatedChats={() => s.setAgentSubView("chat")}
                    onAgentChoiceChange={s.setAgentChoice}
                    onAgentDraftChange={s.setAgentDraft}
                    onSendDirectPrompt={(txt) => void a.handleSendChiefDirectPrompt(txt)}
                    onRespondPermission={(d) => void a.handleRespondPermission(d)}
                    onClearAlwaysAllowed={() => void a.handleClearAlwaysAllowed()}
                    onAgentPersonaChange={s.setAgentPersona}
                    onSavePersona={(e) => void a.handleSavePersona(e)}
                    onGenerateBrief={() => void a.handleGenerateBrief()}
                    onPushBrief={(target) => void s.handlePushPersonalBrief(target)}
                    onSanitizeWorkspace={() => void a.handleSanitizePersonalAgent()}
                    onPollFilehelper={() => void a.handlePollFilehelper()}
                    onSelectFocusedIdx={s.setFocusedDecisionIdx}
                    onFilterChange={(next) => {
                      s.setDecisionFilter(next);
                      s.setFocusedDecisionIdx(0);
                    }}
                    onQuickCommandChange={s.setQuickCommand}
                    onQuickCommandSubmit={(e) => void s.handleQuickCommandOrReminder(e)}
                    onSubNameChange={s.setSubName}
                    onSubQueryChange={s.setSubQuery}
                    onSubExcludeChange={s.setSubExclude}
                    onAddSubscription={(e) => void a.handleAddSubscription(e)}
                    onToggleSubscription={(sub) => void a.handleToggleSubscription(sub)}
                    onDeleteSubscription={(id) => void a.handleDeleteSubscription(id)}
                    onScanAll={() => void s.handleScanAll()}
                    onRefreshTasks={() => void s.handleRefreshAgentTasks()}
                    onPruneTasks={() => void a.handlePruneTasks()}
                    onApproveTask={(id) => void s.handleApproveAgentTask(id)}
                    onCompleteTask={(id) => void s.handleCompleteAgentTask(id)}
                    onDismissTask={(id) => void s.handleDismissAgentTask(id)}
                    onLoadTaskDeliverables={(id) => void a.handleLoadTaskDeliverables(id)}
                    onStageHandoff={(m, t, f, act) => void s.handleStageAgentHandoff(m, t, f, act)}
                    onActProactive={(id, act, preset) => void s.handleActProactiveItem(id, act, preset)}
                    onMuteSession={(sid) => void a.handleMuteSession(sid)}
                    onStageMaterial={(asset, mode) => void a.handleStageMaterial(asset, mode)}
                    onJumpToSession={(sid) => {
                      void s.handleSelectSession(sid);
                      s.setTab("channels");
                      s.setChannelSubView("stream");
                    }}
                    onRehearseHardwarePod={(sid, reply, file) =>
                      void a.handleRehearseHardwarePod(sid, reply, file, false)
                    }
                    sessions={s.sessions}
                    awaitingReplyCount={s.unifiedCounters?.awaiting_reply_sessions ?? 0}
                    activeCommitmentsCount={s.unifiedCounters?.active_commitments ?? 0}
                    pausedSessionsCount={pausedSessionsCount}
                    onToggleSessionPause={(sid, paused) =>
                      void a.handleToggleSessionPause(sid, paused)
                    }
                    onGenerateFollowupDraft={(sid, title) =>
                      void a.handleGenerateFollowupDraft(sid, title)
                    }
                  />
                )}
              </>
            )}

            {s.tab === "channels" && (
              <ChannelsView
                shellMode={s.shellMode}
                subView={s.channelSubView}
                onSubViewChange={(next) => {
                  s.setChannelSubView(next);
                  if (next !== "clusters") s.setContextExpanded(false);
                }}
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
                onSelectChannel={(cid) => void s.handleSelectChannel(cid)}
                onToggleCreateChannel={() => s.setShowCreateChannel((p) => !p)}
                onToggleAddAnchor={() => s.setShowAddAnchor((p) => !p)}
                onChannelFilterChange={s.setChannelFilter}
                onNewChannelNameChange={s.setNewChannelName}
                onNewChannelDomainChange={s.setNewChannelDomain}
                onCreateChannel={(e) => void s.handleCreateChannel(e)}
                onNewAnchorTypeChange={s.setNewAnchorType}
                onNewAnchorValueChange={s.setNewAnchorValue}
                onAddAnchor={(e) => void s.handleAddAnchor(e)}
                onDeleteAnchor={(aid) => void s.handleDeleteAnchor(aid)}
                onConfirmProposedChannel={(sp) => void s.handleConfirmProposedChannel(sp)}
                onProposalNameChange={(sid, val) =>
                  s.setProposalNames((prev) => ({ ...prev, [sid]: val }))
                }
                onProposalBindPeopleChange={(sid, checked) =>
                  s.setProposalBindPeople((prev) => ({ ...prev, [sid]: checked }))
                }
                onAssignSpanChannel={(sp, cid, learn) => void s.handleAssignSpanChannel(sp, cid, learn)}
                onSplitSpan={(spid, mid) => void s.handleSplitSpan(spid, mid)}
                onToggleSpanExpanded={(spid) =>
                  s.setExpandedSpanIds((prev) => {
                    const next = new Set(prev);
                    if (next.has(spid)) next.delete(spid);
                    else next.add(spid);
                    return next;
                  })
                }
                onUndoChannelOp={() => void s.handleUndoChannelOp()}
                onRebuildChannels={() => void s.handleRebuildChannels()}
                onMuteChannel={(cid) => void a.handleMuteChannel(cid)}
                onSearchInChannel={(cid) => {
                  s.setSearchChannelId(cid);
                  s.setTab("memory");
                  s.setMemorySubView("search");
                  if (s.searchQuery.trim()) void a.handleRunHybridSearch(undefined, cid);
                }}
                onCreateAgentChat={(sid, cid, spid) => void a.handleCreateAgentChat(sid, cid, spid)}
                onTranscribeVoiceMessage={(mid) => void a.handleTranscribeVoiceMessage(mid)}
                onExtractImageText={(mid) => void a.handleExtractImageText(mid)}
                onSelectSession={(sid) => void s.handleSelectSession(sid)}
                onSetSessionCircle={(sid, circle) => void a.handleSetSessionCircle(sid, circle)}
                onSetSessionRouting={(sid, mode) => void s.handleSetSessionRouting(sid, mode)}
                onSyncVaultSessions={() => void a.handleSyncVaultSessions()}
                onSyncBeeperSessions={() => void a.handleSyncBeeperSessions()}
                onSyncBeeperHistory={() => void a.handleSyncBeeperHistory()}
                onSyncVaultHistory={() => void a.handleSyncVaultHistory()}
                onRefreshClusters={() => void a.handleRefreshClusters()}
                onLocateClusterContext={(card) => {
                  if (s.selectedClusterId === card.cluster_id && s.contextExpanded) {
                    s.setContextExpanded(false);
                    return;
                  }
                  s.setSelectedClusterId(card.cluster_id);
                  s.setHighlightedMessageIds(new Set(card.message_ids));
                  s.setContextExpanded(true);
                }}
                onCloseContextDrawer={() => s.setContextExpanded(false)}
                onSyncInsight={(k, id, prev) => s.handleSyncInsight(k, id, prev)}
                onToggleTodo={(t) => void a.handleToggleTodo(t)}
                onStartEditTodo={(t) => {
                  s.setEditingTodoId(t.todo_id);
                  s.setEditingTodoTitle(t.title);
                }}
                onEditTodoTitleChange={s.setEditingTodoTitle}
                onSaveTodoTitle={(id) => void a.handleSaveTodoTitle(id)}
                onCancelEditTodo={() => s.setEditingTodoId(null)}
                onDeleteTodo={(id) => void a.handleDeleteTodo(id)}
                onPushTodo={(id, target) => void s.handlePushTodo(id, target)}
                onExportTodoIcs={(id) => void a.handleExportTodoIcs(id)}
              />
            )}

            {s.tab === "memory" && (
              <MemoryHubView
                shellMode={s.shellMode}
                subView={s.memorySubView}
                onSubViewChange={s.setMemorySubView}
                memoryProfiles={s.memoryProfiles}
                memoryKindFilter={s.memoryKindFilter}
                onMemoryKindFilterChange={s.setMemoryKindFilter}
                memoryQuery={s.memoryQuery}
                onMemoryQueryChange={s.setMemoryQuery}
                memoryNoteDrafts={s.memoryNoteDrafts}
                onMemoryNoteDraftChange={(id, val) =>
                  s.setMemoryNoteDrafts((prev) => ({ ...prev, [id]: val }))
                }
                newMemTitle={s.newMemTitle}
                newMemKind={s.newMemKind}
                newMemSubtitle={s.newMemSubtitle}
                newMemSummary={s.newMemSummary}
                newMemNotes={s.newMemNotes}
                onNewMemTitleChange={s.setNewMemTitle}
                onNewMemKindChange={s.setNewMemKind}
                onNewMemSubtitleChange={s.setNewMemSubtitle}
                onNewMemSummaryChange={s.setNewMemSummary}
                onNewMemNotesChange={s.setNewMemNotes}
                onSynthesizeMemories={() => void a.handleSynthesizeMemories()}
                onCreateMemoryProfile={(e) => void a.handleCreateMemoryProfile(e)}
                onSaveMemoryNote={(prof, pin) => void a.handleSaveMemoryNote(prof, pin)}
                onDeleteMemoryProfile={(mid) => void a.handleDeleteMemoryProfile(mid)}
                onStartAgentWithMemory={async (prof) => {
                  await a.handleCreateAgentChat(
                    prof.linked_session_ids[0] ?? s.activeSessionId,
                    prof.linked_channel_id ?? s.activeChannelId,
                  );
                  s.setAgentDraft(`结合「${prof.title}」的长期记忆与历史承诺，梳理下一步动作并拟一版人话回复。`);
                }}
                onSyncContactMoments={(sid) => void a.handleSyncContactMoments(sid)}
                onOpenMemorySheet={(prof) => a.handleOpenMemorySheet(prof)}
                materials={s.materials}
                materialQuery={s.materialQuery}
                newMatTitle={s.newMatTitle}
                newMatKind={s.newMatKind}
                newMatFilePath={s.newMatFilePath}
                newMatContent={s.newMatContent}
                newMatTags={s.newMatTags}
                scanDirInput={s.scanDirInput}
                onSearchMaterials={(q) => void a.handleSearchMaterials(q)}
                onNewMatTitleChange={s.setNewMatTitle}
                onNewMatKindChange={s.setNewMatKind}
                onNewMatFilePathChange={s.setNewMatFilePath}
                onNewMatContentChange={s.setNewMatContent}
                onNewMatTagsChange={s.setNewMatTags}
                onScanDirInputChange={s.setScanDirInput}
                onAddMaterial={(e) => void a.handleAddMaterial(e)}
                onScanMaterialDir={(e) => void a.handleScanMaterialDir(e)}
                onSyncWechatFavorites={() => void a.handleSyncWechatFavorites()}
                onStageMaterialSend={(asset, mode) => void a.handleStageMaterial(asset, mode)}
                onDeleteMaterial={(id) => void a.handleDeleteMaterial(id)}
                entries={s.entries}
                pasteChat={s.pasteChat}
                pasteText={s.pasteText}
                pasteStatus={s.pasteStatus}
                archiveQuery={s.archiveQuery}
                expandedEntryId={s.expandedEntryId}
                copiedDraftKey={s.copiedDraftKey}
                pasteFormRef={s.pasteFormRef}
                pasteTextRef={s.pasteTextRef}
                onPasteChatChange={s.setPasteChat}
                onPasteTextChange={s.setPasteText}
                onAnalyzePaste={(e) => void handleAnalyzePaste(e)}
                onPasteKeyDown={(e: KeyboardEvent<HTMLTextAreaElement>) => {
                  if ((e.ctrlKey || e.metaKey) && e.key === "Enter" && !e.nativeEvent.isComposing) {
                    e.preventDefault();
                    s.pasteFormRef.current?.requestSubmit();
                  }
                }}
                onArchiveQueryChange={(val) => {
                  s.setArchiveQuery(val);
                  window.clearTimeout(s.archiveTimerRef.current);
                  s.archiveTimerRef.current = window.setTimeout(() => {
                    void a.handleSearchArchiveEntries(val);
                  }, 250);
                }}
                onSearchArchiveEntries={(q) => void a.handleSearchArchiveEntries(q)}
                onToggleEntryExpanded={s.setExpandedEntryId}
                onPromoteEntryTodos={(id) => void a.handlePromoteEntryTodos(id)}
                onPromoteEntryToMemory={(id) => void a.handlePromoteEntryToMemory(id)}
                onTriggerCrmQuote={(item) => void handleTriggerCrmQuote(item)}
                onDeleteEntry={s.handleDeleteEntry}
                onCopyDraft={(k, txt) => void a.handleCopyDraft(k, txt)}
                channels={s.channels}
                searchChannelId={s.searchChannelId}
                searchQuery={s.searchQuery}
                searchResult={s.searchResult}
                totalIndexed={s.totalIndexed}
                searchInputRef={s.searchInputRef}
                onClearSearchChannel={() => {
                  s.setSearchChannelId("");
                  void a.handleRunHybridSearch(undefined, "");
                }}
                onSearchQueryChange={s.setSearchQuery}
                onRunHybridSearch={(e, cid) => void a.handleRunHybridSearch(e, cid)}
                busyAction={s.busyAction}
              />
            )}
          </div>
        </main>
      )}

      <CommandPaletteDialog
        dialogRef={s.commandDialogRef}
        shellMode={s.shellMode}
        channels={s.channels}
        memoryProfiles={s.memoryProfiles}
        onToggleShellMode={() => s.updateShellMode(s.shellMode === "sidecar" ? "studio" : "sidecar")}
        onGenerateBrief={() => void a.handleGenerateBrief()}
        onPatrol={() => void s.handleScanAll()}
        onOpenSettings={(scroll) => a.openSettingsModal(scroll)}
        onNavigateTab={(next) => {
          s.setTab(next);
          s.setContextExpanded(false);
        }}
        onSelectChannel={(cid) => {
          s.setTab("channels");
          s.setChannelSubView("stream");
          void s.handleSelectChannel(cid);
        }}
        onSelectMemory={(q) => {
          s.setTab("memory");
          s.setMemorySubView("profiles");
          s.setMemoryQuery(q);
        }}
        onCopyQuote={(text) => void a.handleCopyDraft("cmd-quote", text)}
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
        busyAction={s.busyAction}
        onClose={a.handleCloseMemorySheet}
        onNoteDraftChange={(id, val) =>
          s.setMemoryNoteDrafts((prev) => ({ ...prev, [id]: val }))
        }
        onSaveNote={(prof, pin) => a.handleSaveMemoryNote(prof, pin)}
        onAddCommitment={(input) => a.handleAddSheetCommitment(input)}
        onRetireCommitment={(cid, mid) => a.handleRetireSheetCommitment(cid, mid)}
        onCopyFollowup={async (_prof, text) => {
          const ok = await copyTextWithFallback(text);
          if (!ok) console.warn("[MemorySheet360] copyTextWithFallback returned false");
        }}
        onAskChief={async (prof) => {
          s.sheetDialogRef.current?.close();
          await a.handleCreateAgentChat(
            prof.linked_session_ids[0] ?? s.activeSessionId,
            prof.linked_channel_id ?? s.activeChannelId,
          );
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
        providerFieldsetRef={s.providerFieldsetRef}
        settings={s.settings}
        onSettingsChange={s.setSettings}
        providerDraft={s.providerDraft}
        onProviderDraftChange={s.setProviderDraft}
        providerSettings={s.providerSettings}
        providerPresets={s.providerPresets}
        onApplyPreset={a.handleApplyProviderPreset}
        localRuntime={s.localRuntime}
        hardwarePod={s.hardwarePod}
        activeSessionId={s.activeSessionId}
        onRefreshLocalRuntime={() => void a.handleRefreshLocalRuntime()}
        onControlLocalRuntime={(act, mp) => void a.handleControlLocalRuntime(act, mp)}
        onRehearseHardwarePod={(sid) => void a.handleRehearseHardwarePod(sid, undefined, undefined, false)}
        proactiveSettings={s.proactiveSettings}
        onProactiveSettingsChange={s.setProactiveSettings}
        sessions={s.sessions}
        settingsSessionQuery={s.settingsSessionQuery}
        onSettingsSessionQueryChange={s.setSettingsSessionQuery}
        onToggleSessionWhitelist={async (sid, whitelisted) => {
          const wl = await callBackendRpc<{ sessions: ChatSession[] }>("set_session_whitelist", {
            session_id: sid,
            whitelisted,
          });
          if (wl.ok) s.setSessions(wl.data.sessions);
        }}
        onApplyDenoiseAll={() => void a.handleApplyDenoiseAll()}
        onReplayOnboarding={() => {
          window.localStorage.removeItem("weslack_onboarded_v1");
          s.setOnboarded(false);
          s.setOnboardingStep(0);
          s.setOnboardingSelected(new Set());
          s.settingsDialogRef.current?.close();
        }}
        onRebuildVectors={() => void a.handleRebuildVectors()}
        themePref={s.themePref}
        onThemePrefChange={s.setThemePref}
        shellMode={s.shellMode}
        onShellModeChange={s.updateShellMode}
        telemetry={s.telemetry}
        onResetTelemetry={s.handleResetTelemetry}
        cloudCatalog={CLOUD_CATALOG}
        onOpenCloudModal={() => s.cloudDialogRef.current?.showModal()}
        onSaveSettings={(e) => void a.handleSaveSettings(e)}
        busyAction={s.busyAction}
      />

      <HelpAndPlansDialogs
        helpDialogRef={s.helpDialogRef}
        cloudDialogRef={s.cloudDialogRef}
        waitlistEmailRef={s.waitlistEmailRef}
        helpLang={s.helpLang}
        onHelpLangChange={s.setHelpLang}
        cloudCatalog={CLOUD_CATALOG}
        selectedPlanId={s.selectedPlanId}
        onSelectPlanId={s.setSelectedPlanId}
        waitlistEmail={s.waitlistEmail}
        onWaitlistEmailChange={s.setWaitlistEmail}
        waitlistScenario={s.waitlistScenario}
        onWaitlistScenarioChange={s.setWaitlistScenario}
        waitlistConsent={s.waitlistConsent}
        onWaitlistConsentChange={s.setWaitlistConsent}
        waitlistResult={s.waitlistResult}
        onClearWaitlistResult={() => s.setWaitlistResult(null)}
        onSubmitCloudWaitlist={(e) => void a.handleSubmitCloudWaitlist(e)}
        busyAction={s.busyAction}
      />

      <UndoToastRegion
        toasts={s.toasts}
        modalOpen={s.isAnyModalOpen()}
        onDismiss={s.dismissToast}
      />
    </div>
  );
}
