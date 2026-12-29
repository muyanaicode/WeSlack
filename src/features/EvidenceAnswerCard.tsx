import { memo, type ReactElement } from "react";
import { IconClose, IconCopy, IconSendExternal } from "../components/Icons";
import { formatDateTimeShort } from "../lib/formatters";
import type { EvidenceReport, MemorySheetTarget } from "../types";

export interface EvidenceAnswerCardProps {
  report: EvidenceReport;
  busyAction: string | null;
  onJumpToSession: (sessionId: string) => void;
  onOpenMemorySheet?: (target: MemorySheetTarget) => void;
  onCopyText: (text: string) => void;
  onEscalateDeep: (query: string) => void;
  onDismiss: () => void;
}

export const EvidenceAnswerCard = memo(function EvidenceAnswerCard({
  report,
  busyAction,
  onJumpToSession,
  onOpenMemorySheet,
  onCopyText,
  onEscalateDeep,
  onDismiss,
}: EvidenceAnswerCardProps): ReactElement {
  const speedLabel =
    report.elapsed_ms < 1000
      ? `${report.elapsed_ms} 毫秒`
      : `${(report.elapsed_ms / 1000).toFixed(1)} 秒`;

  const derivedPoints = [...report.layers.calculated, ...report.layers.inferred];

  return (
    <section
      className="surface-card evidence-answer-card"
      data-testid="evidence-answer-card"
      aria-label="秒级查证结论"
    >
      <div className="card-header">
        <div className="topbar-row">
          <h3 className="card-title">秒级查证结论</h3>
          <span className="tag-badge tag-accent">用时 {speedLabel}</span>
          {report.citations.length > 0 && (
            <span className="tag-badge">引用 {report.citations.length} 条原话</span>
          )}
        </div>
        <button
          type="button"
          className="btn btn-compact"
          aria-label="关闭查证结论"
          onClick={onDismiss}
        >
          <IconClose size={16} />
        </button>
      </div>

      <p className="muted-copy">提问：{report.query}</p>
      <p className="body-copy msg-prewrap">{report.answer}</p>

      {report.layers.found.length > 0 && (
        <div className="field-group">
          <span className="field-label">查到的聊天事实</span>
          <ul className="decision-box" role="list">
            {report.layers.found.slice(0, 5).map((item, idx) => (
              <li key={`found-${idx}`} className="decision-item">
                <span className="status-dot" aria-hidden="true" />
                <span>{item}</span>
              </li>
            ))}
          </ul>
        </div>
      )}

      {derivedPoints.length > 0 && (
        <div className="field-group">
          <span className="field-label">整理与汇总</span>
          <ul className="decision-box" role="list">
            {derivedPoints.slice(0, 4).map((item, idx) => (
              <li key={`calc-${idx}`} className="decision-item">
                <span className="status-dot" aria-hidden="true" />
                <span>{item}</span>
              </li>
            ))}
          </ul>
        </div>
      )}

      {report.layers.missing.length > 0 && (
        <div className="field-group">
          <span className="field-label">待进一步核实</span>
          <ul className="decision-box" role="list">
            {report.layers.missing.slice(0, 3).map((item, idx) => (
              <li key={`miss-${idx}`} className="decision-item">
                <span className="status-dot status-dot-warning" aria-hidden="true" />
                <span>{item}</span>
              </li>
            ))}
          </ul>
        </div>
      )}

      {report.citations.length > 0 && (
        <div className="field-group">
          <span className="field-label">原话出处（点击直达）</span>
          <ul className="evidence-citation-list" role="list">
            {report.citations.slice(0, 6).map((cit, idx) => (
              <li
                key={`cit-${cit.message_id || idx}`}
                className="msg-item evidence-citation-item"
                data-testid="evidence-citation-item"
              >
                <div className="card-header">
                  <div className="meta-row">
                    {onOpenMemorySheet ? (
                      <button
                        type="button"
                        className="link-inline-btn"
                        aria-label={`查看 ${cit.session_title || cit.sender_name} 档案`}
                        onClick={() =>
                          onOpenMemorySheet({
                            sessionId: cit.session_id,
                            title: cit.session_title || cit.sender_name,
                          })
                        }
                      >
                        {cit.sender_name} · {cit.session_title}
                      </button>
                    ) : (
                      <span className="field-label">
                        {cit.sender_name} · {cit.session_title}
                      </span>
                    )}
                  </div>
                  <span className="mono muted-copy">{formatDateTimeShort(cit.timestamp)}</span>
                </div>
                <p className="muted-copy">{cit.excerpt}</p>
                <div className="topbar-row">
                  <button
                    type="button"
                    className="btn btn-compact"
                    aria-label={`查看来源对话：${cit.session_title}`}
                    onClick={() => onJumpToSession(cit.session_id)}
                  >
                    看原对话
                  </button>
                  <button
                    type="button"
                    className="btn btn-compact"
                    aria-label={`复制原话：${cit.sender_name}`}
                    onClick={() => onCopyText(cit.excerpt)}
                  >
                    <IconCopy size={16} />
                    <span>复制原话</span>
                  </button>
                </div>
              </li>
            ))}
          </ul>
        </div>
      )}

      <div className="card-footer">
        <button
          type="button"
          className="btn btn-primary btn-compact"
          disabled={busyAction === "agent-send"}
          onClick={() => onEscalateDeep(report.query)}
        >
          <IconSendExternal size={16} />
          <span>交给深度分身继续办</span>
        </button>
        <button
          type="button"
          className="btn btn-compact"
          onClick={() => onCopyText(report.answer)}
        >
          <IconCopy size={16} />
          <span>复制结论</span>
        </button>
      </div>
    </section>
  );
});
