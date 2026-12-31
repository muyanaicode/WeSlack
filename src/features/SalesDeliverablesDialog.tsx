import {
  memo,
  useCallback,
  useEffect,
  useId,
  useRef,
  useState,
  type FormEvent,
  type KeyboardEvent,
  type ReactElement,
  type RefObject,
} from "react";
import { IconAlert, IconCheck, IconClose, IconFile, IconFolder } from "../components/Icons";
import { callBackendRpc, pickDeliverableFile, revealInFinder } from "../lib/bridge";
import type { AppSettings, WatermarkDeliverableReceipt } from "../types";
import { FormulaQuoteExportPanel } from "./FormulaQuoteExportPanel";

export interface SalesDeliverablesDialogProps {
  dialogRef: RefObject<HTMLDialogElement | null>;
  open?: boolean;
  settings: AppSettings | null;
  defaultCustomerName?: string;
  onNotify?: (message: string) => void;
}

type DeliverableTab = "watermark" | "quote";

function formatFileSize(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

export const SalesDeliverablesDialog = memo(function SalesDeliverablesDialog({
  dialogRef,
  open = false,
  settings,
  defaultCustomerName = "",
  onNotify,
}: SalesDeliverablesDialogProps): ReactElement {
  const titleId = useId();
  const wmTabId = useId();
  const quoteTabId = useId();
  const wmPanelId = useId();
  const quotePanelId = useId();
  const srcInputId = useId();
  const srcErrorId = useId();
  const recipientInputId = useId();
  const recipientErrorId = useId();

  const [activeTab, setActiveTab] = useState<DeliverableTab>("watermark");
  const [openSignal, setOpenSignal] = useState<number>(0);

  // Watermark state (never cleared on error)
  const [sourcePath, setSourcePath] = useState<string>("");
  const [recipientLabel, setRecipientLabel] = useState<string>("");
  const [wmTouched, setWmTouched] = useState<{ src: boolean; recipient: boolean }>({
    src: false,
    recipient: false,
  });
  const [wmSubmitted, setWmSubmitted] = useState<boolean>(false);
  const [wmBusy, setWmBusy] = useState<boolean>(false);
  const [wmError, setWmError] = useState<string | null>(null);
  const [wmReceipt, setWmReceipt] = useState<WatermarkDeliverableReceipt | null>(null);

  const wasOpenRef = useRef<boolean>(false);
  const wmInFlightRef = useRef<boolean>(false);
  const wmTabRef = useRef<HTMLButtonElement | null>(null);
  const quoteTabRef = useRef<HTMLButtonElement | null>(null);
  const srcInputRef = useRef<HTMLInputElement | null>(null);
  const recipientInputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    const justOpened = open && !wasOpenRef.current;
    wasOpenRef.current = open;
    if (justOpened) {
      setOpenSignal((n) => n + 1);
    }
  }, [open]);

  const exportDirLabel =
    settings?.export_output_dir?.trim() || "~/Downloads/WeSlack-Exports";
  const showSrcError = (wmSubmitted || wmTouched.src) && !sourcePath.trim();
  const showRecipientError = (wmSubmitted || wmTouched.recipient) && !recipientLabel.trim();

  const handleTabKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key === "ArrowLeft" || e.key === "ArrowRight" || e.key === "Home" || e.key === "End") {
      e.preventDefault();
      const next: DeliverableTab =
        e.key === "Home"
          ? "watermark"
          : e.key === "End"
            ? "quote"
            : activeTab === "watermark"
              ? "quote"
              : "watermark";
      setActiveTab(next);
      if (next === "watermark") wmTabRef.current?.focus();
      else quoteTabRef.current?.focus();
    }
  };

  const handlePickSourceFile = async () => {
    if (wmInFlightRef.current) return;
    setWmError(null);
    try {
      const res = await pickDeliverableFile("选择要加水印的图片或 PDF 原件（绝不改动原件）");
      if (!res.supported) {
        onNotify?.("网页预览模式可直接粘贴原件路径；在桌面版点此可弹出系统文件窗口。");
        srcInputRef.current?.focus();
        return;
      }
      if (res.error) {
        setWmError(`${res.error} 请重试或直接粘贴原件路径。`);
        return;
      }
      if (res.path) {
        setSourcePath(res.path);
        setWmTouched((prev) => ({ ...prev, src: true }));
        setWmReceipt(null);
        onNotify?.("已选中原件，接下来填写发给哪位客户即可生成水印副本。");
      }
    } catch (err) {
      console.error("[SalesDeliverablesDialog] pickDeliverableFile failed:", err);
      setWmError("打开文件选择窗口时发生意外中断，请重试或直接粘贴原件路径。");
    }
  };

  const handleRunWatermark = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    if (wmInFlightRef.current) return;
    setWmSubmitted(true);
    setWmError(null);
    const cleanSrc = sourcePath.trim();
    const cleanRec = recipientLabel.trim();
    if (!cleanSrc) {
      setWmError("请先点击「选择图片或文档」选中原件文件，再点生成。");
      srcInputRef.current?.focus();
      return;
    }
    if (!cleanRec) {
      setWmError("请先填写发给哪位客户（客户姓名或手机号），再点生成。");
      recipientInputRef.current?.focus();
      return;
    }

    wmInFlightRef.current = true;
    setWmBusy(true);
    try {
      const res = await callBackendRpc<WatermarkDeliverableReceipt>(
        "export_watermarked_deliverable",
        { source_path: cleanSrc, recipient_label: cleanRec },
      );
      if (!res.ok) {
        setWmError(
          `${res.error.message} ${res.error.hint || "请核对文件路径和导出目录后重试。"}`,
        );
        return;
      }
      setWmReceipt(res.data);
      onNotify?.("已生成带水印副本（原件完好未改动），可打开预览或拖入微信。");
    } catch (err) {
      console.error("[SalesDeliverablesDialog] export_watermarked_deliverable failed:", err);
      setWmError("生成带水印副本时发生意外中断，请检查原件路径与导出目录后重试。");
    } finally {
      wmInFlightRef.current = false;
      setWmBusy(false);
    }
  };

  const handleRevealOrOpen = useCallback(
    async (targetPath: string, openFile: boolean) => {
      try {
        const res = await revealInFinder(targetPath, openFile);
        if (!res.ok) {
          onNotify?.(res.error || "未能打开目标位置，请先在设置中核对导出目录后重试。");
          return;
        }
        onNotify?.(res.hint || (openFile ? "已用默认应用打开文件" : "已在访达中定位该文件"));
      } catch (err) {
        console.error("[SalesDeliverablesDialog] revealInFinder failed:", err);
        onNotify?.("打开目标位置失败，请核对导出目录后重试。");
      }
    },
    [onNotify],
  );

  return (
    <dialog
      ref={dialogRef}
      className="modal-sheet deliverables-dialog"
      closedby="any"
      aria-labelledby={titleId}
      data-testid="sales-deliverables-dialog"
    >
      <div className="modal-header">
        <h2 id={titleId} className="modal-title">
          做报价单与原件加水印
        </h2>
        <button
          type="button"
          className="btn btn-compact"
          aria-label="关闭做报价单与加水印窗口"
          onClick={() => dialogRef.current?.close()}
        >
          <IconClose size={16} />
        </button>
      </div>

      {open && (
        <div className="modal-body">
          <div
            className="deliverables-tabs"
            role="tablist"
            aria-label="选择交付工具"
            onKeyDown={handleTabKeyDown}
          >
            <button
              ref={wmTabRef}
              id={wmTabId}
              type="button"
              role="tab"
              className="tab-btn"
              tabIndex={activeTab === "watermark" ? 0 : -1}
              aria-selected={activeTab === "watermark"}
              aria-controls={wmPanelId}
              data-testid="deliverables-tab-watermark"
              onClick={() => setActiveTab("watermark")}
            >
              原件加水印
            </button>
            <button
              ref={quoteTabRef}
              id={quoteTabId}
              type="button"
              role="tab"
              className="tab-btn"
              tabIndex={activeTab === "quote" ? 0 : -1}
              aria-selected={activeTab === "quote"}
              aria-controls={quotePanelId}
              data-testid="deliverables-tab-quote"
              onClick={() => setActiveTab("quote")}
            >
              公式报价单
            </button>
          </div>

          <form
            id={wmPanelId}
            role="tabpanel"
            aria-labelledby={wmTabId}
            hidden={activeTab !== "watermark"}
            className="form-stack"
            noValidate
            onSubmit={handleRunWatermark}
            data-testid="watermark-panel"
          >
              <p className="field-hint">
                给图纸、截图或报价文档印上客户专属水印；原件绝对只读不改，新副本只保存到导出目录（
                <span className="mono">{exportDirLabel}</span>）。
              </p>

              <div className="field-group">
                <label htmlFor={srcInputId} className="field-label">
                  第一步：选择原件文件（支持 PNG / JPG / WebP 图片或 PDF）
                </label>
                <div className="path-picker-row">
                  <input
                    ref={srcInputRef}
                    id={srcInputId}
                    type="text"
                    required
                    aria-invalid={showSrcError ? "true" : "false"}
                    aria-describedby={showSrcError ? srcErrorId : undefined}
                    className="text-input mono"
                    placeholder="点右侧按钮选择文件，或粘贴本机文件路径"
                    value={sourcePath}
                    onBlur={() => setWmTouched((prev) => ({ ...prev, src: true }))}
                    onChange={(e) => {
                      setSourcePath(e.target.value);
                      setWmError(null);
                    }}
                  />
                  <button
                    type="button"
                    className="btn btn-compact"
                    data-testid="watermark-pick-file-btn"
                    disabled={wmBusy}
                    onClick={() => void handlePickSourceFile()}
                  >
                    <IconFolder size={16} />
                    <span>选择图片或文档</span>
                  </button>
                </div>
                {showSrcError && (
                  <div id={srcErrorId} className="field-error field-error-visible">
                    <IconAlert size={16} />
                    <span>请先选择一张需要加水印的图片或 PDF 原件。</span>
                  </div>
                )}
              </div>

              <div className="field-group">
                <label htmlFor={recipientInputId} className="field-label">
                  第二步：发给哪位客户（客户姓名 / 手机号，将斜铺印在画面中央）
                </label>
                <input
                  ref={recipientInputRef}
                  id={recipientInputId}
                  type="text"
                  required
                  maxLength={120}
                  aria-invalid={showRecipientError ? "true" : "false"}
                  aria-describedby={showRecipientError ? recipientErrorId : undefined}
                  className="text-input"
                  placeholder="例如：雪潮电器 张总 13800138000"
                  value={recipientLabel}
                  onBlur={() => setWmTouched((prev) => ({ ...prev, recipient: true }))}
                  onChange={(e) => {
                    setRecipientLabel(e.target.value);
                    setWmError(null);
                  }}
                />
                {showRecipientError && (
                  <div id={recipientErrorId} className="field-error field-error-visible">
                    <IconAlert size={16} />
                    <span>请填写客户姓名或手机号，方便辨认外传来源。</span>
                  </div>
                )}
              </div>

              {wmError && (
                <div className="status-banner status-banner-error" role="alert">
                  <div className="banner-title-row">
                    <IconAlert size={16} />
                    <span>暂时没能生成水印副本</span>
                  </div>
                  <p className="body-copy">{wmError}</p>
                </div>
              )}

              <div className="deliverable-actions">
                <button
                  type="submit"
                  className="btn btn-primary"
                  data-testid="watermark-submit-btn"
                  disabled={wmBusy}
                >
                  <IconCheck size={16} />
                  <span>{wmBusy ? "正在生成水印副本…" : "生成带水印副本"}</span>
                </button>
              </div>

              {wmReceipt && (
                <section
                  className="status-banner status-banner-success"
                  aria-live="polite"
                  data-testid="watermark-result-card"
                >
                  <div className="banner-title-row">
                    <IconCheck size={16} />
                    <span>原件完好未改动 · 已保存到导出目录</span>
                  </div>
                  <p className="body-copy">
                    已保存副本，可打开预览或拖入微信 · 水印：{wmReceipt.watermark_text}（
                    {wmReceipt.format.toUpperCase()} · {formatFileSize(wmReceipt.output_bytes)}
                    {wmReceipt.pages ? ` · 共 ${wmReceipt.pages} 页` : ""}）
                  </p>
                  <p className="muted-copy mono">{wmReceipt.output_path}</p>
                  <div className="deliverable-actions">
                    <button
                      type="button"
                      className="btn btn-compact"
                      data-testid="watermark-reveal-btn"
                      onClick={() => void handleRevealOrOpen(wmReceipt.output_path, false)}
                    >
                      <IconFolder size={16} />
                      <span>在访达中显示</span>
                    </button>
                    <button
                      type="button"
                      className="btn btn-compact"
                      data-testid="watermark-open-btn"
                      onClick={() => void handleRevealOrOpen(wmReceipt.output_path, true)}
                    >
                      <IconFile size={16} />
                      <span>打开文件预览</span>
                    </button>
                  </div>
                  <details className="raw-details">
                    <summary className="raw-summary">查看原件未改动核验摘要</summary>
                    <span className="muted-copy mono">
                      原件处理前指纹：{wmReceipt.source_sha256_before.slice(0, 16)}… · 处理后指纹：
                      {wmReceipt.source_sha256_after.slice(0, 16)}…（前后完全一致）
                    </span>
                  </details>
                </section>
              )}
            </form>

          <FormulaQuoteExportPanel
            panelId={quotePanelId}
            tabId={quoteTabId}
            hidden={activeTab !== "quote"}
            exportDirLabel={exportDirLabel}
            defaultFxRate={settings?.usd_cny_rate}
            defaultCustomerName={defaultCustomerName}
            openSignal={openSignal}
            onRevealOrOpen={handleRevealOrOpen}
            onNotify={onNotify}
          />
        </div>
      )}
    </dialog>
  );
});
