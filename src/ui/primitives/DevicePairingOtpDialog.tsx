import { useEffect, useId, useState, type ReactElement, type RefObject } from "react";
import { OTPInput, REGEXP_ONLY_DIGITS, type SlotProps } from "input-otp";
import { IconClose, IconLock } from "../../components/Icons";
import { attachDialogEnhancements } from "../../lib/modernWebEnhancements";

function OtpSlot({ char, hasFakeCaret, isActive }: SlotProps): ReactElement {
  return (
    <div
      className={`ws-otp-slot mono ${isActive ? "is-active" : ""}`}
      aria-hidden="true"
    >
      <span>{char ?? ""}</span>
      {hasFakeCaret && <span className="ws-otp-caret" />}
    </div>
  );
}

export function DevicePairingOtpDialog({
  dialogRef,
  open,
  onVerified,
}: {
  dialogRef: RefObject<HTMLDialogElement | null>;
  open?: boolean;
  onVerified: (code: string) => void;
}): ReactElement {
  const titleId = useId();
  const [code, setCode] = useState("");
  const [errorText, setErrorText] = useState("");
  const [internalOpen, setInternalOpen] = useState(false);
  const isOpen = open ?? internalOpen;

  useEffect(() => {
    const dialog = dialogRef.current;
    const cleanup = attachDialogEnhancements(dialog);
    if (!dialog) return cleanup;
    setInternalOpen(dialog.open);
    const observer = new MutationObserver(() => setInternalOpen(dialog.open));
    observer.observe(dialog, { attributes: true, attributeFilter: ["open"] });
    const onClose = () => {
      setInternalOpen(false);
      setCode("");
      setErrorText("");
    };
    dialog.addEventListener("close", onClose);
    return () => {
      observer.disconnect();
      dialog.removeEventListener("close", onClose);
      cleanup();
    };
  }, [dialogRef]);

  const handleVerify = (rawValue?: string) => {
    const candidate = (rawValue ?? code).trim();
    if (!/^\d{6}$/.test(candidate)) {
      setErrorText("请输入完整的 6 位数字配对码后再确认。");
      return;
    }
    setErrorText("");
    onVerified(candidate);
    dialogRef.current?.close();
  };

  return (
    <dialog
      ref={dialogRef}
      className="modal-sheet ws-otp-dialog"
      closedby="any"
      aria-labelledby={titleId}
      data-testid="device-pairing-otp-dialog"
    >
      {isOpen && (
        <>
          <div className="modal-header">
            <div className="topbar-row">
              <IconLock size={16} />
              <h2 id={titleId} className="modal-title">
                设备配对与本地口令验证
              </h2>
            </div>
            <button
              type="button"
              className="btn btn-compact"
              aria-label="关闭配对弹窗"
              onClick={() => dialogRef.current?.close()}
            >
              <IconClose size={16} />
            </button>
          </div>

          <div className="modal-body">
            <p className="body-copy">
              输入手机伴侣或本机外设屏幕显示的 6 位数字验证码。验证过程完全在本机完成，不会上传任何聊天内容。
            </p>

            <div className="ws-otp-container">
              <OTPInput
                maxLength={6}
                pattern={REGEXP_ONLY_DIGITS}
                inputMode="numeric"
                autoComplete="one-time-code"
                aria-label="6 位数字配对码"
                value={code}
                onChange={(next) => {
                  setCode(next);
                  if (errorText) setErrorText("");
                }}
                onComplete={(filled) => handleVerify(filled)}
                containerClassName="ws-otp-root"
                render={({ slots }) => (
                  <div className="ws-otp-group">
                    {slots.map((slot, idx) => (
                      <OtpSlot key={idx} {...slot} />
                    ))}
                  </div>
                )}
              />
            </div>

            {errorText && (
              <p className="ws-dropzone-error" role="alert">
                {errorText}
              </p>
            )}

            <p className="muted-copy">提示：可直接粘贴 6 位数字；完成后会自动提交核验。</p>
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
              className="btn btn-primary"
              disabled={code.length !== 6}
              onClick={() => handleVerify()}
            >
              确认配对
            </button>
          </div>
        </>
      )}
    </dialog>
  );
}
