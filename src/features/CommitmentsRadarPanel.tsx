import { memo, useId, useRef, useState, type KeyboardEvent, type ReactElement } from "react";
import { IconCheck, IconRefresh } from "../components/Icons";
import { formatDateTimeShort } from "../lib/formatters";
import { LiveMetricNumber } from "../ui/primitives/index";
import type {
  CommitmentsRadarReport,
  MemorySheetTarget,
  StandingCommitment,
} from "../types";

type RadarTab = "i_owe" | "waiting_on" | "fulfilled_today";

export interface CommitmentsRadarPanelProps {
  radar: CommitmentsRadarReport | null;
  compact?: boolean;
  busyAction: string | null;
  sessionTitleMap: ReadonlyMap<string, string>;
  onRefresh: () => void;
  onCloseCommitment: (commitmentId: string, status: "fulfilled" | "closed") => void;
  onOpenMemorySheet?: (target: MemorySheetTarget) => void;
  onGenerateFollowupPreview?: (sessionId: string, sessionTitle?: string) => void;
  onJumpToSession: (sessionId: string) => void;
}

const RADAR_TABS: ReadonlyArray<readonly [RadarTab, string]> = [
  ["i_owe", "我答应的"],
  ["waiting_on", "等对方回的"],
  ["fulfilled_today", "今日已履约"],
];

export const CommitmentsRadarPanel = memo(function CommitmentsRadarPanel({
  radar,
  compact = false,
  busyAction,
  sessionTitleMap,
  onRefresh,
  onCloseCommitment,
  onOpenMemorySheet,
  onGenerateFollowupPreview,
  onJumpToSession,
}: CommitmentsRadarPanelProps): ReactElement {
  const baseId = useId();
  const [activeTab, setActiveTab] = useState<RadarTab>("i_owe");
  const [collapsed, setCollapsed] = useState(compact);
  const tabRefs = useRef<Array<HTMLButtonElement | null>>([]);

  const iOwe = radar?.i_owe ?? [];
  const waitingOn = radar?.waiting_on ?? [];
  const overdue = radar?.overdue ?? [];
  const fulfilledToday = radar?.fulfilled_today ?? [];
  const overdueIds = new Set(overdue.map((item) => item.commitment_id));
  const totalOpen = iOwe.length + waitingOn.length;

  const currentList: StandingCommitment[] =
    activeTab === "i_owe"
      ? iOwe
      : activeTab === "waiting_on"
        ? waitingOn
        : fulfilledToday;

  const countFor = (tab: RadarTab): number => {
    if (tab === "i_owe") return radar?.counts.i_owe ?? iOwe.length;
    if (tab === "waiting_on") return radar?.counts.waiting_on ?? waitingOn.length;
    return radar?.counts.fulfilled_today ?? fulfilledToday.length;
  };

  const handleTabKeyDown = (ev: KeyboardEvent<HTMLButtonElement>, idx: number) => {
    if (ev.key !== "ArrowRight" && ev.key !== "ArrowLeft" && ev.key !== "Home" && ev.key !== "End") {
      return;
    }
    ev.preventDefault();
    let nextIdx = idx;
    if (ev.key === "ArrowRight") nextIdx = (idx + 1) % RADAR_TABS.length;
    else if (ev.key === "ArrowLeft") nextIdx = (idx - 1 + RADAR_TABS.length) % RADAR_TABS.length;
    else if (ev.key === "Home") nextIdx = 0;
    else if (ev.key === "End") nextIdx = RADAR_TABS.length - 1;
    setActiveTab(RADAR_TABS[nextIdx][0]);
    tabRefs.current[nextIdx]?.focus();
  };

  const resolveScopeTitle = (item: StandingCommitment): string =>
    sessionTitleMap.get(item.scope_id) || item.scope_id;

  const isExpanded = !collapsed || overdue.length > 0;

  return (
    <section
      className="surface-card"
      data-testid="commitments-radar-panel"
      aria-label="双向约定与承诺"
    >
      <div className="card-header">
        <div className="topbar-row">
          <h3 className="card-title">双向约定与承诺</h3>
          <span className="count-pill">
            <LiveMetricNumber value={totalOpen} ariaLabel={`生效约定 ${totalOpen} 条`} />
          </span>
          {overdue.length > 0 && (
            <span className="tag-badge commitment-overdue-badge">已超期 {overdue.length}</span>
          )}
        </div>
        <div className="topbar-row">
          {compact && overdue.length === 0 && (
            <button
              type="button"
              className="btn btn-compact"
              aria-expanded={isExpanded}
              onClick={() => setCollapsed((prev) => !prev)}
            >
              {isExpanded ? "收起" : "展开"}
            </button>
          )}
          <button
            type="button"
            className="btn btn-compact"
            disabled={busyAction === "commitments-radar"}
            onClick={onRefresh}
          >
            <IconRefresh size={16} />
            <span>{busyAction === "commitments-radar" ? "刷新中" : "刷新"}</span>
          </button>
        </div>
      </div>

      {isExpanded && (
        <>
          <div
            className="commitment-split-tabs"
            role="tablist"
            aria-label="按承诺责任方筛选"
          >
            {RADAR_TABS.map(([tabKey, label], idx) => {
              const selected = activeTab === tabKey;
              return (
                <button
                  key={tabKey}
                  ref={(el) => {
                    tabRefs.current[idx] = el;
                  }}
                  id={`${baseId}-tab-${tabKey}`}
                  type="button"
                  role="tab"
                  className="tab-btn"
                  aria-selected={selected}
                  tabIndex={selected ? 0 : -1}
                  data-testid={`commitments-tab-${tabKey}`}
                  onClick={() => setActiveTab(tabKey)}
                  onKeyDown={(ev) => handleTabKeyDown(ev, idx)}
                >
                  <span>{label}</span>
                  <span className="count-pill">{countFor(tabKey)}</span>
                </button>
              );
            })}
          </div>

          <div
            role="tabpanel"
            aria-labelledby={`${baseId}-tab-${activeTab}`}
            className="form-stack"
          >
            {currentList.length === 0 ? (
              <p className="muted-copy">
                {activeTab === "i_owe"
                  ? "眼下没有我答应对方却未完成的约定，轻松无欠账。"
                  : activeTab === "waiting_on"
                    ? "暂无正在等对方回复或交付的事项。"
                    : "今天还没有标记完成履约的约定。"}
              </p>
            ) : (
              <ul className="form-stack" role="list">
                {currentList.slice(0, compact ? 4 : 8).map((item) => {
                  const isOverdue = overdueIds.has(item.commitment_id);
                  const scopeTitle = resolveScopeTitle(item);
                  const isBusy = busyAction === `commitment-close-${item.commitment_id}`;
                  const isSessionScope = item.scope_kind === "session" && Boolean(item.scope_id);

                  return (
                    <li
                      key={item.commitment_id}
                      className="msg-item commitment-row"
                      data-testid="commitment-radar-row"
                    >
                      <div className="card-header">
                        <div className="meta-row">
                          {isOverdue && (
                            <span className="tag-badge commitment-overdue-badge">已超期</span>
                          )}
                          {onOpenMemorySheet ? (
                            <button
                              type="button"
                              className="link-inline-btn"
                              aria-label={`查看 ${scopeTitle} 的关系档案`}
                              onClick={() =>
                                onOpenMemorySheet({
                                  sessionId: isSessionScope ? item.scope_id : undefined,
                                  title: scopeTitle,
                                })
                              }
                            >
                              {scopeTitle}
                            </button>
                          ) : (
                            <span className="field-label">{scopeTitle}</span>
                          )}
                        </div>
                        {item.due_at_ts && (
                          <span className="mono muted-copy">
                            截止 {formatDateTimeShort(item.due_at_ts)}
                          </span>
                        )}
                      </div>

                      <p className="body-copy">{item.text}</p>
                      {item.evidence_excerpt && (
                        <p className="muted-copy">{item.evidence_excerpt}</p>
                      )}

                      {activeTab !== "fulfilled_today" && (
                        <div className="card-footer">
                          <button
                            type="button"
                            className="btn btn-primary btn-compact"
                            disabled={isBusy}
                            aria-label={`已履约：${item.text.slice(0, 18)}`}
                            onClick={() => onCloseCommitment(item.commitment_id, "fulfilled")}
                          >
                            <IconCheck size={16} />
                            <span>{isBusy ? "更新中" : "已履约"}</span>
                          </button>
                          {activeTab === "waiting_on" && isSessionScope && onGenerateFollowupPreview && (
                            <button
                              type="button"
                              className="btn btn-compact"
                              disabled={busyAction === `followup-${item.scope_id}`}
                              aria-label={`礼貌跟进 ${scopeTitle}`}
                              onClick={() => onGenerateFollowupPreview(item.scope_id, scopeTitle)}
                            >
                              {busyAction === `followup-${item.scope_id}` ? "拟复中" : "拟一句提醒"}
                            </button>
                          )}
                          {isSessionScope && (
                            <button
                              type="button"
                              className="btn btn-compact"
                              aria-label={`查看 ${scopeTitle} 对话`}
                              onClick={() => onJumpToSession(item.scope_id)}
                            >
                              看对话
                            </button>
                          )}
                        </div>
                      )}
                    </li>
                  );
                })}
              </ul>
            )}
          </div>
        </>
      )}
    </section>
  );
});
