import {
  memo,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ChangeEvent,
  type FormEvent,
  type KeyboardEvent,
  type ReactElement,
} from "react";
import {
  IconCheck,
  IconClose,
  IconCopy,
  IconPaperclip,
  IconSendExternal,
  IconTrash,
} from "../components/Icons";
import { type DecisionFilter, type UnifiedDecisionItem } from "../lib/decisionStream";
import { extractSuggestedReply, formatClock, formatDateTimeShort, type ShellMode } from "../lib/formatters";
import { ContextDropzone, type DroppedContextFile } from "../ui/primitives/index";
import { BrainDiffCard } from "./BrainDiffCard";
import { DailyPulseDeck } from "./DailyPulseDeck";
import { DualStrategyReplyDeck } from "./DualStrategyReplyDeck";
import { EvidenceAnswerCard } from "./EvidenceAnswerCard";
import { WeChatSidecarReplyDock } from "./WeChatSidecarReplyDock";
import type {
  AgendaSlot, AgentChat, AgentChatTurn, AgentDeliverables, AgentExecutor, AgentSkillSummary,
  ChatSession, CommitmentsRadarReport, DailyPulseCard, DailyPulseReport, DailyRhythmBrief,
  DualStrategyReplyBundle, EvidenceReport, LivingBrainSnapshot, LivingThreadTurn, MaterialAsset,
  MemorySheetTarget, OwnerVoiceProfile, PersonalAgentPersona, PersonalBriefReport, ProactiveItem,
  SessionDraftStateEntry, SidecarSnapPlan, WatchSubscription,
} from "../types";

const STARTER_CHIPS: ReadonlyArray<string> = [
  "今天最值得我优先回的 3 个人是谁？",
  "帮我盯住重要客户明天下午前是否回报价",
  "以后不重要的水群别再提醒我",
];

function timeGreeting(ownerName: string): string {
  const hour = new Date().getHours();
  const base = hour < 12 ? "早上好" : hour < 18 ? "下午好" : "晚上好";
  const clean = ownerName.trim();
  if (!clean || clean === "我" || clean === "你" || clean === "主理人") return base;
  return `${base}，${clean}`;
}

export interface ChiefOfStaffViewProps {
  shellMode: ShellMode;
  chiefChatId: string;
  activeChatId: string;
  agentTurns: AgentChatTurn[];
  agentDraft: string;
  busyAction: string | null;
  focusItems: UnifiedDecisionItem[];
  dailyPulse?: DailyPulseReport | null;
  livingBrain?: LivingBrainSnapshot | null;
  personalTurns?: LivingThreadTurn[];
  ownerVoiceProfile?: OwnerVoiceProfile | null;
  agentPersona?: PersonalAgentPersona;
  personalBrief?: PersonalBriefReport | null;
  dailyRhythmBrief?: DailyRhythmBrief | null;
  commitmentsRadar?: CommitmentsRadarReport | null;
  sessionDrafts?: Record<string, SessionDraftStateEntry>;
  fastInvestigation?: EvidenceReport | null;
  agentAlwaysAllowed?: string[];
  sessions?: ChatSession[];
  activeSessionId?: string;
  snap?: SidecarSnapPlan | null;
  onSyncSnap?: (activateWechat: boolean) => void;
  onSelectSession?: (sessionId: string) => void;
  onAgentDraftChange: (text: string) => void;
  onSendPersonalTurn?: (
    message: string,
    options?: {
      quickAction?: "summarize" | "suggest_reply" | "extract_order";
      sessionId?: string;
    },
  ) => void;
  onClearConversation?: () => void;
  onSendDirectPrompt?: (promptText: string) => void;
  onUndoBrainRevision?: (revisionId: string) => void;
  onRefreshDailyPulse?: () => void;
  onCompletePulseCard?: (card: DailyPulseCard) => void;
  onDismissPulseCardWithLearn?: (card: DailyPulseCard) => void;
  onOpenLivingBrain?: () => void;
  onOpenDeliverables?: () => void;
  onCancelAgentChat?: (chatId?: string) => void;
  onRespondPermission?: (decision: "once" | "always" | "reject") => void;
  onClearAlwaysAllowed?: () => void;
  onClearInvestigation?: () => void;
  onCloseCommitment?: (commitmentId: string, status: "fulfilled" | "closed") => void;
  onSaveSessionDraft?: (sessionId: string, text: string, sourceKind?: string) => void;
  onClearSessionDraft?: (sessionId: string) => void;
  onGenerateFollowupPreview?: (
    sessionId: string,
    sessionTitle?: string,
  ) => Promise<{ draft: string; sources: string[]; bundle?: DualStrategyReplyBundle | null } | null>;
  onOpenMemorySheet?: (target: MemorySheetTarget) => void;
  onJumpToSession?: (sessionId: string) => void;
  onApproveTask?: (taskId: string) => void;
  onActProactive?: (itemId: string, action: "done" | "dismiss" | "snooze", snoozePreset?: string) => void;
  onStageHandoff: (mode: "copy_reply" | "clipboard_file" | "reveal_finder" | "activate_wechat" | "bundle_handoff", text?: string, filePath?: string, activateWechat?: boolean) => void;
  onNotify?: (message: string) => void;
  // Optional legacy pass-through props retained for smooth transition
  agentChats?: AgentChat[];
  agentExecutors?: AgentExecutor[];
  agentChoice?: string;
  agentSkills?: AgentSkillSummary[];
  agendaSlots?: AgendaSlot[];
  backlogItems?: UnifiedDecisionItem[];
  liveWeChatReminders?: ProactiveItem[];
  highlightedReminderId?: string | null;
  focusedIdx?: number;
  decisionFilter?: DecisionFilter;
  quickCommand?: string;
  taskDeliverables?: Record<string, AgentDeliverables>;
  subscriptions?: WatchSubscription[];
  subName?: string;
  subQuery?: string;
  subExclude?: string;
  awaitingReplyCount?: number;
  activeCommitmentsCount?: number;
  pausedSessionsCount?: number;
  onSelectChat?: (chatId: string) => void;
  onOpenDedicatedChats?: () => void;
  onAgentChoiceChange?: (id: string) => void;
  onRunChiefInvestigate?: (query: string) => void;
  onAgentPersonaChange?: (next: PersonalAgentPersona) => void;
  onSavePersona?: (e: FormEvent<HTMLFormElement>) => void;
  onGenerateBrief?: () => void;
  onRefreshDailyRhythmBrief?: () => void;
  onRefreshAgenda?: () => void;
  onRefreshCommitmentsRadar?: () => void;
  onPushBrief?: (target: "feishu" | "wecom" | "dingtalk") => void;
  onSanitizeWorkspace?: () => void;
  onPollFilehelper?: () => void;
  onSelectFocusedIdx?: (idx: number) => void;
  onFilterChange?: (next: DecisionFilter) => void;
  onQuickCommandChange?: (val: string) => void;
  onQuickCommandSubmit?: (e: FormEvent<HTMLFormElement>) => void;
  onSubNameChange?: (val: string) => void;
  onSubQueryChange?: (val: string) => void;
  onSubExcludeChange?: (val: string) => void;
  onAddSubscription?: (e: FormEvent<HTMLFormElement>) => void;
  onToggleSubscription?: (sub: WatchSubscription) => void;
  onDeleteSubscription?: (subId: string) => void;
  onScanAll?: () => void;
  onRefreshTasks?: () => void;
  onPruneTasks?: () => void;
  onCompleteTask?: (taskId: string) => void;
  onDismissTask?: (taskId: string) => void;
  onLoadTaskDeliverables?: (taskId: string) => void;
  onMuteSession?: (sessionId: string) => void;
  onStageMaterial?: (asset: MaterialAsset, mode: "copy_text" | "clipboard_file" | "reveal_finder") => void;
  onRehearseHardwarePod?: (sessionId: string, replyText?: string, filePath?: string) => void;
  onToggleSessionPause?: (sessionId: string, currentlyPaused: boolean) => void;
  onGenerateFollowupDraft?: (sessionId: string, sessionTitle?: string) => void;
}

export const ChiefOfStaffView = memo(function ChiefOfStaffView(props: ChiefOfStaffViewProps): ReactElement {
  const {
    shellMode,
    chiefChatId,
    activeChatId,
    agentTurns,
    agentDraft,
    busyAction,
    focusItems,
    dailyPulse = null,
    livingBrain = null,
    personalTurns = [],
    ownerVoiceProfile = null,
    agentPersona,
    personalBrief = null,
    dailyRhythmBrief = null,
    commitmentsRadar = null,
    sessionDrafts = {},
    fastInvestigation = null,
    agentAlwaysAllowed = [],
    sessions = [],
    activeSessionId = "",
  } = props;

  const [contextFiles, setContextFiles] = useState<DroppedContextFile[]>([]);
  const threadEndRef = useRef<HTMLDivElement | null>(null);
  const attachInputRef = useRef<HTMLInputElement | null>(null);

  const ownerName =
    ownerVoiceProfile?.detected_owner_name && ownerVoiceProfile.detected_owner_name !== "我"
      ? ownerVoiceProfile.detected_owner_name
      : agentPersona?.owner_name && agentPersona.owner_name !== "我"
        ? agentPersona.owner_name
        : "你";

  const isRunning =
    busyAction === "personal-turn" ||
    personalTurns.some((t) => t.role === "agent" && t.status === "running") ||
    agentTurns.some((t) => t.role === "agent" && t.status === "running");

  const sessionTitleMap = useMemo(
    () => new Map(sessions.map((sess) => [sess.session_id, sess.title])),
    [sessions],
  );
  const effectiveSessionId = useMemo(() => {
    if (activeSessionId && sessionTitleMap.has(activeSessionId)) return activeSessionId;
    const firstCardSid = dailyPulse?.cards?.[0]?.session_id;
    if (firstCardSid) return firstCardSid;
    return sessions.find((s) => s.whitelisted && !s.blacklisted)?.session_id ?? "";
  }, [activeSessionId, sessionTitleMap, dailyPulse, sessions]);
  const effectiveSessionTitle = effectiveSessionId
    ? sessionTitleMap.get(effectiveSessionId) || "当前会话"
    : "";

  const unifiedTurns = useMemo<LivingThreadTurn[]>(() => {
    const recentAgent = agentTurns.slice(-10).map<LivingThreadTurn>((t) => ({
      turn_id: `acp:${t.turn_id}`,
      role: t.role === "user" ? "user" : "agent",
      text: t.content,
      created_ts: t.created_ts,
      status:
        t.status === "running"
          ? "running"
          : t.status === "failed"
            ? "failed"
            : t.status === "needs_permission"
              ? "needs_permission"
              : "done",
      suggested_reply: t.role === "agent" && t.status === "done" ? extractSuggestedReply(t.content) : null,
    }));
    const existingKeys = new Set(personalTurns.map((t) => `${t.role}:${t.text.trim()}`));
    const extraAcp = recentAgent.filter(
      (t) => !(t.role === "user" && existingKeys.has(`user:${t.text.trim()}`)),
    );
    return [...extraAcp, ...personalTurns].sort((a, b) => a.created_ts - b.created_ts);
  }, [agentTurns, personalTurns]);

  const activeCommitments = useMemo(() => {
    if (!commitmentsRadar) return [];
    const seen = new Set<string>();
    const combined = [
      ...commitmentsRadar.overdue,
      ...commitmentsRadar.i_owe,
      ...commitmentsRadar.waiting_on,
    ];
    return combined
      .filter((c) => {
        if (seen.has(c.commitment_id)) return false;
        seen.add(c.commitment_id);
        return true;
      })
      .slice(0, 5);
  }, [commitmentsRadar]);

  const enabledWatchersCount = useMemo(
    () => (livingBrain?.watchers ?? []).filter((w) => w.enabled).length,
    [livingBrain],
  );

  const latestPersonalTurn = personalTurns[personalTurns.length - 1];
  const latestTurnKey = latestPersonalTurn
    ? `${latestPersonalTurn.turn_id}:${latestPersonalTurn.status}:${Boolean(latestPersonalTurn.diff_receipt)}`
    : "";
  useEffect(() => {
    if (!latestTurnKey) return;
    window.requestAnimationFrame(() => {
      threadEndRef.current?.scrollIntoView({ behavior: "auto", block: "center" });
    });
  }, [latestTurnKey]);

  const trimmedDraft = agentDraft.trim();

  const submitPrompt = (
    text: string,
    quickAction?: "summarize" | "suggest_reply" | "extract_order",
  ) => {
    const clean = text.trim();
    if ((!clean && !quickAction) || isRunning) return;
    const attachmentNote =
      contextFiles.length > 0 ? `\n\n参考文件：${contextFiles.map((f) => f.name).join("、")}` : "";
    const payload = `${clean}${attachmentNote}`;
    if (props.onSendPersonalTurn) {
      props.onSendPersonalTurn(payload, {
        quickAction,
        sessionId: effectiveSessionId || undefined,
      });
    } else if (props.onSendDirectPrompt) {
      props.onSendDirectPrompt(payload);
    }
    if (contextFiles.length > 0) setContextFiles([]);
    window.requestAnimationFrame(() => {
      threadEndRef.current?.scrollIntoView({ behavior: "auto", block: "end" });
    });
  };

  const handleQuickChip = (
    action: "summarize" | "suggest_reply" | "extract_order",
    fallbackLabel: string,
  ) => {
    if (isRunning) return;
    const userHint = agentDraft.trim();
    const promptText = userHint
      ? `${fallbackLabel}：${userHint}`
      : effectiveSessionTitle
        ? `${fallbackLabel}（${effectiveSessionTitle}）`
        : fallbackLabel;
    submitPrompt(promptText, action);
  };

  const handleAttachInputChange = (e: ChangeEvent<HTMLInputElement>) => {
    const picked = Array.from(e.target.files ?? []);
    if (picked.length === 0) return;
    const existingKeys = new Set(contextFiles.map((f) => `${f.name}:${f.size}`));
    const additions: DroppedContextFile[] = [];
    for (const file of picked) {
      const key = `${file.name}:${file.size}`;
      if (existingKeys.has(key)) continue;
      additions.push({
        id: `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
        name: file.name,
        size: file.size,
        type: file.type || "文件",
      });
    }
    if (additions.length > 0) {
      setContextFiles((prev) => [...prev, ...additions].slice(-10));
      props.onNotify?.(`已添加 ${additions.length} 份本地参考文件（仅留本机）`);
    }
    e.target.value = "";
  };

  const handleComposerSubmit = (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    submitPrompt(agentDraft);
  };

  const pulseDeck = (
    <DailyPulseDeck
      shellMode={shellMode}
      dailyPulse={dailyPulse}
      fallbackFocusItems={focusItems}
      sessionDrafts={sessionDrafts}
      busyAction={busyAction}
      onStageHandoff={props.onStageHandoff}
      onCompletePulseCard={props.onCompletePulseCard}
      onDismissPulseCardWithLearn={props.onDismissPulseCardWithLearn}
      onApproveTask={props.onApproveTask}
      onActProactive={props.onActProactive}
      onSaveSessionDraft={props.onSaveSessionDraft}
      onClearSessionDraft={props.onClearSessionDraft}
      onGenerateFollowupPreview={props.onGenerateFollowupPreview}
      onOpenMemorySheet={props.onOpenMemorySheet}
      onJumpToSession={props.onJumpToSession}
      onRefreshDailyPulse={props.onRefreshDailyPulse}
    />
  );

  const livingThread = (
    <section
      className="surface-card living-thread"
      data-testid="living-thread"
      aria-label="分身对话主线"
      aria-live="polite"
    >
      {agentAlwaysAllowed.length > 0 && props.onClearAlwaysAllowed && (
        <div className="agent-permission-summary" data-testid="permission-always-summary">
          <span className="muted-copy">已自动放行：{agentAlwaysAllowed.join("、")}</span>
          <button
            type="button"
            className="btn btn-compact"
            disabled={busyAction === "agent-permission-clear"}
            onClick={props.onClearAlwaysAllowed}
          >
            恢复逐次询问
          </button>
        </div>
      )}

      {fastInvestigation && (
        <EvidenceAnswerCard
          report={fastInvestigation}
          busyAction={busyAction}
          onJumpToSession={(sid) => props.onJumpToSession?.(sid)}
          onOpenMemorySheet={props.onOpenMemorySheet}
          onCopyText={(txt) => props.onStageHandoff("copy_reply", txt, undefined, false)}
          onEscalateDeep={(q) => submitPrompt(q)}
          onDismiss={() => props.onClearInvestigation?.()}
        />
      )}

      {unifiedTurns.length === 0 ? (
        <div className="chief-empty-welcome">
          <p className="body-copy">
            直接像发微信一样告诉我：问聊天里的事、立一条盯梢规矩，或让我替你整理资料。
          </p>
          <div className="chief-quick-chips">
            {STARTER_CHIPS.map((prompt) => (
              <button
                key={prompt}
                type="button"
                className="btn btn-compact chief-chip-btn"
                disabled={isRunning}
                onClick={() => submitPrompt(prompt)}
              >
                {prompt}
              </button>
            ))}
          </div>
        </div>
      ) : (
        <div className="living-turn-list">
          {unifiedTurns.map((turn) => (
            <article
              key={turn.turn_id}
              className={`living-turn ${turn.role === "user" ? "living-turn-user" : "living-turn-agent"}`}
              data-testid={`living-turn-${turn.role}`}
            >
              <div className="agent-turn-head">
                <span className="field-label">{turn.role === "user" ? ownerName : "分身"}</span>
                <span className="mono muted-copy">{formatClock(turn.created_ts)}</span>
                {turn.role === "agent" && turn.status !== "done" && (
                  <span className={`agent-status agent-status-${turn.status}`}>
                    {turn.status === "running"
                      ? "思考整理中"
                      : turn.status === "needs_permission"
                        ? "等你同意"
                        : "未完成"}
                  </span>
                )}
              </div>

              {turn.text ? (
                <p className="agent-turn-body">{turn.text}</p>
              ) : (
                <p className="muted-copy">正在翻查聊天脉络并整理回复，随时可点下方停止…</p>
              )}

              {turn.diff_receipt && (
                <BrainDiffCard
                  receipt={turn.diff_receipt}
                  undone={turn.undone}
                  busyAction={busyAction}
                  onUndoBrainRevision={props.onUndoBrainRevision}
                  onOpenLivingBrain={props.onOpenLivingBrain}
                />
              )}

              {turn.investigation && (
                <EvidenceAnswerCard
                  report={turn.investigation}
                  busyAction={busyAction}
                  onJumpToSession={(sid) => props.onJumpToSession?.(sid)}
                  onOpenMemorySheet={props.onOpenMemorySheet}
                  onCopyText={(txt) => props.onStageHandoff("copy_reply", txt, undefined, false)}
                  onEscalateDeep={(q) => props.onSendDirectPrompt?.(q)}
                  onDismiss={() => props.onClearInvestigation?.()}
                />
              )}

              {turn.dual_reply_bundle && (
                <DualStrategyReplyDeck
                  bundle={turn.dual_reply_bundle}
                  sessionTitle={effectiveSessionTitle || undefined}
                  busy={isRunning}
                  onCopyToWeChat={(replyText) =>
                    props.onStageHandoff("copy_reply", replyText, undefined, true)
                  }
                  onPickReply={(replyText) => props.onAgentDraftChange(replyText)}
                  onRefresh={() => handleQuickChip("suggest_reply", "回复建议")}
                />
              )}

              {turn.suggested_reply && !turn.dual_reply_bundle && (
                <div className="handoff-bar" data-testid="turn-handoff-bar">
                  <span className="field-label">建议回复（仅复制，绝不自动代发）</span>
                  <p className="handoff-reply-preview">{turn.suggested_reply}</p>
                  <div className="handoff-actions">
                    <button
                      type="button"
                      className="btn btn-primary btn-compact"
                      onClick={() => props.onStageHandoff("copy_reply", turn.suggested_reply ?? "", undefined, true)}
                    >
                      <IconCopy size={16} />
                      <span>复制并切回微信</span>
                    </button>
                  </div>
                </div>
              )}

              {turn.status === "needs_permission" && props.onRespondPermission && (
                <div className="agent-permission-bar">
                  <span className="muted-copy">分身想执行一步本机操作，是否同意：</span>
                  <button type="button" className="btn btn-compact" data-testid="permission-once" disabled={busyAction === "agent-permission"} onClick={() => props.onRespondPermission?.("once")}>允许这一次</button>
                  <button type="button" className="btn btn-compact" data-testid="permission-always" disabled={busyAction === "agent-permission"} onClick={() => props.onRespondPermission?.("always")}>本次都允许</button>
                  <button type="button" className="btn btn-compact" data-testid="permission-reject" disabled={busyAction === "agent-permission"} onClick={() => props.onRespondPermission?.("reject")}>拒绝</button>
                </div>
              )}
            </article>
          ))}
          <div ref={threadEndRef} />
        </div>
      )}
    </section>
  );

  const singleComposer = (
    <form
      className="single-composer"
      onSubmit={handleComposerSubmit}
      data-testid="chief-composer-form"
    >
      <div className="composer-quick-bar" data-testid="composer-quick-bar">
        <div className="composer-quick-actions" role="group" aria-label="会话快捷指令">
          <button
            type="button"
            className="btn btn-compact"
            data-testid="quick-action-summarize"
            disabled={isRunning}
            onClick={() => handleQuickChip("summarize", "总结")}
          >
            总结
          </button>
          <button
            type="button"
            className="btn btn-compact"
            data-testid="quick-action-suggest-reply"
            disabled={isRunning}
            onClick={() => handleQuickChip("suggest_reply", "回复建议")}
          >
            回复建议
          </button>
          <button
            type="button"
            className="btn btn-compact"
            data-testid="quick-action-extract-order"
            disabled={isRunning}
            onClick={() => handleQuickChip("extract_order", "提取订单")}
          >
            提取订单
          </button>
          {props.onOpenDeliverables && (
            <button
              type="button"
              className="btn btn-compact"
              data-testid="open-deliverables-btn"
              onClick={props.onOpenDeliverables}
            >
              做报价 / 加水印
            </button>
          )}
        </div>

        <button
          type="button"
          className="btn btn-compact"
          data-testid="clear-conversation-btn"
          disabled={isRunning || (unifiedTurns.length === 0 && !fastInvestigation)}
          onClick={() => props.onClearConversation?.()}
        >
          <IconTrash size={16} />
          <span>清空对话</span>
        </button>
      </div>

      {contextFiles.length > 0 && (
        <ul className="composer-attachment-strip" aria-label="已附带的本地文件">
          {contextFiles.map((file) => (
            <li key={file.id} className="ws-file-chip">
              <span className="ws-file-chip-name">{file.name}</span>
              <button
                type="button"
                className="anchor-chip-remove"
                aria-label={`移除附件 ${file.name}`}
                onClick={() =>
                  setContextFiles((prev) => prev.filter((item) => item.id !== file.id))
                }
              >
                <IconClose size={16} />
              </button>
            </li>
          ))}
        </ul>
      )}

      <div className="single-composer-row">
        <input
          ref={attachInputRef}
          type="file"
          multiple
          className="visually-hidden"
          aria-label="选择本地附件文件"
          data-testid="composer-attach-input"
          onChange={handleAttachInputChange}
        />
        <button
          type="button"
          className="btn btn-compact composer-attach-btn"
          data-testid="composer-attach-btn"
          aria-label="添加本地文档或图片附件"
          title="添加本地文档或图片附件（仅留本机）"
          disabled={isRunning}
          onClick={() => attachInputRef.current?.click()}
        >
          <IconPaperclip size={16} />
        </button>

        <label htmlFor="chief-agent-input" className="visually-hidden">
          向微信分身提问、交代规矩或派活
        </label>
        {shellMode === "sidecar" ? (
          <input
            id="chief-agent-input"
            type="text"
            className="text-input"
            placeholder="问聊天、把订单做成 Excel、按模板出报价单，或交代规矩…"
            value={agentDraft}
            onChange={(e) => props.onAgentDraftChange(e.target.value)}
          />
        ) : (
          <textarea
            id="chief-agent-input"
            className="textarea-input"
            rows={1}
            placeholder="问聊天、交代规矩，或让我干活：把订单做成 Excel、按模板出报价单、记住客户偏好… 回车发送"
            value={agentDraft}
            onChange={(e) => props.onAgentDraftChange(e.target.value)}
            onKeyDown={(e: KeyboardEvent<HTMLTextAreaElement>) => {
              if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
                e.preventDefault();
                e.currentTarget.form?.requestSubmit();
              }
            }}
          />
        )}

        {isRunning && props.onCancelAgentChat ? (
          <button
            type="button"
            className="btn btn-danger btn-compact"
            data-testid="chief-cancel-btn"
            disabled={busyAction === "agent-cancel"}
            onClick={() => props.onCancelAgentChat?.(activeChatId || chiefChatId)}
          >
            <IconClose size={16} />
            <span>{busyAction === "agent-cancel" ? "正在停止" : "停止生成"}</span>
          </button>
        ) : (
          <button
            type="submit"
            className="btn btn-primary btn-compact"
            data-testid="chief-send-btn"
            disabled={!trimmedDraft || isRunning}
          >
            <IconSendExternal size={16} />
            <span>发给分身</span>
          </button>
        )}
      </div>

      {shellMode === "studio" && (
        <details className="raw-details">
          <summary className="raw-summary">
            {contextFiles.length > 0 ? `已附带 ${contextFiles.length} 份本地文件` : "拖放本地文档或图片（选填）"}
          </summary>
          <ContextDropzone files={contextFiles} onFilesChange={setContextFiles} onNotify={props.onNotify} compact />
        </details>
      )}
    </form>
  );

  if (shellMode === "sidecar") {
    return (
      <section className="sidecar-calm-stream" data-testid="chief-of-staff-cockpit">
        <WeChatSidecarReplyDock
          snap={props.snap ?? null}
          sessions={sessions}
          activeSessionId={effectiveSessionId}
          sessionDrafts={sessionDrafts}
          busyAction={busyAction}
          onSelectSession={props.onSelectSession}
          onSyncSnap={(activate) => props.onSyncSnap?.(activate)}
          onClearSessionDraft={props.onClearSessionDraft}
          onGenerateFollowupPreview={props.onGenerateFollowupPreview}
          onStageHandoff={props.onStageHandoff}
          onPickReplyToComposer={props.onAgentDraftChange}
          onSendPersonalTurn={props.onSendPersonalTurn}
          onOpenDeliverables={props.onOpenDeliverables}
        />
        {pulseDeck}
        {livingThread}
        {singleComposer}
      </section>
    );
  }

  const rhythmHeadline =
    dailyRhythmBrief?.headline ||
    personalBrief?.headline ||
    "分身在后台安静值守，只把真正要你拍板的事送到眼前。";

  return (
    <section className="studio-calm-grid" data-testid="chief-of-staff-cockpit">
      <div className="primary-column">
        {pulseDeck}
        {livingThread}
        {singleComposer}
      </div>

      <aside className="studio-companion-rail" aria-label="今日节律与约定">
        <section className="surface-card form-stack">
          <div className="card-header">
            <h2 className="card-title">今日节律与约定</h2>
            <span className="tag-badge">{timeGreeting(ownerName)}</span>
          </div>
          <p className="muted-copy">{rhythmHeadline}</p>

          <div className="field-group">
            <span className="field-label">
              正在跟进的约定（{activeCommitments.length}）
            </span>
            {activeCommitments.length === 0 ? (
              <p className="muted-copy">暂无未完成约定，聊到承诺我会自动替你记下。</p>
            ) : (
              <ul className="decision-box" role="list">
                {activeCommitments.map((c) => {
                  const targetName = sessionTitleMap.get(c.scope_id) || "微信联系人";
                  const isMine = c.waiting_on !== "counterparty" && c.waiting_on !== "external";
                  return (
                    <li key={c.commitment_id} className="msg-item">
                      <div className="card-header">
                        <div className="meta-row">
                          <span className="tag-badge">{isMine ? "我答应" : "等对方回"}</span>
                          {props.onOpenMemorySheet ? (
                            <button
                              type="button"
                              className="link-inline-btn"
                              onClick={() => props.onOpenMemorySheet?.({ sessionId: c.scope_id, title: targetName })}
                            >
                              {targetName}
                            </button>
                          ) : (
                            <span className="field-label">{targetName}</span>
                          )}
                        </div>
                        {c.due_at_ts && (
                          <span className="mono muted-copy">{formatDateTimeShort(c.due_at_ts)}</span>
                        )}
                      </div>
                      <p className="body-copy">{c.text}</p>
                      {props.onCloseCommitment && (
                        <div className="topbar-row">
                          <button
                            type="button"
                            className="btn btn-compact"
                            onClick={() => props.onCloseCommitment?.(c.commitment_id, "fulfilled")}
                          >
                            <IconCheck size={16} />
                            <span>标记办妥</span>
                          </button>
                        </div>
                      )}
                    </li>
                  );
                })}
              </ul>
            )}
          </div>

          <div className="card-footer">
            <span className="muted-copy">
              {enabledWatchersCount > 0 ? `正在盯梢 ${enabledWatchersCount} 件事` : "随时可口头添加盯梢"}
            </span>
            {props.onOpenLivingBrain && (
              <button
                type="button"
                className="btn btn-compact"
                data-testid="rail-open-brain-btn"
                onClick={props.onOpenLivingBrain}
              >
                <span>打开分身大脑</span>
              </button>
            )}
          </div>
        </section>
      </aside>
    </section>
  );
});
