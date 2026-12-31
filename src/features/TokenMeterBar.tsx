import { memo, type ReactElement } from "react";
import { IconAlert, IconLock } from "../components/Icons";
import type { DailyTokenMeter } from "../types";

export interface TokenMeterBarProps {
  meter: DailyTokenMeter | null;
  onOpenSettings: () => void;
}

export const TokenMeterBar = memo(function TokenMeterBar({
  meter,
  onOpenSettings,
}: TokenMeterBarProps): ReactElement {
  const used = meter?.today_tokens_used ?? 0;
  const limit = meter?.daily_token_limit ?? null;
  const level = meter?.warning_level ?? "normal";
  const usedLabel = used.toLocaleString("en-US");
  const limitLabel = limit && limit > 0 ? limit.toLocaleString("en-US") : "不限";

  const statusClass =
    level === "blocked_100"
      ? "token-meter-bar token-meter-blocked"
      : level === "amber_80"
        ? "token-meter-bar token-meter-amber"
        : "token-meter-bar";

  return (
    <footer
      className={statusClass}
      data-testid="daily-token-meter-bar"
      data-warning-level={level}
      aria-label="今日模型用量状态栏"
    >
      <h3 className="visually-hidden">今日模型用量与限额状态</h3>
      <div className="token-meter-copy">
        {level === "normal" ? <IconLock size={16} /> : <IconAlert size={16} />}
        <span className="mono">
          今日已用 {usedLabel} / {limitLabel} token
        </span>
        {level === "amber_80" && (
          <span className="token-meter-badge token-meter-badge-amber">
            已达今日 80% 提醒线
          </span>
        )}
        {level === "blocked_100" && (
          <span className="token-meter-badge token-meter-badge-blocked">
            已达今日上限，已自动切换本地模式
          </span>
        )}
      </div>
      <button
        type="button"
        className="btn btn-compact"
        data-testid="token-meter-settings-btn"
        onClick={onOpenSettings}
      >
        调整限额
      </button>
    </footer>
  );
});
