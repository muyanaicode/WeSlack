import { memo, type ReactElement } from "react";
import { IconAlert, IconCheck, IconCopy, IconRefresh } from "../components/Icons";
import type { DualStrategyReplyBundle } from "../types";

export interface DualStrategyReplyDeckProps {
  bundle: DualStrategyReplyBundle;
  sessionTitle?: string;
  busy?: boolean;
  onCopyToWeChat: (replyText: string) => void;
  onPickReply?: (replyText: string) => void;
  onRefresh?: () => void;
}

export const DualStrategyReplyDeck = memo(function DualStrategyReplyDeck({
  bundle,
  sessionTitle,
  busy = false,
  onCopyToWeChat,
  onPickReply,
  onRefresh,
}: DualStrategyReplyDeckProps): ReactElement {
  const strategies = bundle.strategies ?? [];
  const priceConflicts = bundle.price_conflicts ?? [];
  const unseenRefs = bundle.unseen_references ?? [];
  const fulfillmentDebts = bundle.fulfillment_debts ?? [];
  const hasAuditAlerts =
    priceConflicts.length > 0 || unseenRefs.length > 0 || fulfillmentDebts.length > 0;
  const preferClarify = priceConflicts.length > 0 || unseenRefs.length > 0;
  const targetLabel = sessionTitle?.trim() || "对方";

  return (
    <section
      className="dual-strategy-deck"
      data-testid="dual-strategy-reply-deck"
      aria-label={`发给${targetLabel}的双策略建议回复`}
    >
      <div className="dual-deck-header">
        <div className="dual-deck-title-group">
          <h3 className="field-label">双策略建议回复</h3>
          <span className="muted-copy">只复制到剪贴板并切回微信，绝不会自动发出</span>
        </div>
        {onRefresh && (
          <button
            type="button"
            className="btn btn-compact"
            disabled={busy}
            aria-label={`重新整理发给${targetLabel}的双策略建议`}
            onClick={onRefresh}
          >
            <IconRefresh size={16} />
            <span>{busy ? "整理中" : "重新整理"}</span>
          </button>
        )}
      </div>

      {hasAuditAlerts && (
        <div className="dual-audit-box" data-testid="dual-audit-alerts" role="region" aria-label="发前先核对提醒">
          <div className="dual-audit-heading">
            <IconAlert size={16} className="dual-alert-icon" />
            <span className="field-label">发前先核对</span>
            {bundle.scanned_messages > 0 && (
              <span className="tag-badge">已核查近 {bundle.scanned_messages} 条记录</span>
            )}
          </div>

          {priceConflicts.length > 0 && (
            <ul className="dual-alert-list" role="list">
              {priceConflicts.map((item, idx) => (
                <li key={`pc-${item.seq_a}-${item.seq_b}-${idx}`} className="dual-alert-item">
                  <span className="tag-badge tag-warning">报价数字核对</span>
                  <span>{item.summary}</span>
                </li>
              ))}
            </ul>
          )}

          {unseenRefs.length > 0 && (
            <ul className="dual-alert-list" role="list">
              {unseenRefs.map((refItem, idx) => (
                <li key={`ur-${refItem.seq_no}-${idx}`} className="dual-alert-item">
                  <span className="tag-badge tag-warning">记录看不到</span>
                  <span>{refItem.notice}</span>
                </li>
              ))}
            </ul>
          )}

          {fulfillmentDebts.length > 0 && (
            <details className="dual-debt-details" open={fulfillmentDebts.length <= 3}>
              <summary className="raw-summary">
                还有 {fulfillmentDebts.length} 项跟进欠账待核对 · 展开查看
              </summary>
              <ul className="dual-alert-list" role="list">
                {fulfillmentDebts.map((debt) => (
                  <li key={debt.dimension} className="dual-debt-item">
                    <div className="meta-row">
                      <span className="tag-badge">{debt.dimension_label}</span>
                      <span>{debt.summary}</span>
                    </div>
                    {debt.guidance && <p className="dual-debt-guidance">{debt.guidance}</p>}
                  </li>
                ))}
              </ul>
            </details>
          )}
        </div>
      )}

      {strategies.length > 0 && (
        <div className="dual-strategy-list" role="list">
          {strategies.map((option, idx) => {
            const isRecommended = preferClarify
              ? option.strategy_id === "clarify_first"
              : idx === 0;
            const warnings = option.commitment_warnings ?? [];

            return (
              <article
                key={`${option.strategy_id}-${idx}`}
                role="listitem"
                className={`dual-strategy-card ${isRecommended ? "dual-strategy-card-recommended" : ""}`}
                data-testid={`dual-strategy-card-${option.strategy_id}`}
              >
                <div className="dual-strategy-head">
                  <span className="field-label">{option.title}</span>
                  {isRecommended && <span className="tag-badge tag-accent">优先建议</span>}
                </div>

                {option.premise && (
                  <p className="muted-copy">适用场景：{option.premise}</p>
                )}

                <p className="dual-strategy-reply">{option.reply}</p>

                {option.chinese_meaning && (
                  <p className="dual-strategy-meaning">中文意思：{option.chinese_meaning}</p>
                )}

                {warnings.length > 0 ? (
                  <ul className="dual-commitment-list" role="list" aria-label="承诺风险提醒">
                    {warnings.map((warn, wIdx) => (
                      <li
                        key={`${option.strategy_id}-w-${wIdx}`}
                        className="dual-commitment-alert"
                        data-testid="dual-commitment-warning"
                      >
                        <IconAlert size={16} className="dual-danger-icon" />
                        <span>{warn.warning_text}</span>
                      </li>
                    ))}
                  </ul>
                ) : (
                  option.no_commitment_note && (
                    <p className="dual-safe-note" data-testid="dual-no-commitment-note">
                      <IconCheck size={16} />
                      <span>{option.no_commitment_note}</span>
                    </p>
                  )
                )}

                <div className="card-footer dual-strategy-actions">
                  <button
                    type="button"
                    className={isRecommended ? "btn btn-primary btn-compact" : "btn btn-compact"}
                    data-testid={`dual-copy-btn-${option.strategy_id}`}
                    onClick={() => onCopyToWeChat(option.reply)}
                  >
                    <IconCopy size={16} />
                    <span>复制并切回微信</span>
                  </button>

                  {onPickReply && (
                    <button
                      type="button"
                      className="btn btn-compact"
                      onClick={() => onPickReply(option.reply)}
                    >
                      <span>填入编辑框改字</span>
                    </button>
                  )}
                </div>
              </article>
            );
          })}
        </div>
      )}

      {bundle.meta_recommendation && (
        <div className="dual-meta-bar" data-testid="dual-meta-recommendation">
          <span className="field-label">建议发信顺序</span>
          <p className="muted-copy">{bundle.meta_recommendation}</p>
        </div>
      )}
    </section>
  );
});
