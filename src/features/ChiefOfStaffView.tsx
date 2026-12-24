import { memo, useCallback, useMemo, useState, type FormEvent, type KeyboardEvent, type ReactElement } from "react";
import {
  IconBell,
  IconChevronDown,
  IconCopy,
  IconRefresh,
  IconSendExternal,
} from "../components/Icons";
import {
  buildDailyFocusSummary,
  type DecisionFilter,
  type UnifiedDecisionItem,
} from "../lib/decisionStream";
import { extractSuggestedReply, formatClock, type ShellMode } from "../lib/formatters";
import { ActionOverflowMenu, StructuredBriefCard } from "../ui/Primitives";
import {
  ContextDropzone,
  ContextualTooltip,
  type DroppedContextFile,
} from "../ui/primitives/index";
import { AgentInboxView } from "./AgentInboxView";
import { WeChatRemindersStrip } from "./WeChatRemindersStrip";
import type {
  AgentChat,
  AgentChatTurn,
  AgentDeliverables,
  AgentExecutor,
  AgentSkillSummary,
  ChatSession,
  MaterialAsset,
  OwnerVoiceProfile,
  PersonalAgentPersona,
  PersonalBriefReport,
  ProactiveItem,
  WatchSubscription,
} from "../types";

const CHIEF_QUICK_PROMPTS: ReadonlyArray<string> = [
  "梳理今天微信里谁找我最急，先给结论再附短句拟复",
  "总结最近收到的私聊语音与图片要点",
  "检查待履约的时间承诺与日程冲突",
];

export const ChiefOfStaffView = memo(function ChiefOfStaffView({
  shellMode,
  chiefChatId,
  activeChatId,
  agentChats,
  agentTurns,
  agentDraft,
  agentAlwaysAllowed,
  agentExecutors,
  agentChoice,
  ownerVoiceProfile,
  agentPersona,
  agentSkills,
  personalBrief,
  focusItems,
  backlogItems,
  liveWeChatReminders,
  highlightedReminderId,
  focusedIdx,
  decisionFilter,
  quickCommand,
  taskDeliverables,
  subscriptions,
  subName,
  subQuery,
  subExclude,
  busyAction,
  onSelectChat,
  onOpenDedicatedChats,
  onAgentChoiceChange,
  onAgentDraftChange,
  onSendDirectPrompt,
  onRespondPermission,
  onClearAlwaysAllowed,
  onAgentPersonaChange,
  onSavePersona,
  onGenerateBrief,
  onPushBrief,
  onSanitizeWorkspace,
  onPollFilehelper,
  onSelectFocusedIdx,
  onFilterChange,
  onQuickCommandChange,
  onQuickCommandSubmit,
  onSubNameChange,
  onSubQueryChange,
  onSubExcludeChange,
  onAddSubscription,
  onToggleSubscription,
  onDeleteSubscription,
  onScanAll,
  onRefreshTasks,
  onPruneTasks,
  onApproveTask,
  onCompleteTask,
  onDismissTask,
  onLoadTaskDeliverables,
  onStageHandoff,
  onActProactive,
  onMuteSession,
  onStageMaterial,
  onJumpToSession,
  onRehearseHardwarePod,
  sessions = [],
  awaitingReplyCount = 0,
  activeCommitmentsCount = 0,
  pausedSessionsCount = 0,
  onToggleSessionPause,
  onGenerateFollowupDraft,
  onNotify,
}: {
  shellMode: ShellMode;
  chiefChatId: string;
  activeChatId: string;
  agentChats: AgentChat[];
  agentTurns: AgentChatTurn[];
  agentDraft: string;
  agentAlwaysAllowed: string[];
  agentExecutors: AgentExecutor[];
  agentChoice: string;
  ownerVoiceProfile: OwnerVoiceProfile | null;
  agentPersona: PersonalAgentPersona;
  agentSkills: AgentSkillSummary[];
  personalBrief: PersonalBriefReport | null;
  focusItems: UnifiedDecisionItem[];
  backlogItems: UnifiedDecisionItem[];
  liveWeChatReminders: ProactiveItem[];
  highlightedReminderId: string | null;
  focusedIdx: number;
  decisionFilter: DecisionFilter;
  quickCommand: string;
  taskDeliverables: Record<string, AgentDeliverables>;
  subscriptions: WatchSubscription[];
  subName: string;
  subQuery: string;
  subExclude: string;
  busyAction: string | null;
  onSelectChat: (chatId: string) => void;
  onOpenDedicatedChats: () => void;
  onAgentChoiceChange: (id: string) => void;
  onAgentDraftChange: (text: string) => void;
  onSendDirectPrompt: (promptText: string) => void;
  onRespondPermission: (decision: "once" | "always" | "reject") => void;
  onClearAlwaysAllowed: () => void;
  onAgentPersonaChange: (next: PersonalAgentPersona) => void;
  onSavePersona: (e: FormEvent<HTMLFormElement>) => void;
  onGenerateBrief: () => void;
  onPushBrief: (target: "feishu" | "wecom" | "dingtalk") => void;
  onSanitizeWorkspace: () => void;
  onPollFilehelper: () => void;
  onSelectFocusedIdx: (idx: number) => void;
  onFilterChange: (next: DecisionFilter) => void;
  onQuickCommandChange: (val: string) => void;
  onQuickCommandSubmit: (e: FormEvent<HTMLFormElement>) => void;
  onSubNameChange: (val: string) => void;
  onSubQueryChange: (val: string) => void;
  onSubExcludeChange: (val: string) => void;
  onAddSubscription: (e: FormEvent<HTMLFormElement>) => void;
  onToggleSubscription: (sub: WatchSubscription) => void;
  onDeleteSubscription: (subId: string) => void;
  onScanAll: () => void;
  onRefreshTasks: () => void;
  onPruneTasks: () => void;
  onApproveTask: (taskId: string) => void;
  onCompleteTask: (taskId: string) => void;
  onDismissTask: (taskId: string) => void;
  onLoadTaskDeliverables: (taskId: string) => void;
  onStageHandoff: (
    mode: "copy_reply" | "clipboard_file" | "reveal_finder" | "activate_wechat" | "bundle_handoff",
    text?: string,
    filePath?: string,
    activateWechat?: boolean,
  ) => void;
  onActProactive: (itemId: string, action: "done" | "dismiss" | "snooze", snoozePreset?: string) => void;
  onMuteSession: (sessionId: string) => void;
  onStageMaterial: (asset: MaterialAsset, mode: "copy_text" | "clipboard_file" | "reveal_finder") => void;
  onJumpToSession: (sessionId: string) => void;
  onRehearseHardwarePod: (sessionId: string, replyText?: string, filePath?: string) => void;
  sessions?: ChatSession[];
  awaitingReplyCount?: number;
  activeCommitmentsCount?: number;
  pausedSessionsCount?: number;
  onToggleSessionPause?: (sessionId: string, currentlyPaused: boolean) => void;
  onGenerateFollowupDraft?: (sessionId: string, sessionTitle?: string) => void;
  onNotify?: (message: string) => void;
}): ReactElement {
  const [contextFiles, setContextFiles] = useState<DroppedContextFile[]>([]);
  const isRunning = agentTurns.some((t) => t.role === "agent" && t.status === "running");
  const trimmedDraft = agentDraft.trim();
  const looksLikeQuestion = /[？?]|(?:谁|什么|哪|怎么|为何|为什么|多少|几条|有没有)/.test(
    trimmedDraft,
  );
  const isReminderDraft =
    !looksLikeQuestion &&
    /^(?:提醒我?|记得|(?:明早|明天|今晚|下午|上午|半小时后|\d+分钟后|\d+小时后).*(?:提醒|记得|开会|跟进|发|回|交|看房|联系))/.test(
      trimmedDraft,
    );
  const ownerName =
    ownerVoiceProfile?.detected_owner_name && ownerVoiceProfile.detected_owner_name !== "我"
      ? ownerVoiceProfile.detected_owner_name
      : agentPersona.owner_name || "主理人";
  const voiceBadge = ownerVoiceProfile?.uses_space_clauses
    ? "已习得本人短句空格口吻"
    : ownerVoiceProfile && ownerVoiceProfile.sample_count > 0
      ? "已习得本人微信口吻"
      : "真人短句口吻";

  const handleChiefSubmit = (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    if (!agentDraft.trim() || isRunning) return;
    const attachmentNote =
      contextFiles.length > 0
        ? `\n\n参考文件：${contextFiles.map((f) => f.name).join("、")}`
        : "";
    onSendDirectPrompt(`${agentDraft}${attachmentNote}`);
    if (contextFiles.length > 0) setContextFiles([]);
  };

  const handleBringToChief = useCallback((item: UnifiedDecisionItem) => {
    const prompt = `帮我深入处理「${item.sessionTitle}」这件事：${item.title}。结合历史脉络给出结论，并按我的日常微信口吻拟一版简短回复。`;
    onSelectChat(chiefChatId);
    onAgentDraftChange(prompt);
  }, [onSelectChat, chiefChatId, onAgentDraftChange]);

  const handleFilterAllReminders = useCallback(() => {
    onFilterChange("reminders");
  }, [onFilterChange]);

  const focusSummary = useMemo(
    () =>
      buildDailyFocusSummary({
        focusItems,
        awaitingReplyCount,
        activeCommitmentsCount,
        pausedSessionsCount,
        ownerName,
      }),
    [focusItems, awaitingReplyCount, activeCommitmentsCount, pausedSessionsCount, ownerName],
  );

  return (
    <section
      className={shellMode === "sidecar" ? "primary-column" : "chief-cockpit-grid"}
      data-testid="chief-of-staff-cockpit"
    >
      {/* Primary Column: Persistent Chief-of-Staff Conversation */}
      <div className="chief-chat-column">
        <section className="surface-card agent-chat-surface" data-testid="chief-chat-surface">
          <div className="card-header">
            <div className="topbar-row">
              <h2 className="card-title">你的微信主分身</h2>
              <span className="tag-badge tag-accent">{ownerName}</span>
            </div>
            <div className="topbar-row">
              <div className="select-wrap">
                <label className="visually-hidden" htmlFor="chief-executor-select">
                  选择本机执行智能体
                </label>
                <select
                  id="chief-executor-select"
                  className="select-control"
                  value={agentChoice}
                  onChange={(e) => onAgentChoiceChange(e.target.value)}
                >
                  {agentExecutors.map((executor) => (
                    <option key={executor.id} value={executor.id} disabled={!executor.available}>
                      {executor.label}
                      {executor.available ? "" : "（未安装）"}
                    </option>
                  ))}
                </select>
                <IconChevronDown size={16} className="select-chevron" />
              </div>
              <ActionOverflowMenu
                label="主分身更多能力"
                items={[
                  {
                    id: "chief-sanitize",
                    label: busyAction === "sanitize-pa" ? "正在清净噪音…" : "一键洗净群噪音与伪记忆",
                    disabled: busyAction === "sanitize-pa",
                    onSelect: onSanitizeWorkspace,
                  },
                  {
                    id: "chief-filehelper",
                    label: busyAction === "filehelper-poll" ? "正在拉取随身指令…" : "同步文件传输助手随身指令",
                    disabled: busyAction === "filehelper-poll",
                    onSelect: onPollFilehelper,
                  },
                  {
                    id: "chief-brief",
                    label: busyAction === "personal-brief" ? "生成简报中…" : "生成今日分身简报",
                    disabled: busyAction === "personal-brief",
                    onSelect: onGenerateBrief,
                  },
                  {
                    id: "chief-subchats",
                    label: `切换专项子对话（${agentChats.length}）`,
                    onSelect: onOpenDedicatedChats,
                  },
                ]}
              />
            </div>
          </div>

          <div className="chief-status-strip" data-testid="chief-identity-strip">
            <ContextualTooltip content="已从你的历史微信消息学习短句习惯，拟复时保持真人表达。">
              <span className="tag-badge" tabIndex={0}>{voiceBadge}</span>
            </ContextualTooltip>
            <ContextualTooltip content="后台静默识别已授权会话的新语音与截图文字，仅在本地处理。">
              <span className="tag-badge" tabIndex={0}>语音与识图静默监听中</span>
            </ContextualTooltip>
            <ContextualTooltip content="可在手机微信给「文件传输助手」发指令，本机会自动接收并回报。">
              <span className="tag-badge" tabIndex={0}>文件传输助手随身遥控就绪</span>
            </ContextualTooltip>
          </div>

          {agentAlwaysAllowed.length > 0 && (
            <div className="agent-permission-summary" data-testid="permission-always-summary">
              <span className="muted-copy">
                本会话已自动放行：{agentAlwaysAllowed.join("、")}
              </span>
              <button
                type="button"
                className="btn btn-compact"
                disabled={busyAction === "agent-permission-clear"}
                onClick={onClearAlwaysAllowed}
              >
                撤销自动放行
              </button>
            </div>
          )}

          <div className="agent-turn-list chief-turn-scroll" aria-live="polite">
            {agentTurns.length === 0 ? (
              <div className="chief-empty-welcome">
                <p className="body-copy">
                  我是你的跨微信主分身，已直连全部白名单聊天记录、长期记忆与本机执行工具。直接吩咐要办的事，或手机发给「文件传输助手」遥控本机。
                </p>
                <div className="chief-quick-chips">
                  {CHIEF_QUICK_PROMPTS.map((q) => (
                    <button
                      key={q}
                      type="button"
                      className="btn btn-compact chief-chip-btn"
                      disabled={busyAction === "agent-send" || isRunning}
                      onClick={() => onSendDirectPrompt(q)}
                    >
                      {q}
                    </button>
                  ))}
                </div>
              </div>
            ) : (
              agentTurns.map((turn) => {
                const reply =
                  turn.role === "agent" && turn.status === "done"
                    ? extractSuggestedReply(turn.content)
                    : null;
                return (
                  <article
                    key={turn.turn_id}
                    className={`agent-turn agent-turn-${turn.role}`}
                    data-testid={`agent-turn-${turn.role}`}
                  >
                    <div className="agent-turn-head">
                      <span className="field-label">
                        {turn.role === "user" ? ownerName : "主分身"}
                      </span>
                      <span className="mono muted-copy">{formatClock(turn.created_ts)}</span>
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
                    {turn.content ? (
                      <p className="agent-turn-body">{turn.content}</p>
                    ) : (
                      <p className="muted-copy">
                        {turn.status === "running"
                          ? "正在跨微信检索与本机执行，完成后直接回报结论…"
                          : "（无内容）"}
                      </p>
                    )}
                    {reply && (
                      <div className="handoff-bar" data-testid="turn-handoff-bar">
                        <span className="field-label">2 秒回传微信（按你口吻拟复，绝不代发）</span>
                        <p className="handoff-reply-preview">{reply}</p>
                        <div className="handoff-actions">
                          <button
                            type="button"
                            className="btn btn-primary btn-compact"
                            onClick={() => onStageHandoff("copy_reply", reply, undefined, true)}
                          >
                            <IconCopy size={16} />
                            <span>复制并切回微信</span>
                          </button>
                        </div>
                      </div>
                    )}
                    {turn.status === "needs_permission" && (
                      <div className="agent-permission-bar">
                        <span className="muted-copy">分身请求执行一步需你授权的本机操作：</span>
                        <button
                          type="button"
                          className="btn btn-primary btn-compact"
                          data-testid="permission-once"
                          disabled={busyAction === "agent-permission"}
                          onClick={() => onRespondPermission("once")}
                        >
                          允许这一步
                        </button>
                        <button
                          type="button"
                          className="btn btn-compact"
                          data-testid="permission-always"
                          disabled={busyAction === "agent-permission"}
                          onClick={() => onRespondPermission("always")}
                        >
                          本会话总是允许
                        </button>
                        <button
                          type="button"
                          className="btn btn-compact"
                          data-testid="permission-reject"
                          disabled={busyAction === "agent-permission"}
                          onClick={() => onRespondPermission("reject")}
                        >
                          拒绝
                        </button>
                      </div>
                    )}
                  </article>
                );
              })
            )}
          </div>

          <form className="form-stack" onSubmit={handleChiefSubmit} data-testid="chief-composer-form">
            <ContextDropzone
              files={contextFiles}
              onFilesChange={setContextFiles}
              onNotify={onNotify}
              compact
            />
            <div className="field-group">
              <label htmlFor="chief-agent-input" className="visually-hidden">
                向微信主分身吩咐任务或设定提醒
              </label>
              <textarea
                id="chief-agent-input"
                className="textarea-input"
                placeholder="直接吩咐主分身（例如：今天谁找我最急、听一下刚收到的语音、明天下午3点提醒我看房）… ⌘⏎ 发送"
                value={agentDraft}
                onChange={(e) => onAgentDraftChange(e.target.value)}
                onKeyDown={(e: KeyboardEvent<HTMLTextAreaElement>) => {
                  if (e.key === "Enter" && (e.metaKey || e.ctrlKey) && !e.nativeEvent.isComposing) {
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
                  busyAction === "create-reminder" ||
                  !agentDraft.trim() ||
                  isRunning
                }
              >
                {isReminderDraft ? <IconBell size={16} /> : <IconSendExternal size={16} />}
                <span>
                  {isRunning
                    ? "主分身执行中"
                    : isReminderDraft
                      ? "设定个人提醒"
                      : "发给主分身"}
                </span>
              </button>
              <button
                type="button"
                className="btn btn-compact"
                disabled={busyAction === "scan-all"}
                onClick={onScanAll}
              >
                <IconRefresh size={16} />
                <span>{busyAction === "scan-all" ? "巡检中" : "立即巡检"}</span>
              </button>
              <span className="muted-copy">
                {activeChatId === chiefChatId ? "全局跨微信上下文在线" : "当前专项对话"}
              </span>
            </div>
          </form>

          {personalBrief && (
            <StructuredBriefCard
              brief={personalBrief}
              busyAction={busyAction}
              onCopy={(text) => onStageHandoff("copy_reply", text, undefined, false)}
              onPush={onPushBrief}
            />
          )}

          <details className="entry-details" data-testid="agent-persona-panel">
            <summary className="entry-summary">
              <div className="skill-chip-strip">
                <span className="field-label">
                  分身人设与技能（{agentSkills.length} 项本机技能）
                </span>
              </div>
            </summary>
            <form className="form-stack entry-body" onSubmit={onSavePersona}>
              <div className="inline-form-grid">
                <div className="field-group">
                  <label htmlFor="chief-persona-owner" className="field-label">
                    主理人称呼
                  </label>
                  <input
                    id="chief-persona-owner"
                    type="text"
                    className="text-input"
                    value={agentPersona.owner_name}
                    onChange={(e) =>
                      onAgentPersonaChange({ ...agentPersona, owner_name: e.target.value })
                    }
                  />
                </div>
                <div className="field-group">
                  <label htmlFor="chief-persona-role" className="field-label">
                    身份角色
                  </label>
                  <input
                    id="chief-persona-role"
                    type="text"
                    className="text-input"
                    value={agentPersona.role_title}
                    onChange={(e) =>
                      onAgentPersonaChange({ ...agentPersona, role_title: e.target.value })
                    }
                  />
                </div>
              </div>
              <div className="field-group">
                <label htmlFor="chief-persona-style" className="field-label">
                  微信回复语气偏好
                </label>
                <input
                  id="chief-persona-style"
                  type="text"
                  className="text-input"
                  value={agentPersona.reply_style}
                  onChange={(e) =>
                    onAgentPersonaChange({ ...agentPersona, reply_style: e.target.value })
                  }
                />
              </div>
              <div className="field-group">
                <label htmlFor="chief-persona-redlines" className="field-label">
                  不可越界红线（必停在人工确认步）
                </label>
                <input
                  id="chief-persona-redlines"
                  type="text"
                  className="text-input"
                  value={agentPersona.taboo_redlines}
                  onChange={(e) =>
                    onAgentPersonaChange({ ...agentPersona, taboo_redlines: e.target.value })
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
        </section>
      </div>

      {/* Secondary Column: Compact Focus Strip + Live WeChat Reminders + Today's 3-7 True Decisions */}
      <div className="chief-focus-column">
        <section className="surface-card chief-focus-strip" data-testid="chief-focus-strip" aria-label="此刻先看">
          <div className="chief-focus-head">
            <span className="field-label">{focusSummary.greeting} · 此刻先看</span>
            <span className="muted-copy chief-focus-summary">{focusSummary.summaryLine}</span>
          </div>
          {focusSummary.items.length > 0 && (
            <div className="chief-focus-list">
              {focusSummary.items.map((item) => (
                <button
                  key={`focus-${item.id}`}
                  type="button"
                  className="chief-focus-item"
                  onClick={() => onSelectFocusedIdx(item.focusIdx)}
                >
                  <span className="chief-focus-item-main">
                    <span className="tag-badge">{item.badgeText}</span>
                    <span className="chief-focus-title">{item.title}</span>
                  </span>
                  <span
                    className={`mono chief-focus-age ${item.stalled ? "chief-focus-age-stalled" : ""}`}
                  >
                    {item.ageLabel}
                  </span>
                </button>
              ))}
            </div>
          )}
        </section>
        <WeChatRemindersStrip
          items={liveWeChatReminders}
          highlightedItemId={highlightedReminderId}
          busyAction={busyAction}
          onFilterAllReminders={handleFilterAllReminders}
          onStageHandoff={onStageHandoff}
          onActProactive={onActProactive}
          onJumpToSession={onJumpToSession}
        />
        <AgentInboxView
          embeddedInChief
          shellMode={shellMode}
          decisionItems={focusItems}
          backlogItems={backlogItems}
          focusedIdx={focusedIdx}
          onSelectFocusedIdx={onSelectFocusedIdx}
          filter={decisionFilter}
          onFilterChange={onFilterChange}
          quickCommand={quickCommand}
          onQuickCommandChange={onQuickCommandChange}
          onQuickCommandSubmit={onQuickCommandSubmit}
          agentPersona={agentPersona}
          onAgentPersonaChange={onAgentPersonaChange}
          onSavePersona={onSavePersona}
          personalBrief={null}
          onGenerateBrief={onGenerateBrief}
          onPushBrief={onPushBrief}
          agentSkills={agentSkills}
          agentExecutors={agentExecutors}
          agentChoice={agentChoice}
          onAgentChoiceChange={onAgentChoiceChange}
          taskDeliverables={taskDeliverables}
          subscriptions={subscriptions}
          subName={subName}
          subQuery={subQuery}
          subExclude={subExclude}
          onSubNameChange={onSubNameChange}
          onSubQueryChange={onSubQueryChange}
          onSubExcludeChange={onSubExcludeChange}
          onAddSubscription={onAddSubscription}
          onToggleSubscription={onToggleSubscription}
          onDeleteSubscription={onDeleteSubscription}
          busyAction={busyAction}
          onScanAll={onScanAll}
          onRefreshTasks={onRefreshTasks}
          onPruneTasks={onPruneTasks}
          onApproveTask={onApproveTask}
          onCompleteTask={onCompleteTask}
          onDismissTask={onDismissTask}
          onLoadTaskDeliverables={onLoadTaskDeliverables}
          onStageHandoff={onStageHandoff}
          onActProactive={onActProactive}
          onMuteSession={onMuteSession}
          onStageMaterial={onStageMaterial}
          onJumpToSession={onJumpToSession}
          onRehearseHardwarePod={onRehearseHardwarePod}
          onBringToChief={handleBringToChief}
          onSanitizeWorkspace={onSanitizeWorkspace}
          sessions={sessions}
          onToggleSessionPause={onToggleSessionPause}
          onGenerateFollowupDraft={onGenerateFollowupDraft}
        />
      </div>
    </section>
  );
});
