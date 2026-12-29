import { memo, useMemo, useState, type ReactElement } from "react";
import { IconBell, IconCopy, IconRefresh } from "../components/Icons";
import { buildDailyFocusSummary, type UnifiedDecisionItem } from "../lib/decisionStream";
import { formatClock, humanizeProactiveDisplay } from "../lib/formatters";
import { StructuredBriefCard } from "../ui/Primitives";
import type { AgendaSlot, DailyRhythmBrief, MemorySheetTarget, PersonalBriefReport } from "../types";

export interface ChiefFocusHeaderProps {
  ownerName: string;
  focusItems: UnifiedDecisionItem[];
  awaitingReplyCount: number;
  activeCommitmentsCount: number;
  pausedSessionsCount: number;
  agendaSlots: AgendaSlot[];
  dailyRhythmBrief: DailyRhythmBrief | null;
  personalBrief: PersonalBriefReport | null;
  busyAction: string | null;
  onJumpToFocusItem: (focusIdx: number, itemId: string) => void;
  onOpenMemorySheet?: (target: MemorySheetTarget) => void;
  onJumpToSession: (sessionId: string) => void;
  onRefreshBrief: () => void;
  onRefreshAgenda?: () => void;
  onCopyBriefText: (text: string) => void;
  onPushBrief: (target: "feishu" | "wecom" | "dingtalk") => void;
  onNotify?: (message: string) => void;
}

function formatPlainBriefCopy(brief: DailyRhythmBrief): string {
  const lines: string[] = [brief.headline];
  if (brief.must_decide.length > 0) {
    lines.push("今日优先拍板：", ...brief.must_decide.slice(0, 6).map((item) => `- ${item.session_title ? `${item.session_title}：` : ""}${item.title}`));
  }
  if (brief.waiting_nudges.length > 0) {
    lines.push("待跟进约定：", ...brief.waiting_nudges.slice(0, 5).map((item) => `- ${item.title}`));
  }
  if (brief.fact_conflicts.length > 0) {
    lines.push("前后说法不一致提醒：", ...brief.fact_conflicts.slice(0, 4).map((item) => `- ${item.title}`));
  }
  return lines.join("\n");
}

export const ChiefFocusHeader = memo(function ChiefFocusHeader({
  ownerName,
  focusItems,
  awaitingReplyCount,
  activeCommitmentsCount,
  pausedSessionsCount,
  agendaSlots,
  dailyRhythmBrief,
  personalBrief,
  busyAction,
  onJumpToFocusItem,
  onOpenMemorySheet,
  onJumpToSession,
  onRefreshBrief,
  onRefreshAgenda,
  onCopyBriefText,
  onPushBrief,
  onNotify,
}: ChiefFocusHeaderProps): ReactElement {
  const [briefExpanded, setBriefExpanded] = useState(false);
  const [slotsExpanded, setSlotsExpanded] = useState(false);

  const focusSummary = useMemo(
    () => buildDailyFocusSummary({ focusItems, awaitingReplyCount, activeCommitmentsCount, pausedSessionsCount, ownerName }),
    [focusItems, awaitingReplyCount, activeCommitmentsCount, pausedSessionsCount, ownerName],
  );
  const effectiveSlots = dailyRhythmBrief?.agenda_slots?.length ? dailyRhythmBrief.agenda_slots : agendaSlots;

  const handleToggleBrief = () => {
    if (!dailyRhythmBrief && !personalBrief) {
      setBriefExpanded(true);
      onRefreshBrief();
      return;
    }
    setBriefExpanded((prev) => !prev);
  };

  const handleToggleSlots = () => {
    const next = !slotsExpanded;
    setSlotsExpanded(next);
    if (next && effectiveSlots.length === 0) onRefreshAgenda?.();
  };

  return (
    <section className="surface-card chief-focus-strip" data-testid="chief-focus-strip" aria-label="此刻先看">
      <div className="focus-header-bar">
        <div className="chief-focus-head">
          <h2 className="card-title">{focusSummary.greeting} · 此刻先看</h2>
          <p className="muted-copy chief-focus-summary">{focusSummary.summaryLine}</p>
        </div>
        <div className="topbar-row">
          <button
            type="button"
            className="btn btn-compact"
            data-testid="toggle-daily-brief-btn"
            aria-expanded={briefExpanded}
            disabled={busyAction === "personal-brief"}
            onClick={handleToggleBrief}
          >
            <IconRefresh size={16} />
            <span>
              {busyAction === "personal-brief" ? "生成简报中" : briefExpanded && (dailyRhythmBrief || personalBrief) ? "收起简报" : "今日简报"}
            </span>
          </button>
          <button
            type="button"
            className="btn btn-compact"
            data-testid="toggle-agenda-slots-btn"
            aria-expanded={slotsExpanded}
            onClick={handleToggleSlots}
          >
            <IconBell size={16} />
            <span>{effectiveSlots.length > 0 ? `今日空档（${effectiveSlots.length}）` : "看今日空档"}</span>
          </button>
        </div>
      </div>

      {slotsExpanded && (
        <div className="brief-rhythm-panel" data-testid="agenda-slots-panel">
          <div className="card-header">
            <h3 className="field-label">今日可约空档</h3>
            {onRefreshAgenda && (
              <button type="button" className="btn btn-compact" onClick={onRefreshAgenda}>刷新空档</button>
            )}
          </div>
          {effectiveSlots.length === 0 ? (
            <p className="muted-copy">今日日程较宽松，暂无时间冲突，可放心安排沟通。</p>
          ) : (
            <div className="chief-quick-chips">
              {effectiveSlots.slice(0, 6).map((slot, idx) => {
                const label = slot.label || `${formatClock(slot.start_ts)}–${formatClock(slot.end_ts)}`;
                return (
                  <button
                    key={`slot-${slot.start_ts}-${idx}`}
                    type="button"
                    className="btn btn-compact"
                    onClick={() => onCopyBriefText(`我今天 ${label} 有空，方便沟通吗`)}
                  >
                    <IconCopy size={16} />
                    <span className="mono">{label}</span>
                  </button>
                );
              })}
            </div>
          )}
        </div>
      )}

      {briefExpanded && dailyRhythmBrief && (
        <div className="brief-rhythm-panel" data-testid="daily-rhythm-brief-panel">
          <div className="card-header">
            <h3 className="card-title">{dailyRhythmBrief.headline || "今日分身简报"}</h3>
            <div className="topbar-row">
              <button type="button" className="btn btn-compact" disabled={busyAction === "personal-brief"} onClick={onRefreshBrief}>刷新</button>
              <button type="button" className="btn btn-primary btn-compact" onClick={() => onCopyBriefText(formatPlainBriefCopy(dailyRhythmBrief))}>
                <IconCopy size={16} />
                <span>复制简报</span>
              </button>
            </div>
          </div>

          {dailyRhythmBrief.conflicts.length > 0 && (
            <div className="warning-note" role="alert">
              日程重叠提醒：{dailyRhythmBrief.conflicts.slice(0, 3).map((c) => `${formatClock(c.start_ts)} ${c.title}`).join("；")}
            </div>
          )}

          {dailyRhythmBrief.must_decide.length > 0 && (
            <ul className="decision-box" aria-label="简报优先事项">
              {dailyRhythmBrief.must_decide.slice(0, 5).map((item, idx) => (
                <li key={`brief-must-${idx}`} className="decision-item">
                  <span className="status-dot" aria-hidden="true" />
                  <span>{humanizeProactiveDisplay(item.title)}</span>
                  {item.session_id && (
                    <button
                      type="button"
                      className="link-inline-btn"
                      onClick={() =>
                        onOpenMemorySheet
                          ? onOpenMemorySheet({ sessionId: item.session_id, title: item.session_title })
                          : onJumpToSession(item.session_id ?? "")
                      }
                    >
                      查看{item.session_title || "详情"}
                    </button>
                  )}
                </li>
              ))}
            </ul>
          )}

          {dailyRhythmBrief.closed_today.length > 0 && (
            <p className="muted-copy">
              今日已办妥 {dailyRhythmBrief.closed_today.length} 项：{dailyRhythmBrief.closed_today.slice(0, 3).join("、")}
            </p>
          )}
        </div>
      )}

      {briefExpanded && !dailyRhythmBrief && personalBrief && (
        <StructuredBriefCard brief={personalBrief} busyAction={busyAction} onCopy={onCopyBriefText} onPush={onPushBrief} onNotify={onNotify} />
      )}

      {focusSummary.items.length > 0 && (
        <div className="chief-focus-list">
          {focusSummary.items.map((item) => (
            <button key={`focus-${item.id}`} type="button" className="chief-focus-item" onClick={() => onJumpToFocusItem(item.focusIdx, item.id)}>
              <span className="chief-focus-item-main">
                <span className="tag-badge">{item.badgeText}</span>
                <span className="chief-focus-title">{humanizeProactiveDisplay(item.title)}</span>
              </span>
              <span className={`mono chief-focus-age ${item.stalled ? "chief-focus-age-stalled" : ""}`}>{item.ageLabel}</span>
            </button>
          ))}
        </div>
      )}
    </section>
  );
});
