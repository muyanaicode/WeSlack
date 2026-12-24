import { useEffect, type ReactElement } from "react";
import { Toaster, toast } from "sonner";
import { IconCheck, IconClose, IconUndo } from "../../components/Icons";
import { recordUxSignal } from "../../lib/frictionTelemetry";

export interface NotifyToastOptions {
  undoLabel?: string;
  onUndo?: () => void;
  durationMs?: number;
  tone?: "default" | "error";
}

const DEFAULT_TOAST_DURATION_MS = 5200;

export function notifyToast(message: string, options?: NotifyToastOptions): string | number {
  const duration = options?.durationMs ?? DEFAULT_TOAST_DURATION_MS;
  const hasUndo = Boolean(options?.onUndo);

  return toast.custom(
    (id) => (
      <div
        className={`ws-toast-card ${options?.tone === "error" ? "ws-toast-card-error" : ""}`}
        role={options?.tone === "error" ? "alert" : "status"}
        aria-live={options?.tone === "error" ? "assertive" : "polite"}
      >
        <span className="ws-toast-message">
          <IconCheck size={16} />
          <span>{message}</span>
        </span>
        <div className="ws-toast-actions">
          {hasUndo && (
            <button
              type="button"
              className="btn btn-compact"
              data-testid="toast-undo-btn"
              onClick={() => {
                recordUxSignal("undoSaves");
                options?.onUndo?.();
                toast.dismiss(id);
              }}
            >
              <IconUndo size={16} />
              <span>{options?.undoLabel ?? "撤销"}</span>
            </button>
          )}
          <button
            type="button"
            className="btn btn-compact"
            aria-label="关闭通知"
            onClick={() => toast.dismiss(id)}
          >
            <IconClose size={16} />
          </button>
        </div>
      </div>
    ),
    { duration },
  );
}

export function dismissAllToasts(): void {
  toast.dismiss();
}

export function AppToaster({
  modalOpen,
}: {
  modalOpen: boolean;
}): ReactElement {
  useEffect(() => {
    if (modalOpen) {
      toast.dismiss();
    }
  }, [modalOpen]);

  return (
    <Toaster
      position="bottom-right"
      duration={DEFAULT_TOAST_DURATION_MS}
      visibleToasts={3}
      closeButton={false}
      richColors={false}
      expand={false}
      containerAriaLabel="操作反馈通知"
      toastOptions={{
        unstyled: true,
        classNames: {
          toast: "ws-sonner-item",
        },
      }}
    />
  );
}
