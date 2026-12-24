import { memo, type ReactElement } from "react";
import { IconBell, IconCheck, IconCopy } from "../components/Icons";
import { formatDateTimeShort, humanizeProactiveDisplay, proactiveKindLabel } from "../lib/formatters";
import { LiveMetricNumber } from "../ui/primitives/index";
import type { ProactiveItem } from "../types";

export const WeChatRemindersStrip = memo(function WeChatRemindersStrip({
  items,
  highlightedItemId,
  busyAction,
  onFilterAllReminders,
  onStageHandoff,
  onActProactive,
  onJumpToSession,
}: {
  items: ProactiveItem[];
  highlightedItemId: string | null;
  busyAction: string | null;
  onFilterAllReminders: () => void;
  onStageHandoff: (
    mode: "copy_reply",
    text?: string,
    filePath?: string,
    activateWechat?: boolean,
  ) => void;
  onActProactive: (
    itemId: string,
    action: "done" | "dismiss" | "snooze",
    snoozePreset?: string,
  ) => void;
  onJumpToSession: (sessionId: string) => void;
}): ReactElement {
  return (
    <section
      className="surface-card wechat-reminders-strip"
      data-testid="wechat-live-reminders"
      aria-label="微信实时提醒"
    >
      <div className="wechat-reminders-head">
        <div className="wechat-reminders-title-row">
          <IconBell size={16} />
          <h3 className="card-title">微信实时提醒</h3>
          <span className="count-pill">
            <LiveMetricNumber value={items.length} ariaLabel={`实时提醒 ${items.length} 条`} />
          </span>
        </div>
        <button
          type="button"
          className="btn btn-compact"
          onClick={onFilterAllReminders}
        >
          查看全部提醒
        </button>
      </div>

      {items.length === 0 ? (
        <p className="muted-copy wechat-reminders-empty">
          当前无未读微信到点提醒 · 新微信提醒将在此处与 WeSlack 原生通知同步展现
        </p>
      ) : (
        <div className="wechat-reminders-list">
          {items.map((item) => {
            const isHighlighted = highlightedItemId === item.item_id;
            const isUrgent = item.priority === "p0_urgent" || item.circle === "family_inner";
            const ts = item.notified_at_ts ?? item.remind_at_ts ?? item.created_at_ts;
            const badge = item.circle === "family_inner"
              ? "家人私密"
              : item.notified_at_ts
                ? "刚触发"
                : proactiveKindLabel(item.kind);
            const reply = item.suggested_reply?.trim() || "";
            const excerpt = item.evidence_excerpt || item.summary;
            const isBusy = busyAction === `act-${item.item_id}`;

            return (
              <article
                key={item.item_id}
                className={`wechat-reminder-row${isUrgent ? " is-urgent" : ""}${
                  isHighlighted ? " is-highlighted" : ""
                }`}
                data-testid="wechat-live-reminder-item"
              >
                <div className="wechat-reminder-meta">
                  <span className={`tag-badge${isUrgent ? " tag-accent" : ""}`}>{badge}</span>
                  <span className="field-label">{item.session_title || "微信会话"}</span>
                  <span className="mono muted-copy wechat-reminder-time">
                    {formatDateTimeShort(ts)}
                  </span>
                </div>
                <p className="wechat-reminder-title">{humanizeProactiveDisplay(item.title)}</p>
                {excerpt && <p className="muted-copy wechat-reminder-excerpt">{humanizeProactiveDisplay(excerpt)}</p>}
                <div className="wechat-reminder-actions">
                  {reply ? (
                    <button
                      type="button"
                      className="btn btn-primary btn-compact"
                      onClick={() => onStageHandoff("copy_reply", reply, undefined, true)}
                    >
                      <IconCopy size={16} />
                      <span>复制并切回微信</span>
                    </button>
                  ) : item.session_id ? (
                    <button
                      type="button"
                      className="btn btn-compact"
                      onClick={() => onJumpToSession(item.session_id)}
                    >
                      查看会话
                    </button>
                  ) : null}
                  <button
                    type="button"
                    className="btn btn-compact"
                    disabled={isBusy}
                    onClick={() => onActProactive(item.item_id, "done")}
                  >
                    <IconCheck size={16} />
                    <span>知道了</span>
                  </button>
                  <button
                    type="button"
                    className="btn btn-compact"
                    disabled={isBusy}
                    onClick={() => onActProactive(item.item_id, "snooze", "30m")}
                  >
                    延后30分
                  </button>
                </div>
              </article>
            );
          })}
        </div>
      )}
    </section>
  );
});
