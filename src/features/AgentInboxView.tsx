import { memo, useMemo, useRef, useState, type FormEvent, type ReactElement } from "react";
import { IconBell, IconChevronDown, IconCopy, IconRefresh, IconSendExternal } from "../components/Icons";
import { isVirtualSessionId, type DecisionFilter, type UnifiedDecisionItem } from "../lib/decisionStream";
import { formatDateTimeShort, humanizeProactiveDisplay, type ShellMode } from "../lib/formatters";
import { ActionOverflowMenu, StructuredBriefCard, type OverflowMenuItem } from "../ui/Primitives";
import { isTimestampOnDate, LiveMetricNumber, TimelineDateFilter } from "../ui/primitives/index";
import { DecisionLedgerTable } from "./DecisionLedgerTable";
import { DecisionReplyEditor } from "./DecisionReplyEditor";
import type {
  AgentDeliverables,
  AgentExecutor,
  AgentSkillSummary,
  AgentTask,
  ChatSession,
  MaterialAsset,
  MemorySheetTarget,
  PersonalAgentPersona,
  PersonalBriefReport,
  SessionDraftStateEntry,
  WatchSubscription,
} from "../types";

const FILTER_TABS: ReadonlyArray<readonly [DecisionFilter, string]> = [
  ["all", "全部"],
  ["actionable", "待拍板"],
  ["customer_delivery", "客户接单"],
  ["prospect_followup", "商机跟进"],
  ["network_nurture", "好友人脉"],
  ["community_radar", "机会雷达"],
  ["family_inner", "家人私密"],
  ["reminders", "定时提醒"],
];

export interface AgentInboxViewProps {
  embeddedInChief?: boolean;
  shellMode: ShellMode;
  decisionItems: UnifiedDecisionItem[];
  backlogItems?: UnifiedDecisionItem[];
  focusedIdx: number;
  onSelectFocusedIdx: (idx: number) => void;
  filter: DecisionFilter;
  onFilterChange: (next: DecisionFilter) => void;
  quickCommand: string;
  onQuickCommandChange: (val: string) => void;
  onQuickCommandSubmit: (e: FormEvent<HTMLFormElement>) => void;
  agentPersona?: PersonalAgentPersona;
  onAgentPersonaChange?: (next: PersonalAgentPersona) => void;
  onSavePersona?: (e: FormEvent<HTMLFormElement>) => void;
  personalBrief: PersonalBriefReport | null;
  onGenerateBrief: () => void;
  onPushBrief: (target: "feishu" | "wecom" | "dingtalk") => void;
  agentSkills?: AgentSkillSummary[];
  agentExecutors: AgentExecutor[];
  agentChoice: string;
  onAgentChoiceChange: (id: string) => void;
  taskDeliverables: Record<string, AgentDeliverables>;
  subscriptions: WatchSubscription[];
  subName: string;
  subQuery: string;
  subExclude: string;
  onSubNameChange: (val: string) => void;
  onSubQueryChange: (val: string) => void;
  onSubExcludeChange: (val: string) => void;
  onAddSubscription: (e: FormEvent<HTMLFormElement>) => void;
  onToggleSubscription: (sub: WatchSubscription) => void;
  onDeleteSubscription: (subId: string) => void;
  busyAction: string | null;
  onScanAll: () => void;
  onRefreshTasks: () => void;
  onPruneTasks: () => void;
  onApproveTask: (taskId: string) => void;
  onCompleteTask: (taskId: string) => void;
  onDismissTask: (taskId: string) => void;
  onLoadTaskDeliverables: (taskId: string) => void;
  onStageHandoff: (mode: "copy_reply" | "clipboard_file" | "reveal_finder" | "activate_wechat" | "bundle_handoff", text?: string, filePath?: string, activateWechat?: boolean) => void;
  onActProactive: (itemId: string, action: "done" | "dismiss" | "snooze", snoozePreset?: string) => void;
  onMuteSession: (sessionId: string) => void;
  onStageMaterial: (asset: MaterialAsset, mode: "copy_text" | "clipboard_file" | "reveal_finder") => void;
  onJumpToSession: (sessionId: string) => void;
  onRehearseHardwarePod?: (sessionId: string, replyText?: string, filePath?: string) => void;
  onBringToChief?: (item: UnifiedDecisionItem) => void;
  onSanitizeWorkspace?: () => void;
  sessions?: ChatSession[];
  sessionDrafts?: Record<string, SessionDraftStateEntry>;
  onSaveSessionDraft?: (sessionId: string, text: string, sourceKind?: string) => void;
  onClearSessionDraft?: (sessionId: string) => void;
  onGenerateFollowupPreview?: (sessionId: string, sessionTitle?: string) => Promise<{ draft: string; sources: string[] } | null>;
  onOpenMemorySheet?: (target: MemorySheetTarget) => void;
  onToggleSessionPause?: (sessionId: string, currentlyPaused: boolean) => void;
  onGenerateFollowupDraft?: (sessionId: string, sessionTitle?: string) => void;
}

export const AgentInboxView = memo(function AgentInboxView(props: AgentInboxViewProps): ReactElement {
  const {
    embeddedInChief = false, shellMode, decisionItems, backlogItems = [], focusedIdx,
    filter, quickCommand, personalBrief, agentExecutors, agentChoice, taskDeliverables,
    subscriptions, subName, subQuery, subExclude, busyAction, sessions = [], sessionDrafts = {},
  } = props;
  const [viewMode, setViewMode] = useState<"cards" | "table">("cards");
  const [selectedDate, setSelectedDate] = useState<Date | undefined>(undefined);
  const editedRepliesRef = useRef<Record<string, string>>({});

  const visibleItems = useMemo(
    () => (selectedDate ? decisionItems.filter((item) => isTimestampOnDate(item.timestamp, selectedDate)) : decisionItems),
    [decisionItems, selectedDate],
  );
  const nowSec = Math.floor(Date.now() / 1000);
  const pausedSessionMap = new Map(sessions.map((sess) => [sess.session_id, (sess.agent_paused_until ?? 0) > nowSec]));
  const isReminderLike = /^(?:提醒|明早|明天|今天|今晚|下午|上午|半小时后|\d+分钟后|\d+小时后)/.test(quickCommand.trim());

  const renderDecisionCard = (item: UnifiedDecisionItem, idx: number) => {
    const isFocused = idx === focusedIdx;
    const task: AgentTask | undefined = item.task;
    const primaryFile = task ? (taskDeliverables[task.task_id]?.artifact_paths ?? [])[0] : undefined;
    const isRealSession = !isVirtualSessionId(item.sessionId);
    const isSessionPaused = isRealSession && Boolean(pausedSessionMap.get(item.sessionId));
    const savedDraft = isRealSession ? sessionDrafts[item.sessionId] : undefined;
    const effectiveReply = editedRepliesRef.current[item.id] ?? savedDraft?.text ?? item.suggestedReply ?? "";
    const showReplyEditor = Boolean(item.suggestedReply || savedDraft?.text);

    const overflowItems: OverflowMenuItem[] = [];
    if (isRealSession && props.onOpenMemorySheet) {
      overflowItems.push({
        id: `${item.id}-open-sheet`,
        label: "查看对方 360° 档案",
        onSelect: () => props.onOpenMemorySheet?.({ sessionId: item.sessionId, title: item.sessionTitle }),
      });
    }
    if (props.onBringToChief) {
      overflowItems.push({ id: `${item.id}-bring-chief`, label: "带入主分身继续深办", onSelect: () => props.onBringToChief?.(item) });
    }
    if (showReplyEditor) {
      overflowItems.push({
        id: `${item.id}-copy-only`,
        label: "仅复制回复文字",
        onSelect: () => props.onStageHandoff("copy_reply", editedRepliesRef.current[item.id] ?? savedDraft?.text ?? item.suggestedReply ?? "", undefined, false),
      });
    }
    if (isRealSession && (props.onGenerateFollowupPreview || props.onGenerateFollowupDraft)) {
      overflowItems.push({
        id: `${item.id}-followup-draft`,
        label: showReplyEditor ? "按我口吻重写一句" : "生成人话跟进回复",
        onSelect: () => {
          if (props.onGenerateFollowupPreview) void props.onGenerateFollowupPreview(item.sessionId, item.sessionTitle);
          else props.onGenerateFollowupDraft?.(item.sessionId, item.sessionTitle);
        },
      });
    }
    if (isRealSession && props.onToggleSessionPause) {
      overflowItems.push({
        id: `${item.id}-pause-toggle`,
        label: isSessionPaused ? "恢复自动跟进" : "暂停自动跟进",
        onSelect: () => props.onToggleSessionPause?.(item.sessionId, isSessionPaused),
      });
    }
    if (task) {
      if (task.status === "needs_confirmation" || task.status === "done") {
        overflowItems.push(
          { id: `${item.id}-deliverables`, label: "查找本机产出文件", onSelect: () => props.onLoadTaskDeliverables(task.task_id) },
          { id: `${item.id}-rerun`, label: "重新帮我处理一次", disabled: busyAction === `agent-approve-${task.task_id}`, onSelect: () => props.onApproveTask(task.task_id) },
        );
      }
      if (primaryFile) {
        overflowItems.push({ id: `${item.id}-reveal`, label: "在访达中打开产出文件", onSelect: () => props.onStageHandoff("reveal_finder", undefined, primaryFile, false) });
      }
      if (task.status !== "running") {
        overflowItems.push({ id: `${item.id}-dismiss`, label: "移出待办列表", onSelect: () => props.onDismissTask(task.task_id) });
      }
    } else if (item.proactive) {
      const pid = item.proactive.item_id;
      const isCompanyRun = item.proactive.dedup_key.startsWith("company-run:") || item.proactive.dedup_key.startsWith("cloud-approval:") || item.proactive.dedup_key.startsWith("decision-ledger:");
      overflowItems.push(
        { id: `${item.id}-snooze-30m`, label: "延后 30 分钟提醒", onSelect: () => props.onActProactive(pid, "snooze", "30m") },
        { id: `${item.id}-snooze-am`, label: "明早 9 点再提醒", onSelect: () => props.onActProactive(pid, "snooze", "tomorrow_morning") },
      );
      if (!isCompanyRun && isRealSession) {
        overflowItems.push(
          { id: `${item.id}-jump`, label: "查看微信原对话", onSelect: () => props.onJumpToSession(item.sessionId) },
          { id: `${item.id}-mute`, label: "不再提醒此聊天", onSelect: () => props.onMuteSession(item.sessionId) },
        );
      }
      overflowItems.push({ id: `${item.id}-dismiss`, label: "移出待办列表", onSelect: () => props.onActProactive(pid, "dismiss") });
    }

    const tierClass = item.tier === "family" ? "pulse-card-family" : item.tier === "ready" || item.tier === "urgent" ? "pulse-card-urgent" : "";
    const primaryAction =
      task && task.status === "proposed"
        ? { label: busyAction === `agent-approve-${task.task_id}` ? "启动中" : "交给分身去办", disabled: busyAction === `agent-approve-${task.task_id}`, withCopyIcon: false, onClick: () => props.onApproveTask(task.task_id) }
        : showReplyEditor
          ? {
              label: primaryFile ? "组合回传微信" : "复制并切回微信",
              disabled: false,
              withCopyIcon: true,
              onClick: () => props.onStageHandoff(primaryFile ? "bundle_handoff" : "copy_reply", editedRepliesRef.current[item.id] ?? savedDraft?.text ?? item.suggestedReply ?? "", primaryFile, true),
            }
          : task
            ? { label: task.status === "running" ? "本机处理中…" : "标记已办妥", disabled: busyAction === `agent-complete-${task.task_id}` || task.status === "running", withCopyIcon: false, onClick: () => props.onCompleteTask(task.task_id) }
            : { label: "标记已办妥", disabled: busyAction === `act-${item.proactive?.item_id}`, withCopyIcon: false, onClick: () => item.proactive && props.onActProactive(item.proactive.item_id, "done") };

    const secondaryAction =
      task && task.status === "proposed"
        ? { label: "移出待办", disabled: busyAction === `agent-dismiss-${task.task_id}`, onClick: () => props.onDismissTask(task.task_id) }
        : showReplyEditor
          ? {
              label: "已办妥",
              disabled: task ? busyAction === `agent-complete-${task.task_id}` : busyAction === `act-${item.proactive?.item_id}`,
              onClick: () => (task ? props.onCompleteTask(task.task_id) : item.proactive && props.onActProactive(item.proactive.item_id, "done")),
            }
          : null;

    return (
      <article
        key={item.id}
        data-decision-id={item.id}
        className={`decision-card ${tierClass} ${isFocused ? "is-kb-focused" : ""}`}
        data-testid={item.sourceKind === "agent_task" ? "decision-task-card" : "proactive-card"}
        onClick={() => props.onSelectFocusedIdx(idx)}
      >
        <div className="card-header">
          <div className="meta-row">
            <span className={`tag-badge ${item.tier === "ready" ? "tag-accent" : item.tier === "urgent" ? "tag-urgent" : item.tier === "family" ? "tag-warning" : ""}`}>
              {item.badgeText}
            </span>
            {isRealSession && props.onOpenMemorySheet ? (
              <button
                type="button"
                className="link-inline-btn"
                aria-label={`查看 ${item.sessionTitle} 的 360 档案`}
                onClick={(ev) => {
                  ev.stopPropagation();
                  props.onOpenMemorySheet?.({ sessionId: item.sessionId, title: item.sessionTitle });
                }}
              >
                {item.sessionTitle}
              </button>
            ) : (
              <span className="field-label">{item.sessionTitle}</span>
            )}
            {isSessionPaused && <span className="tag-badge">已暂停跟进</span>}
            {shellMode === "studio" && <span className="tag-badge">{item.circleBadge}</span>}
          </div>
          <span className="mono muted-copy">{formatDateTimeShort(item.timestamp)}</span>
        </div>

        <h3 className="card-title">{humanizeProactiveDisplay(item.title)}</h3>
        {item.contextLine && <p className="muted-copy">{humanizeProactiveDisplay(item.contextLine)}</p>}
        {item.agentSummary && <p className="body-copy msg-prewrap">{humanizeProactiveDisplay(item.agentSummary)}</p>}

        {item.matchedMaterials.length > 0 && (
          <div className="material-chip-list">
            {item.matchedMaterials.slice(0, 2).map((mat) => (
              <div key={`${item.id}-${mat.asset_id}`} className="material-chip">
                <span className="field-label">{mat.title}</span>
                <button type="button" className="btn btn-compact" onClick={() => props.onStageMaterial(mat, mat.kind === "file" ? "clipboard_file" : "copy_text")}>
                  {mat.kind === "file" ? "装填文件" : "复制资料"}
                </button>
              </div>
            ))}
          </div>
        )}

        {showReplyEditor && (
          <DecisionReplyEditor
            sessionId={item.sessionId}
            sessionTitle={item.sessionTitle}
            initialReply={item.suggestedReply ?? effectiveReply}
            savedDraft={savedDraft}
            isVirtualSession={!isRealSession}
            busyAction={busyAction}
            onDraftValueChange={(nextText) => {
              editedRepliesRef.current[item.id] = nextText;
            }}
            onPersistDraft={props.onSaveSessionDraft}
            onClearDraft={props.onClearSessionDraft}
            onRegenerateDraft={props.onGenerateFollowupPreview}
          />
        )}

        <div className="decision-card-actions">
          <button type="button" className="btn btn-primary btn-compact" disabled={primaryAction.disabled} onClick={primaryAction.onClick}>
            {primaryAction.withCopyIcon && <IconCopy size={16} />}
            <span>{primaryAction.label}</span>
          </button>
          {secondaryAction && (
            <button type="button" className="btn btn-compact" disabled={secondaryAction.disabled} onClick={secondaryAction.onClick}>
              {secondaryAction.label}
            </button>
          )}
          <ActionOverflowMenu label="更多处理方式" items={overflowItems} />
        </div>
      </article>
    );
  };

  return (
    <>
      {!embeddedInChief && (
        <section className="surface-card" data-testid="agent-quick-command">
          <div className="card-header">
            <h2 className="card-title">吩咐你的微信分身</h2>
            <button type="button" className="btn btn-compact" data-testid="generate-personal-brief-btn" disabled={busyAction === "personal-brief"} onClick={props.onGenerateBrief}>
              <IconRefresh size={16} />
              <span>{busyAction === "personal-brief" ? "生成中" : "今日分身简报"}</span>
            </button>
          </div>
          <form className="search-bar" onSubmit={props.onQuickCommandSubmit}>
            <div className="search-input-wrap">
              <label htmlFor="quick-agent-cmd" className="visually-hidden">向分身交代任务或设定定时提醒</label>
              <input id="quick-agent-cmd" type="text" className="text-input" placeholder="核对合同、拟定客户回复，或输入「明天下午3点提醒回电」…" value={quickCommand} onChange={(e) => props.onQuickCommandChange(e.target.value)} />
            </div>
            <button type="submit" className="btn btn-primary" disabled={busyAction === "quick-command" || busyAction === "create-reminder" || !quickCommand.trim()}>
              {isReminderLike ? <IconBell size={16} /> : <IconSendExternal size={16} />}
              <span>{isReminderLike ? "设定提醒" : "交给分身"}</span>
            </button>
          </form>
          {personalBrief && (
            <StructuredBriefCard brief={personalBrief} busyAction={busyAction} onCopy={(text) => props.onStageHandoff("copy_reply", text, undefined, false)} onPush={props.onPushBrief} />
          )}
        </section>
      )}

      <section className="surface-card" data-testid="unified-decision-stream">
        <div className="card-header">
          <div className="topbar-row">
            <h2 className="card-title">{embeddedInChief ? "今日仅需你拍板" : "待你拍板"}</h2>
            <span className="count-pill"><LiveMetricNumber value={visibleItems.length} /></span>
          </div>
          <div className="topbar-row">
            <TimelineDateFilter selectedDate={selectedDate} onSelectDate={setSelectedDate} />
            <div className="ws-view-toggle" role="group" aria-label="切换拍板展示">
              <button type="button" className="pill-filter-btn" aria-pressed={viewMode === "cards"} onClick={() => setViewMode("cards")}>卡片</button>
              <button type="button" className="pill-filter-btn" aria-pressed={viewMode === "table"} data-testid="decision-view-table-btn" onClick={() => setViewMode("table")}>表格</button>
            </div>
            {!embeddedInChief && (
              <div className="select-wrap">
                <label htmlFor="agent-executor-choice" className="visually-hidden">选择本机助手</label>
                <select id="agent-executor-choice" className="select-control" value={agentChoice} onChange={(e) => props.onAgentChoiceChange(e.target.value)}>
                  {agentExecutors.map((executor) => (
                    <option key={executor.id} value={executor.id} disabled={!executor.available}>{executor.label}{executor.available ? "" : "（未安装）"}</option>
                  ))}
                </select>
                <IconChevronDown size={16} className="select-chevron" />
              </div>
            )}
            <button type="button" className="btn btn-compact" disabled={busyAction === "scan-all"} onClick={props.onScanAll}>
              <IconRefresh size={16} />
              <span>{busyAction === "scan-all" ? "巡检中" : "巡检"}</span>
            </button>
            <ActionOverflowMenu
              label="拍板流维护动作"
              items={[
                ...(props.onSanitizeWorkspace ? [{ id: "stream-sanitize", label: "清理群聊打扰与重复记录", disabled: busyAction === "sanitize-pa", onSelect: props.onSanitizeWorkspace }] : []),
                { id: "stream-refresh", label: "刷新办理进度", onSelect: props.onRefreshTasks },
                { id: "stream-prune", label: "清理过期建议", disabled: busyAction === "agent-prune", onSelect: props.onPruneTasks },
              ]}
            />
          </div>
        </div>

        <div className="pill-filter-bar" role="group" aria-label="按关注范围筛选待拍板事项">
          {FILTER_TABS.map(([key, label]) => (
            <button key={key} type="button" className="pill-filter-btn" aria-pressed={filter === key} onClick={() => props.onFilterChange(key)}>
              {label}
            </button>
          ))}
        </div>

        {viewMode === "table" ? (
          <DecisionLedgerTable items={visibleItems} onSelectItem={props.onSelectFocusedIdx} onRefresh={props.onScanAll} />
        ) : visibleItems.length === 0 ? (
          selectedDate || filter !== "all" ? (
            <div className="empty-state" data-testid="decision-filtered-empty">
              <p className="body-copy">{selectedDate ? "所选日期暂无待处理事项。" : "当前筛选条件下暂无待处理事项。"}</p>
              <button type="button" className="btn btn-compact" onClick={() => { setSelectedDate(undefined); props.onFilterChange("all"); }}>清除筛选条件</button>
            </div>
          ) : (
            <div className="empty-state" data-testid="decision-all-clear">
              <p className="body-copy">今天重要微信事项都已处理完。分身会在后台自动留意新消息，也可点下方立即巡检。</p>
              <button type="button" className="btn btn-primary btn-compact" disabled={busyAction === "scan-all"} onClick={props.onScanAll}>
                {busyAction === "scan-all" ? "巡检中" : "立即巡检新消息"}
              </button>
            </div>
          )
        ) : (
          <div className="decision-stream-list">{visibleItems.map((item, idx) => renderDecisionCard(item, idx))}</div>
        )}

        {backlogItems.length > 0 && (
          <details className="entry-details backlog-fold" data-testid="decision-backlog-fold">
            <summary className="entry-summary"><span className="field-label">其余 {backlogItems.length} 项低优动态（已静默收纳）</span></summary>
            <div className="entry-body decision-stream-list">
              {backlogItems.slice(0, 12).map((item, idx) => renderDecisionCard(item, decisionItems.length + idx))}
            </div>
          </details>
        )}

        <details className="entry-details" data-testid="subscriptions-panel">
          <summary className="entry-summary">
            <div className="card-header">
              <span className="field-label">合作机会关注词</span>
              <span className="mono muted-copy">{subscriptions.length} 条规则</span>
            </div>
          </summary>
          <div className="entry-body">
            <form className="form-stack" onSubmit={props.onAddSubscription}>
              <div className="inline-form-grid">
                <div className="field-group">
                  <label htmlFor="sub-name-input" className="field-label">关注主题名称</label>
                  <input id="sub-name-input" type="text" required className="text-input" placeholder="例如：合作询价与供应商推荐" value={subName} onChange={(e) => props.onSubNameChange(e.target.value)} />
                </div>
                <div className="field-group">
                  <label htmlFor="sub-query-input" className="field-label">想关注的关键词</label>
                  <input id="sub-query-input" type="text" required className="text-input" placeholder="例如：求推荐 找团队 合作 询价 供应商" value={subQuery} onChange={(e) => props.onSubQueryChange(e.target.value)} />
                </div>
              </div>
              <div className="search-bar">
                <div className="search-input-wrap">
                  <label htmlFor="sub-excl-input" className="visually-hidden">不看的广告或闲聊词（选填）</label>
                  <input id="sub-excl-input" type="text" className="text-input" placeholder="可选屏蔽词：拼团 砍价 闲聊广告" value={subExclude} onChange={(e) => props.onSubExcludeChange(e.target.value)} />
                </div>
                <button type="submit" className="btn btn-primary btn-compact" disabled={busyAction === "add-sub"}>
                  {busyAction === "add-sub" ? "保存中" : "添加关注"}
                </button>
              </div>
            </form>
            {subscriptions.map((sub) => (
              <div key={sub.sub_id} className="msg-item">
                <div className="card-header">
                  <span className="field-label">{sub.name}</span>
                  <div className="topbar-row">
                    <span className="mono tag-badge">命中 {sub.hit_count} 次</span>
                    <ActionOverflowMenu
                      label={`管理关注 ${sub.name}`}
                      items={[
                        { id: `sub-toggle-${sub.sub_id}`, label: sub.enabled ? "暂停此关注" : "重新开启", onSelect: () => props.onToggleSubscription(sub) },
                        { id: `sub-del-${sub.sub_id}`, label: "删除关注", danger: true, onSelect: () => props.onDeleteSubscription(sub.sub_id) },
                      ]}
                    />
                  </div>
                </div>
                <p className="muted-copy">{sub.intent_query}</p>
              </div>
            ))}
          </div>
        </details>
      </section>
    </>
  );
});
