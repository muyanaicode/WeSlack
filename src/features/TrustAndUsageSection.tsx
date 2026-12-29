import { memo, useState, type ReactElement } from "react";
import { IconCheck, IconLock, IconRefresh } from "../components/Icons";
import { formatDateTimeShort } from "../lib/formatters";
import type { TrustAndUsageState } from "../types";

function humanizeAuditAction(action: string): string {
  switch (action) {
    case "snapshot_create":
      return "创建了本机数据安全备份";
    case "session_agent_pause":
      return "暂停了单个聊天的自动跟进";
    case "session_agent_resume":
      return "恢复了单个聊天的自动跟进";
    case "commitment_upsert":
      return "记录了一条新的约定承诺";
    case "commitment_close":
      return "更新了一条约定的完成状态";
    case "handoff_stage":
      return "装填了建议回复到剪贴板";
    default:
      return "记录了一次助手操作";
  }
}

function formatMicroCurrency(costMicro: number, currency: string): string {
  const amount = costMicro / 1_000_000;
  const symbol = currency.toUpperCase() === "CNY" ? "¥" : "$";
  return `${symbol}${amount.toFixed(amount >= 1 ? 2 : 4)}`;
}

export const TrustAndUsageSection = memo(function TrustAndUsageSection({
  trustState,
  busyAction,
  onLoadTrustAndUsage,
  onCreateSnapshot,
  onSaveAiBudget,
  onResetLearnedRule,
}: {
  trustState?: TrustAndUsageState | null;
  busyAction: string | null;
  onLoadTrustAndUsage?: () => void;
  onCreateSnapshot?: () => void;
  onSaveAiBudget?: (monthlyLimitUsd: number, enforceBlock: boolean) => void;
  onResetLearnedRule?: (ruleId: string) => void;
}): ReactElement {
  const [monthlyUsd, setMonthlyUsd] = useState("20");
  const [enforceBlock, setEnforceBlock] = useState(false);

  const totals = trustState?.aiUsage?.totals_by_currency ?? {};
  const currencyEntries = Object.entries(totals);
  const auditEvents = trustState?.auditEvents ?? [];
  const learnedRules = trustState?.learnedRules ?? [];

  const handleBudgetSubmit = () => {
    const parsed = Number(monthlyUsd);
    if (!Number.isFinite(parsed) || parsed <= 0 || !onSaveAiBudget) return;
    onSaveAiBudget(parsed, enforceBlock);
  };

  return (
    <section aria-label="数据安全、已学习习惯与费用预算">
      <h3 className="visually-hidden">数据安全、已学习习惯与费用预算</h3>
      <details
        className="entry-details settings-advanced-details"
        data-testid="trust-and-usage-section"
        onToggle={(e) => {
          if (e.currentTarget.open && onLoadTrustAndUsage) {
            onLoadTrustAndUsage();
          }
        }}
      >
      <summary className="entry-summary">
        <div className="card-header">
          <h3 className="field-label">数据安全、已学习习惯与费用预算</h3>
          <span className="muted-copy">一键备份、操作记录、免打扰习惯与月度限额</span>
        </div>
      </summary>

      <div className="entry-body form-stack">
        {/* 1. Local Safe Backup */}
        <section className="trust-usage-card">
          <div className="card-header">
            <div className="topbar-row">
              <IconLock size={16} />
              <span className="field-label">本机数据一键备份</span>
            </div>
            <div className="topbar-actions">
              {onLoadTrustAndUsage && (
                <button
                  type="button"
                  className="btn btn-compact"
                  disabled={trustState?.loading}
                  onClick={onLoadTrustAndUsage}
                >
                  <IconRefresh size={16} />
                  <span>{trustState?.loading ? "刷新中" : "刷新状态"}</span>
                </button>
              )}
              {onCreateSnapshot && (
                <button
                  type="button"
                  className="btn btn-compact"
                  data-testid="create-safe-snapshot-btn"
                  disabled={busyAction === "snapshot-create"}
                  onClick={onCreateSnapshot}
                >
                  {busyAction === "snapshot-create" ? "备份中…" : "立即备份本机数据"}
                </button>
              )}
            </div>
          </div>
          <p className="muted-copy">
            把你的长期记忆、承诺约定与设置完整保存一份到本机安全目录，换电脑或误删前随时安心。
          </p>
          {trustState?.lastSnapshotPath && (
            <p className="body-copy mono" data-testid="last-snapshot-path">
              最近一次已校验备份：{trustState.lastSnapshotPath}
            </p>
          )}
        </section>

        {/* 2. Learned Noise-Suppression Rules */}
        <section className="trust-usage-card">
          <div className="card-header">
            <span className="field-label">分身已记住的静默偏好（{learnedRules.length} 条）</span>
            {trustState && trustState.totalFeedbackEvents > 0 && (
              <span className="muted-copy">已参考 {trustState.totalFeedbackEvents} 次你的操作</span>
            )}
          </div>
          {trustState?.styleSummary && (
            <p className="muted-copy">当前表达习惯：{trustState.styleSummary}</p>
          )}
          {learnedRules.length === 0 ? (
            <p className="muted-copy">
              当你多次忽略同一类群通知时，分身会自动记住不再打扰你，并在这里随时可恢复。
            </p>
          ) : (
            <ul className="form-stack">
              {learnedRules.slice(0, 12).map((rule) => (
                <li key={rule.rule_id} className="msg-item">
                  <div className="card-header">
                    <span className="body-copy">
                      {rule.description ||
                        rule.reason ||
                        `自动静默：${rule.session_title || rule.scope_id || "某类群消息"}`}
                    </span>
                    {onResetLearnedRule && (
                      <button
                        type="button"
                        className="btn btn-compact"
                        disabled={busyAction === `reset-rule-${rule.rule_id}`}
                        onClick={() => onResetLearnedRule(rule.rule_id)}
                      >
                        恢复提醒
                      </button>
                    )}
                  </div>
                </li>
              ))}
            </ul>
          )}
        </section>

        {/* 3. Plain-Language Agent Activity Log */}
        <section className="trust-usage-card">
          <div className="card-header">
            <span className="field-label">分身近期动作记录</span>
            {trustState?.auditVerified && (
              <span
                className={`tag-badge ${trustState.auditVerified.ok ? "tag-accent" : "tag-warning"}`}
              >
                <IconCheck size={16} />
                <span>
                  {trustState.auditVerified.ok ? "记录完整未篡改" : "发现记录异常，请备份核查"}
                </span>
              </span>
            )}
          </div>
          {auditEvents.length === 0 ? (
            <p className="muted-copy">
              你确认过的备份、约定变更、暂停跟进与回复装填都会留在本机可查记录里。
            </p>
          ) : (
            <ul className="form-stack">
              {auditEvents.slice(0, 8).map((ev) => (
                <li key={ev.seq} className="msg-item">
                  <div className="card-header">
                    <span className="body-copy">{humanizeAuditAction(ev.action)}</span>
                    <span className="mono muted-copy">{formatDateTimeShort(ev.ts)}</span>
                  </div>
                </li>
              ))}
            </ul>
          )}
        </section>

        {/* 4. AI Usage & Monthly Budget Guard */}
        <section className="trust-usage-card">
          <div className="card-header">
            <span className="field-label">近 30 天模型费用与月预算上限</span>
          </div>
          {currencyEntries.length > 0 ? (
            <div className="meta-row mono">
              {currencyEntries.map(([curr, stat]) => (
                <span key={curr} className="tag-badge">
                  {formatMicroCurrency(stat.cost_micro, curr)}（{stat.events} 次调用）
                </span>
              ))}
            </div>
          ) : (
            <p className="muted-copy">
              当前主要使用本机免费整理，暂无外部模型费用记录。
            </p>
          )}
          {onSaveAiBudget && (
            <div className="form-stack">
              <div className="search-bar">
                <div className="search-input-wrap">
                  <label htmlFor="ai-budget-monthly-usd" className="field-label">
                    每月外部模型花费提醒上限（美元）
                  </label>
                  <input
                    id="ai-budget-monthly-usd"
                    type="number"
                    min={1}
                    max={10000}
                    step="1"
                    className="text-input mono"
                    value={monthlyUsd}
                    onChange={(e) => setMonthlyUsd(e.target.value)}
                  />
                </div>
                <button
                  type="button"
                  className="btn btn-compact"
                  disabled={busyAction === "save-ai-budget"}
                  onClick={handleBudgetSubmit}
                >
                  {busyAction === "save-ai-budget" ? "保存中" : "保存预算"}
                </button>
              </div>
              <label className="checkbox-label">
                <input
                  type="checkbox"
                  className="checkbox-input"
                  checked={enforceBlock}
                  onChange={(e) => setEnforceBlock(e.target.checked)}
                />
                <span>超出预算后自动切回本机免费整理，不再调用付费接口</span>
              </label>
            </div>
          )}
        </section>
      </div>
    </details>
    </section>
  );
});
