import {
  useEffect,
  useId,
  useRef,
  useState,
  type KeyboardEvent,
  type ReactElement,
  type RefObject,
} from "react";
import { IconCheck, IconClose, IconCopy, IconMore, IconUndo } from "../components/Icons";
import { printDossier } from "../lib/dossierExport";
import { recordUxSignal } from "../lib/frictionTelemetry";
import { attachDialogEnhancements } from "../lib/modernWebEnhancements";
import type { PersonalBriefReport } from "../types";

export interface OverflowMenuItem {
  id: string;
  label: string;
  disabled?: boolean;
  danger?: boolean;
  onSelect: () => void;
}

export function ActionOverflowMenu({
  label = "更多操作",
  items,
}: {
  label?: string;
  items: OverflowMenuItem[];
}): ReactElement | null {
  const detailsRef = useRef<HTMLDetailsElement | null>(null);
  const summaryRef = useRef<HTMLElement | null>(null);

  useEffect(() => {
    const onPointerDown = (ev: PointerEvent) => {
      const el = detailsRef.current;
      if (!el?.open) return;
      if (ev.target instanceof Node && !el.contains(ev.target)) {
        el.open = false;
      }
    };
    document.addEventListener("pointerdown", onPointerDown);
    return () => document.removeEventListener("pointerdown", onPointerDown);
  }, []);

  if (items.length === 0) return null;

  const handleMenuKeyDown = (ev: KeyboardEvent<HTMLDivElement>) => {
    const el = detailsRef.current;
    if (!el?.open) return;
    if (ev.key === "Escape") {
      ev.preventDefault();
      ev.stopPropagation();
      el.open = false;
      summaryRef.current?.focus();
      return;
    }
    const buttons = Array.from(
      el.querySelectorAll<HTMLButtonElement>(".overflow-menu-item:not(:disabled)"),
    );
    if (buttons.length === 0) return;
    const currentIdx = buttons.indexOf(document.activeElement as HTMLButtonElement);
    if (ev.key === "ArrowDown") {
      ev.preventDefault();
      buttons[(currentIdx + 1 + buttons.length) % buttons.length]?.focus();
    } else if (ev.key === "ArrowUp") {
      ev.preventDefault();
      buttons[(currentIdx - 1 + buttons.length) % buttons.length]?.focus();
    } else if (ev.key === "Home") {
      ev.preventDefault();
      buttons[0]?.focus();
    } else if (ev.key === "End") {
      ev.preventDefault();
      buttons[buttons.length - 1]?.focus();
    }
  };

  return (
    <details ref={detailsRef} className="overflow-menu">
      <summary
        ref={summaryRef}
        className="btn btn-compact overflow-menu-trigger"
        aria-label={label}
        title={label}
      >
        <IconMore size={16} />
      </summary>
      <div
        className="overflow-menu-panel"
        role="menu"
        aria-label={label}
        onKeyDown={handleMenuKeyDown}
      >
        {items.map((item) => (
          <button
            key={item.id}
            type="button"
            role="menuitem"
            className={`overflow-menu-item ${item.danger ? "danger-text" : ""}`}
            disabled={item.disabled}
            onClick={() => {
              if (detailsRef.current) {
                detailsRef.current.open = false;
              }
              recordUxSignal("overflowMenuActions");
              item.onSelect();
              summaryRef.current?.focus({ preventScroll: true });
            }}
          >
            {item.label}
          </button>
        ))}
      </div>
    </details>
  );
}

export interface UndoToastItem {
  id: string;
  message: string;
  undoLabel?: string;
  onUndo?: () => void;
}

export function UndoToastRegion({
  toasts,
  modalOpen,
  onDismiss,
}: {
  toasts: UndoToastItem[];
  modalOpen: boolean;
  onDismiss: (id: string) => void;
}): ReactElement {
  const [paused, setPaused] = useState(false);

  useEffect(() => {
    if (paused || modalOpen || toasts.length === 0) return;
    const latest = toasts[toasts.length - 1];
    const timer = window.setTimeout(() => {
      onDismiss(latest.id);
    }, 5200);
    return () => window.clearTimeout(timer);
  }, [toasts, paused, modalOpen, onDismiss]);

  const latestText = toasts.length > 0 ? toasts[toasts.length - 1].message : "";

  return (
    <>
      <div className="visually-hidden" role="status" aria-live="polite" aria-atomic="true">
        {latestText}
      </div>
      {!modalOpen && toasts.length > 0 && (
        <div
          className="toast-region"
          role="region"
          aria-label="操作反馈通知"
          data-testid="undo-toast-region"
          onPointerEnter={() => setPaused(true)}
          onPointerLeave={() => setPaused(false)}
          onFocusCapture={() => setPaused(true)}
          onBlurCapture={() => setPaused(false)}
        >
          {toasts.slice(-2).map((toast) => (
            <div key={toast.id} className="toast-card">
              <span className="toast-message">
                <IconCheck size={16} />
                <span>{toast.message}</span>
              </span>
              <div className="toast-actions">
                {toast.onUndo && (
                  <button
                    type="button"
                    className="btn btn-compact"
                    data-testid="toast-undo-btn"
                    onClick={() => {
                      recordUxSignal("undoSaves");
                      toast.onUndo?.();
                      onDismiss(toast.id);
                    }}
                  >
                    <IconUndo size={16} />
                    <span>{toast.undoLabel ?? "撤销"}</span>
                  </button>
                )}
                <button
                  type="button"
                  className="btn btn-compact"
                  aria-label="关闭通知"
                  onClick={() => onDismiss(toast.id)}
                >
                  <IconClose size={16} />
                </button>
              </div>
            </div>
          ))}
        </div>
      )}
    </>
  );
}

export interface ConfirmDialogState {
  title: string;
  description: string;
  previewText?: string;
  confirmLabel: string;
  danger?: boolean;
  onConfirm: () => void | Promise<void>;
}

export function ConfirmActionDialog({
  dialogRef,
  state,
  onClear,
}: {
  dialogRef: RefObject<HTMLDialogElement | null>;
  state: ConfirmDialogState | null;
  onClear: () => void;
}): ReactElement {
  const titleId = useId();
  const [submitting, setSubmitting] = useState(false);

  useEffect(() => {
    return attachDialogEnhancements(dialogRef.current);
  }, [dialogRef]);

  return (
    <dialog
      ref={dialogRef}
      className="modal-sheet confirm-sheet"
      closedby="any"
      aria-labelledby={titleId}
      data-testid="confirm-action-dialog"
      onClose={onClear}
    >
      <div className="modal-header">
        <h2 id={titleId} className="modal-title">
          {state?.title ?? "确认操作"}
        </h2>
        <button
          type="button"
          className="btn btn-compact"
          aria-label="关闭确认框"
          onClick={() => dialogRef.current?.close()}
        >
          <IconClose size={16} />
        </button>
      </div>
      <div className="modal-body">
        <p className="body-copy">{state?.description ?? ""}</p>
        {state?.previewText && <div className="msg-item msg-prewrap">{state.previewText}</div>}
      </div>
      <div className="modal-footer">
        <button
          type="button"
          className="btn"
          onClick={() => dialogRef.current?.close()}
        >
          取消
        </button>
        <button
          type="button"
          className={`btn ${state?.danger ? "btn-danger" : "btn-primary"}`}
          disabled={submitting}
          onClick={async () => {
            if (!state) return;
            setSubmitting(true);
            try {
              await state.onConfirm();
            } finally {
              setSubmitting(false);
              dialogRef.current?.close();
            }
          }}
        >
          {submitting ? "处理中" : state?.confirmLabel ?? "确认执行"}
        </button>
      </div>
    </dialog>
  );
}

export function StructuredBriefCard({
  brief,
  busyAction,
  onCopy,
  onPush,
  onNotify,
}: {
  brief: PersonalBriefReport;
  busyAction: string | null;
  onCopy: (text: string) => void;
  onPush: (target: "feishu" | "wecom" | "dingtalk") => void;
  onNotify?: (message: string) => void;
}): ReactElement {
  const parsedLines = brief.markdown_digest
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line.length > 0 && !line.startsWith("# "));

  const handleExportBrief = () => {
    const mode = printDossier({
      title: brief.headline || "今日分身简报",
      subtitle: "WeSlack 本机离线简档",
      generatedAt: brief.generated_at || new Date().toLocaleString("zh-CN", { hour12: false }),
      sections: [
        ...(brief.urgent_commitments.length > 0
          ? [{ heading: "优先承诺", bullets: brief.urgent_commitments }]
          : []),
        ...(brief.pending_confirmations.length > 0
          ? [{ heading: "待拍板任务", bullets: brief.pending_confirmations }]
          : []),
        ...(brief.conflict_warnings.length > 0
          ? [{ heading: "口径冲突", bullets: brief.conflict_warnings }]
          : []),
        ...(brief.relationship_signals.length > 0
          ? [{ heading: "关系动态", bullets: brief.relationship_signals }]
          : []),
      ],
    });
    if (mode === "blocked") {
      onNotify?.("浏览器阻止了打印窗口，请允许弹出窗口后重试");
    } else {
      onNotify?.("已打开离线简档打印预览");
    }
  };

  return (
    <section className="brief-card" data-testid="personal-brief-card" aria-label="今日分身简报">
      <div className="card-header">
        <span className="card-title">{brief.headline}</span>
        <div className="handoff-actions">
          <button
            type="button"
            className="btn btn-primary btn-compact"
            onClick={() => onCopy(brief.markdown_digest)}
          >
            <IconCopy size={16} />
            <span>复制简报</span>
          </button>
          <ActionOverflowMenu
            label="同步或导出简报"
            items={[
              {
                id: "brief-export-dossier",
                label: "导出简档",
                onSelect: handleExportBrief,
              },
              {
                id: "brief-feishu",
                label: "同步到飞书",
                disabled: busyAction === "brief-push-feishu",
                onSelect: () => onPush("feishu"),
              },
              {
                id: "brief-wecom",
                label: "同步到企业微信",
                disabled: busyAction === "brief-push-wecom",
                onSelect: () => onPush("wecom"),
              },
              {
                id: "brief-dingtalk",
                label: "同步到钉钉",
                disabled: busyAction === "brief-push-dingtalk",
                onSelect: () => onPush("dingtalk"),
              },
            ]}
          />
        </div>
      </div>

      <div className="structured-brief-grid">
        <div className="brief-metric">
          <strong className="mono">{brief.urgent_commitments.length}</strong>
          <span>优先承诺</span>
        </div>
        <div className="brief-metric">
          <strong className="mono">{brief.pending_confirmations.length}</strong>
          <span>待拍板任务</span>
        </div>
        <div className="brief-metric">
          <strong className="mono">{brief.conflict_warnings.length}</strong>
          <span>口径冲突</span>
        </div>
      </div>

      <ul className="decision-box">
        {parsedLines.slice(0, 12).map((line, idx) => {
          const isHeading = line.startsWith("## ") || line.startsWith("### ");
          const clean = line.replace(/^#+\s*/, "").replace(/^[-*]\s*/, "");
          return (
            <li
              key={`brief-line-${idx}`}
              className={`decision-item ${isHeading ? "field-label" : ""}`}
            >
              {!isHeading && <span className="status-dot" aria-hidden="true" />}
              <span>{clean}</span>
            </li>
          );
        })}
      </ul>
    </section>
  );
}
