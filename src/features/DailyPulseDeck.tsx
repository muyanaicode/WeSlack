import { memo, useMemo, useState, type ReactElement } from "react";
import { IconCheck, IconCopy, IconRefresh, IconSendExternal } from "../components/Icons";
import { isVirtualSessionId, type UnifiedDecisionItem } from "../lib/decisionStream";
import { formatClock, type ShellMode } from "../lib/formatters";
import { DecisionReplyEditor } from "./DecisionReplyEditor";
import { DualStrategyReplyDeck } from "./DualStrategyReplyDeck";
import type {
  DailyPulseCard,
  DailyPulseReport,
  DualStrategyReplyBundle,
  MemorySheetTarget,
  SessionDraftStateEntry,
} from "../types";

const MAX_PULSE_CARDS = 5;

export interface DailyPulseDeckProps {
  shellMode: ShellMode;
  dailyPulse: DailyPulseReport | null;
  fallbackFocusItems: UnifiedDecisionItem[];
  sessionDrafts?: Record<string, SessionDraftStateEntry>;
  busyAction: string | null;
  onStageHandoff: (mode: "copy_reply" | "clipboard_file" | "reveal_finder" | "activate_wechat" | "bundle_handoff", text?: string, filePath?: string, activateWechat?: boolean) => void;
  onCompletePulseCard?: (card: DailyPulseCard) => void;
  onDismissPulseCardWithLearn?: (card: DailyPulseCard) => void;
  onApproveTask?: (taskId: string) => void;
  onActProactive?: (itemId: string, action: "done" | "dismiss" | "snooze", snoozePreset?: string) => void;
  onSaveSessionDraft?: (sessionId: string, text: string, sourceKind?: string) => void;
  onClearSessionDraft?: (sessionId: string) => void;
  onGenerateFollowupPreview?: (
    sessionId: string,
    sessionTitle?: string,
  ) => Promise<{ draft: string; sources: string[]; bundle?: DualStrategyReplyBundle | null } | null>;
  onOpenMemorySheet?: (target: MemorySheetTarget) => void;
  onJumpToSession?: (sessionId: string) => void;
  onRefreshDailyPulse?: () => void;
}

function isCompanyDecision(item: UnifiedDecisionItem): boolean {
  const k = item.proactive?.dedup_key ?? "";
  return k.startsWith("company-run:") || k.startsWith("cloud-approval:") || k.startsWith("decision-ledger:");
}

function toFallbackCard(item: UnifiedDecisionItem): DailyPulseCard {
  return {
    card_id: item.id,
    source_kind: item.sourceKind,
    source_id: item.proactive?.item_id ?? item.task?.task_id ?? item.id,
    priority: item.proactive?.priority ?? (item.tier === "urgent" ? "p0_urgent" : "p1_important"),
    badge: item.badgeText,
    session_id: item.sessionId,
    session_title: item.sessionTitle,
    contact_name: item.sessionTitle,
    verdict: item.title,
    evidence_excerpt: item.contextLine || item.agentSummary || "",
    suggested_reply: item.suggestedReply,
    action_kind: item.task?.status === "proposed" ? "approve_task" : item.suggestedReply ? "copy_reply" : "complete",
    timestamp: item.timestamp,
    circle: item.circle,
    task_id: item.task?.task_id ?? null,
    proactive_item_id: item.proactive?.item_id ?? null,
  };
}

function formatQuietTime(ts?: number): string {
  if (!ts) return "刚刚静默巡检";
  const ageSec = Math.max(0, Math.floor(Date.now() / 1000) - ts);
  if (ageSec < 120) return "刚刚静默巡检";
  if (ageSec < 3600) return `${Math.floor(ageSec / 60)} 分钟前静默巡检`;
  return `${formatClock(ts)} 静默巡检`;
}

export const DailyPulseDeck = memo(function DailyPulseDeck(props: DailyPulseDeckProps): ReactElement {
  const { shellMode, dailyPulse, fallbackFocusItems, sessionDrafts = {}, busyAction } = props;
  const [collapsed, setCollapsed] = useState(false);
  const [editingCardId, setEditingCardId] = useState<string | null>(null);
  const [replyOverrides, setReplyOverrides] = useState<Record<string, string>>({});

  const fallbackCompanyItems = useMemo(() => fallbackFocusItems.filter(isCompanyDecision), [fallbackFocusItems]);
  const cards = useMemo<DailyPulseCard[]>(() => {
    if (dailyPulse) return dailyPulse.cards.slice(0, MAX_PULSE_CARDS);
    return fallbackFocusItems.filter((item) => !isCompanyDecision(item)).slice(0, MAX_PULSE_CARDS).map(toFallbackCard);
  }, [dailyPulse, fallbackFocusItems]);

  const companyPendingCount = dailyPulse ? dailyPulse.company_pending_count : fallbackCompanyItems.length;
  const zeroStateMsg = dailyPulse?.zero_state_message || "今日重要事已清空 · 我继续替你静默盯着微信";
  const quietCheckLabel = formatQuietTime(dailyPulse?.last_heartbeat_ts);
  const filteredNoise = dailyPulse?.total_filtered_noise ?? 0;

  return (
    <section className="pulse-deck" data-testid="daily-pulse-deck" aria-label="今日精选待拍板">
      {cards.length === 0 ? (
        <div className="pulse-zero-state" data-testid="pulse-zero-state">
          <div className="topbar-row">
            <span className="status-dot" aria-hidden="true" />
            <h2 className="body-copy">{zeroStateMsg}</h2>
          </div>
          <div className="topbar-row">
            <span className="muted-copy">{quietCheckLabel}</span>
            {props.onRefreshDailyPulse && (
              <button type="button" className="btn btn-compact" disabled={busyAction === "daily-pulse"} aria-label="刷新今日精选事项" onClick={props.onRefreshDailyPulse}>
                <IconRefresh size={16} />
                <span>{busyAction === "daily-pulse" ? "刷新中" : "刷新"}</span>
              </button>
            )}
          </div>
        </div>
      ) : (
        <>
          <div className="card-header">
            <div className="topbar-row">
              <h2 className="card-title">今日精选（{cards.length}）</h2>
              {filteredNoise > 0 && <span className="tag-badge">已挡掉 {filteredNoise} 条杂音</span>}
            </div>
            <div className="topbar-row">
              {shellMode === "sidecar" && (
                <button type="button" className="btn btn-compact" aria-expanded={!collapsed} onClick={() => setCollapsed((v) => !v)}>
                  {collapsed ? `展开 ${cards.length} 件` : "先收起"}
                </button>
              )}
              {props.onRefreshDailyPulse && (
                <button type="button" className="btn btn-compact" disabled={busyAction === "daily-pulse"} aria-label="刷新今日精选事项" onClick={props.onRefreshDailyPulse}>
                  <IconRefresh size={16} />
                </button>
              )}
            </div>
          </div>

          {!collapsed && (
            <div className="pulse-card-list" role="list">
              {cards.map((card) => {
                const virtualSess = isVirtualSessionId(card.session_id);
                const savedDraft = card.session_id ? sessionDrafts[card.session_id] : undefined;
                const activeBundle = card.dual_reply_bundle ?? savedDraft?.bundle ?? null;
                const currentReply = (replyOverrides[card.card_id] ?? savedDraft?.text ?? card.suggested_reply ?? "").trim();
                const isEditing = editingCardId === card.card_id;
                const canApprove = card.action_kind === "approve_task" && Boolean(card.task_id);
                const label = card.session_title || card.contact_name || "微信聊天";
                const showSecondary = !virtualSess || Boolean(props.onCompletePulseCard && currentReply);

                return (
                  <article key={card.card_id} role="listitem" className="surface-card pulse-card" data-testid="pulse-card">
                    <div className="pulse-card-head">
                      <div className="meta-row">
                        <span className="tag-badge tag-accent">{card.badge}</span>
                        {props.onOpenMemorySheet && !virtualSess ? (
                          <button type="button" className="link-inline-btn" onClick={() => props.onOpenMemorySheet?.({ sessionId: card.session_id, title: label })}>
                            {label}
                          </button>
                        ) : (
                          <span className="field-label">{label}</span>
                        )}
                      </div>
                      <span className="mono muted-copy">{formatClock(card.timestamp)}</span>
                    </div>

                    <p className="pulse-card-verdict body-copy">{card.verdict}</p>

                    {card.evidence_excerpt && (
                      <p className="muted-copy">
                        {props.onJumpToSession && !virtualSess ? (
                          <button type="button" className="link-inline-btn" onClick={() => props.onJumpToSession?.(card.session_id)}>
                            原话：{card.evidence_excerpt}
                          </button>
                        ) : (
                          <span>原话：{card.evidence_excerpt}</span>
                        )}
                      </p>
                    )}

                    {isEditing && !virtualSess ? (
                      <DecisionReplyEditor
                        sessionId={card.session_id}
                        sessionTitle={label}
                        initialReply={card.suggested_reply ?? ""}
                        savedDraft={savedDraft}
                        isVirtualSession={virtualSess}
                        defaultEditing
                        busyAction={busyAction}
                        onDraftValueChange={(nextText) => setReplyOverrides((prev) => ({ ...prev, [card.card_id]: nextText }))}
                        onPersistDraft={props.onSaveSessionDraft}
                        onClearDraft={props.onClearSessionDraft}
                        onRegenerateDraft={props.onGenerateFollowupPreview}
                        onStageHandoff={props.onStageHandoff}
                      />
                    ) : activeBundle && activeBundle.strategies.length > 0 ? (
                      <DualStrategyReplyDeck
                        bundle={activeBundle}
                        sessionTitle={label}
                        busy={busyAction === `followup-${card.session_id}`}
                        onCopyToWeChat={(replyText) =>
                          props.onStageHandoff("copy_reply", replyText, undefined, true)
                        }
                        onPickReply={(replyText) => {
                          setReplyOverrides((prev) => ({ ...prev, [card.card_id]: replyText }));
                          setEditingCardId(card.card_id);
                        }}
                        onRefresh={
                          !virtualSess && props.onGenerateFollowupPreview && card.session_id
                            ? () => void props.onGenerateFollowupPreview?.(card.session_id, label)
                            : undefined
                        }
                      />
                    ) : (
                      currentReply && <p className="handoff-reply-preview">建议回复：{currentReply}</p>
                    )}

                    <div className="card-footer pulse-card-actions">
                      <button
                        type="button"
                        className="btn btn-primary btn-compact"
                        data-testid="pulse-primary-btn"
                        onClick={() => {
                          if (canApprove && card.task_id && props.onApproveTask) props.onApproveTask(card.task_id);
                          else if (currentReply) props.onStageHandoff("copy_reply", currentReply, undefined, true);
                          else props.onCompletePulseCard?.(card);
                        }}
                      >
                        {canApprove ? <IconSendExternal size={16} /> : currentReply ? <IconCopy size={16} /> : <IconCheck size={16} />}
                        <span>{canApprove ? "批准执行" : currentReply ? "复制并切回微信" : "标记办妥"}</span>
                      </button>

                      {showSecondary && (
                        <button
                          type="button"
                          className="btn btn-compact"
                          onClick={() => {
                            if (virtualSess) {
                              props.onCompletePulseCard?.(card);
                            } else if (isEditing) {
                              setEditingCardId(null);
                            } else {
                              setEditingCardId(card.card_id);
                              if (!activeBundle && props.onGenerateFollowupPreview && card.session_id) {
                                void props.onGenerateFollowupPreview(card.session_id, label);
                              }
                            }
                          }}
                        >
                          <span>{virtualSess ? "标记办妥" : isEditing ? "收起改字" : "改口吻"}</span>
                        </button>
                      )}

                      <button type="button" className="btn btn-compact" data-testid="pulse-dismiss-learn-btn" onClick={() => props.onDismissPulseCardWithLearn?.(card)}>
                        <span>不再报这类</span>
                      </button>
                    </div>
                  </article>
                );
              })}
            </div>
          )}
        </>
      )}

      {companyPendingCount > 0 && (
        <details className="pulse-company-strip" data-testid="pulse-company-strip">
          <summary className="raw-summary">另有 {companyPendingCount} 条公司流程待拍板 · 展开</summary>
          <div className="form-stack">
            {fallbackCompanyItems.length === 0 ? (
              <p className="muted-copy">公司流程审批已与个人微信分开，不会打断日常对话节奏。</p>
            ) : (
              fallbackCompanyItems.slice(0, 8).map((item) => (
                <div key={item.id} className="msg-item">
                  <div className="card-header">
                    <span className="field-label">{item.title}</span>
                    <span className="tag-badge">{item.badgeText}</span>
                  </div>
                  {item.contextLine && <p className="muted-copy">{item.contextLine}</p>}
                  {item.proactive && props.onActProactive && (
                    <div className="topbar-row">
                      <button type="button" className="btn btn-compact" onClick={() => props.onActProactive?.(item.proactive!.item_id, "done")}>批准通过</button>
                      <button type="button" className="btn btn-compact" onClick={() => props.onActProactive?.(item.proactive!.item_id, "dismiss")}>忽略这条</button>
                    </div>
                  )}
                </div>
              ))
            )}
          </div>
        </details>
      )}
    </section>
  );
});
