import {
  memo,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type FormEvent,
  type ReactElement,
  type RefObject,
} from "react";
import {
  IconAlert,
  IconCheck,
  IconChevronDown,
  IconClose,
  IconFolder,
  IconPlus,
  IconSendExternal,
  IconTrash,
} from "../components/Icons";
import { callBackendRpc, pickDeliverableFile, revealInFinder } from "../lib/bridge";
import type {
  AppSettings,
  FormulaQuoteExportReceipt,
  WatermarkDeliverableReceipt,
} from "../types";

export interface SalesDeliverablesDialogProps {
  dialogRef: RefObject<HTMLDialogElement | null>;
  open?: boolean;
  settings: AppSettings | null;
  defaultCustomerName?: string;
  onNotify?: (message: string) => void;
}

interface DraftQuoteRow {
  id: string;
  name: string;
  qty: string;
  unitPrice: string;
  note: string;
}

type DeliverableTab = "watermark" | "quote";

function formatMoney(val: number): string {
  if (!Number.isFinite(val)) return "0.00";
  return val.toLocaleString("zh-CN", {
    minimumFractionDigits: 2,
    maximumFractionDigits: 2,
  });
}

function formatFileSize(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

function createEmptyRow(seed: number): DraftQuoteRow {
  return {
    id: `row-${seed}-${Math.random().toString(36).slice(2, 6)}`,
    name: "",
    qty: "1",
    unitPrice: "",
    note: "",
  };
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
  const customerInputId = useId();
  const customerErrorId = useId();
  const currencySelectId = useId();
  const fxInputId = useId();
  const taxInputId = useId();
  const notesInputId = useId();

  const [activeTab, setActiveTab] = useState<DeliverableTab>("watermark");

  // Watermark state (never cleared on error)
  const [sourcePath, setSourcePath] = useState<string>("");
  const [recipientLabel, setRecipientLabel] = useState<string>("");
  const [wmBusy, setWmBusy] = useState<boolean>(false);
  const [wmError, setWmError] = useState<string | null>(null);
  const [wmReceipt, setWmReceipt] = useState<WatermarkDeliverableReceipt | null>(null);

  // Formula .xlsx Quote state (never cleared on error)
  const [customerName, setCustomerName] = useState<string>("");
  const [currency, setCurrency] = useState<"CNY" | "USD" | "EUR">("CNY");
  const [fxRateDraft, setFxRateDraft] = useState<string>("");
  const [taxPercentDraft, setTaxPercentDraft] = useState<string>("0");
  const [quoteNotes, setQuoteNotes] = useState<string>("");
  const [rows, setRows] = useState<DraftQuoteRow[]>(() => [createEmptyRow(1)]);
  const [quoteBusy, setQuoteBusy] = useState<boolean>(false);
  const [quoteError, setQuoteError] = useState<string | null>(null);
  const [quoteReceipt, setQuoteReceipt] = useState<FormulaQuoteExportReceipt | null>(null);

  const srcInputRef = useRef<HTMLInputElement | null>(null);
  const recipientInputRef = useRef<HTMLInputElement | null>(null);
  const customerInputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    if (!open) return;
    if (
      !fxRateDraft &&
      typeof settings?.usd_cny_rate === "number" &&
      Number.isFinite(settings.usd_cny_rate) &&
      settings.usd_cny_rate > 0
    ) {
      setFxRateDraft(String(settings.usd_cny_rate));
    }
    if (!customerName && defaultCustomerName.trim()) {
      setCustomerName(defaultCustomerName.trim());
    }
  }, [open, settings?.usd_cny_rate, defaultCustomerName, fxRateDraft, customerName]);

  const exportDirLabel =
    settings?.export_output_dir?.trim() || "~/Downloads/WeSlack-Exports";

  const quotePreview = useMemo(() => {
    let subtotal = 0;
    for (const r of rows) {
      const q = Number(r.qty);
      const p = Number(r.unitPrice);
      if (Number.isFinite(q) && q > 0 && Number.isFinite(p) && p >= 0) {
        subtotal += q * p;
      }
    }
    const taxPct = Number(taxPercentDraft);
    const safeTaxPct = Number.isFinite(taxPct) && taxPct >= 0 && taxPct <= 100 ? taxPct : 0;
    const tax = subtotal * (safeTaxPct / 100);
    const grand = subtotal + tax;
    const fx = Number(fxRateDraft);
    const validFx = Number.isFinite(fx) && fx > 0 ? fx : null;
    let convertedLabel: string | null = null;
    if (validFx && grand > 0) {
      if (currency === "CNY") {
        convertedLabel = `约 USD ${formatMoney(grand / validFx)}`;
      } else if (currency === "USD") {
        convertedLabel = `约 CNY ${formatMoney(grand * validFx)}`;
      }
    }
    return { subtotal, tax, grand, convertedLabel };
  }, [rows, taxPercentDraft, fxRateDraft, currency]);

  const handlePickSourceFile = async () => {
    setWmError(null);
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
      setWmReceipt(null);
      onNotify?.("已选中原件，接下来填写发给哪位客户即可生成水印副本。");
    }
  };

  const handleRunWatermark = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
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

    setWmBusy(true);
    const res = await callBackendRpc<WatermarkDeliverableReceipt>(
      "export_watermarked_deliverable",
      {
        source_path: cleanSrc,
        recipient_label: cleanRec,
      },
    );
    setWmBusy(false);

    if (!res.ok) {
      setWmError(`${res.error.message} ${res.error.hint || "请核对文件路径和导出目录后重试。"}`);
      return;
    }
    setWmReceipt(res.data);
    onNotify?.("已生成带水印副本（原件完好未改动），点击「在访达中显示」即可发送。");
  };

  const handleRevealOrOpen = async (targetPath: string, openFile: boolean) => {
    const res = await revealInFinder(targetPath, openFile);
    if (!res.ok) {
      onNotify?.(res.error || "未能打开目标位置，请先在设置中核对导出目录后重试。");
      return;
    }
    onNotify?.(res.hint || (openFile ? "已用默认应用打开文件" : "已在访达中定位该文件"));
  };

  const handleAddRow = () => {
    setRows((prev) => [...prev, createEmptyRow(prev.length + 1)]);
  };

  const handleRemoveRow = (id: string) => {
    setRows((prev) => (prev.length <= 1 ? prev : prev.filter((r) => r.id !== id)));
  };

  const handleUpdateRow = (
    id: string,
    field: "name" | "qty" | "unitPrice" | "note",
    value: string,
  ) => {
    setRows((prev) => prev.map((r) => (r.id === id ? { ...r, [field]: value } : r)));
  };

  const handleExportQuote = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    setQuoteError(null);
    const cleanCustomer = customerName.trim();
    if (!cleanCustomer) {
      setQuoteError("请先填写客户名称，再点击生成 Excel 报价单。");
      customerInputRef.current?.focus();
      return;
    }

    const parsedItems = [];
    for (let i = 0; i < rows.length; i += 1) {
      const r = rows[i];
      const name = r.name.trim();
      const qty = Number(r.qty);
      const unitPrice = Number(r.unitPrice);
      if (!name) {
        setQuoteError(`第 ${i + 1} 行还没填产品名称，请补全后再点生成。`);
        return;
      }
      if (!Number.isFinite(qty) || qty <= 0) {
        setQuoteError(`第 ${i + 1} 行「${name}」的数量需要大于 0，请检查后重试。`);
        return;
      }
      if (!Number.isFinite(unitPrice) || unitPrice < 0) {
        setQuoteError(`第 ${i + 1} 行「${name}」的单价不能为负数，请检查后重试。`);
        return;
      }
      parsedItems.push({
        name,
        qty,
        unit_price: unitPrice,
        note: r.note.trim() || undefined,
      });
    }

    const fxNum = Number(fxRateDraft.trim());
    const taxNum = Number(taxPercentDraft.trim());

    setQuoteBusy(true);
    const res = await callBackendRpc<FormulaQuoteExportReceipt>("export_formula_quote_xlsx", {
      customer_name: cleanCustomer,
      currency,
      usd_cny_rate: Number.isFinite(fxNum) && fxNum > 0 ? fxNum : undefined,
      tax_rate_percent: Number.isFinite(taxNum) && taxNum >= 0 && taxNum <= 100 ? taxNum : 0,
      notes: quoteNotes.trim() || undefined,
      items: parsedItems,
    });
    setQuoteBusy(false);

    if (!res.ok) {
      setQuoteError(
        `${res.error.message} ${res.error.hint || "请核对客户信息与导出目录后重试。"}`,
      );
      return;
    }
    setQuoteReceipt(res.data);
    onNotify?.("公式报价单已保存到导出目录，点击「打开报价单」即可直接核对。");
  };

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
          <div className="deliverables-tabs" role="tablist" aria-label="选择交付工具">
            <button
              id={wmTabId}
              type="button"
              role="tab"
              className="tab-btn"
              aria-selected={activeTab === "watermark"}
              aria-controls={wmPanelId}
              data-testid="deliverables-tab-watermark"
              onClick={() => setActiveTab("watermark")}
            >
              原件加水印
            </button>
            <button
              id={quoteTabId}
              type="button"
              role="tab"
              className="tab-btn"
              aria-selected={activeTab === "quote"}
              aria-controls={quotePanelId}
              data-testid="deliverables-tab-quote"
              onClick={() => setActiveTab("quote")}
            >
              公式报价单
            </button>
          </div>

          {activeTab === "watermark" && (
            <form
              id={wmPanelId}
              role="tabpanel"
              aria-labelledby={wmTabId}
              className="form-stack"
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
                    data-error={srcErrorId}
                    className="text-input mono"
                    placeholder="点右侧按钮选择文件，或粘贴本机文件路径"
                    value={sourcePath}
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
                <div id={srcErrorId} className="field-error">
                  <IconAlert size={16} />
                  <span>请先选择一张需要加水印的图片或 PDF 原件。</span>
                </div>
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
                  data-error={recipientErrorId}
                  className="text-input"
                  placeholder="例如：雪潮电器 张总 13800138000"
                  value={recipientLabel}
                  onChange={(e) => {
                    setRecipientLabel(e.target.value);
                    setWmError(null);
                  }}
                />
                <div id={recipientErrorId} className="field-error">
                  <IconAlert size={16} />
                  <span>请填写客户姓名或手机号，方便辨认外传来源。</span>
                </div>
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
                    水印文字：{wmReceipt.watermark_text}（{wmReceipt.format.toUpperCase()} ·{" "}
                    {formatFileSize(wmReceipt.output_bytes)}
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
                      <IconSendExternal size={16} />
                      <span>打开文件预览</span>
                    </button>
                  </div>
                  <details className="raw-details">
                    <summary className="raw-summary">查看原件未改动核验摘要</summary>
                    <span className="muted-copy mono">
                      原件指纹前后完全一致：{wmReceipt.source_sha256_before.slice(0, 16)}…
                    </span>
                  </details>
                </section>
              )}
            </form>
          )}

          {activeTab === "quote" && (
            <form
              id={quotePanelId}
              role="tabpanel"
              aria-labelledby={quoteTabId}
              className="form-stack"
              onSubmit={handleExportQuote}
              data-testid="formula-quote-panel"
            >
              <p className="field-hint">
                生成的 Excel 报价单内置实时可算公式（数量×单价、自动汇总、税额与汇率折算），只保存到导出目录（
                <span className="mono">{exportDirLabel}</span>）。
              </p>

              <div className="inline-form-grid">
                <div className="field-group">
                  <label htmlFor={customerInputId} className="field-label">
                    客户名称
                  </label>
                  <input
                    ref={customerInputRef}
                    id={customerInputId}
                    type="text"
                    required
                    data-error={customerErrorId}
                    className="text-input"
                    placeholder="例如：北美五金-张总"
                    value={customerName}
                    onChange={(e) => {
                      setCustomerName(e.target.value);
                      setQuoteError(null);
                    }}
                  />
                  <div id={customerErrorId} className="field-error">
                    <IconAlert size={16} />
                    <span>请先填写客户名称。</span>
                  </div>
                </div>

                <div className="field-group">
                  <label htmlFor={currencySelectId} className="field-label">
                    报价币种
                  </label>
                  <div className="select-wrap">
                    <select
                      id={currencySelectId}
                      className="select-control"
                      value={currency}
                      onChange={(e) => setCurrency(e.target.value as "CNY" | "USD" | "EUR")}
                    >
                      <option value="CNY">人民币（CNY）</option>
                      <option value="USD">美元（USD）</option>
                      <option value="EUR">欧元（EUR）</option>
                    </select>
                    <IconChevronDown size={16} className="select-chevron" />
                  </div>
                </div>
              </div>

              <div className="inline-form-grid">
                <div className="field-group">
                  <label htmlFor={fxInputId} className="field-label">
                    美元汇率（自动带入设置，留空不折算）
                  </label>
                  <input
                    id={fxInputId}
                    type="number"
                    min={0.01}
                    max={100}
                    step="0.01"
                    className="text-input mono"
                    placeholder="例如 7.25"
                    value={fxRateDraft}
                    onChange={(e) => setFxRateDraft(e.target.value)}
                  />
                </div>

                <div className="field-group">
                  <label htmlFor={taxInputId} className="field-label">
                    税率（%，默认 0 不加税）
                  </label>
                  <input
                    id={taxInputId}
                    type="number"
                    min={0}
                    max={100}
                    step="0.1"
                    className="text-input mono"
                    placeholder="0"
                    value={taxPercentDraft}
                    onChange={(e) => setTaxPercentDraft(e.target.value)}
                  />
                </div>
              </div>

              <div className="field-group">
                <div className="card-header">
                  <span className="field-label">产品明细（共 {rows.length} 项）</span>
                  <button
                    type="button"
                    className="btn btn-compact"
                    data-testid="quote-add-row-btn"
                    onClick={handleAddRow}
                  >
                    <IconPlus size={16} />
                    <span>添加一行产品</span>
                  </button>
                </div>

                {rows.map((row, idx) => {
                  const rowSub =
                    (Number.isFinite(Number(row.qty)) ? Number(row.qty) : 0) *
                    (Number.isFinite(Number(row.unitPrice)) ? Number(row.unitPrice) : 0);
                  return (
                    <div key={row.id} className="quote-item-card" data-testid={`quote-row-${idx}`}>
                      <div className="card-header">
                        <span className="muted-copy">
                          第 {idx + 1} 项 · 预计小计 {currency} {formatMoney(Math.max(0, rowSub))}
                        </span>
                        {rows.length > 1 && (
                          <button
                            type="button"
                            className="btn btn-compact"
                            aria-label={`删除第 ${idx + 1} 行产品`}
                            onClick={() => handleRemoveRow(row.id)}
                          >
                            <IconTrash size={16} />
                            <span>删除</span>
                          </button>
                        )}
                      </div>
                      <div className="quote-item-grid">
                        <input
                          type="text"
                          required
                          className="text-input"
                          aria-label={`第 ${idx + 1} 项产品名称`}
                          placeholder="品名 / 规格（必填）"
                          value={row.name}
                          onChange={(e) => handleUpdateRow(row.id, "name", e.target.value)}
                        />
                        <input
                          type="number"
                          min={0.01}
                          step="any"
                          required
                          className="text-input mono"
                          aria-label={`第 ${idx + 1} 项数量`}
                          placeholder="数量"
                          value={row.qty}
                          onChange={(e) => handleUpdateRow(row.id, "qty", e.target.value)}
                        />
                        <input
                          type="number"
                          min={0}
                          step="any"
                          required
                          className="text-input mono"
                          aria-label={`第 ${idx + 1} 项单价`}
                          placeholder={`单价 (${currency})`}
                          value={row.unitPrice}
                          onChange={(e) => handleUpdateRow(row.id, "unitPrice", e.target.value)}
                        />
                        <input
                          type="text"
                          className="text-input"
                          aria-label={`第 ${idx + 1} 项备注`}
                          placeholder="备注（选填，如交期/包装）"
                          value={row.note}
                          onChange={(e) => handleUpdateRow(row.id, "note", e.target.value)}
                        />
                      </div>
                    </div>
                  );
                })}
              </div>

              <div className="field-group">
                <label htmlFor={notesInputId} className="field-label">
                  报价说明 / 交期条款（选填）
                </label>
                <input
                  id={notesInputId}
                  type="text"
                  className="text-input"
                  placeholder="例如：报价有效期 15 天，款到后 7 个工作日发货"
                  value={quoteNotes}
                  onChange={(e) => setQuoteNotes(e.target.value)}
                />
              </div>

              <div className="quote-summary-strip" aria-live="polite">
                <span className="field-label">
                  实时试算合计：{currency} {formatMoney(quotePreview.grand)}
                </span>
                <span className="muted-copy mono">
                  小计 {formatMoney(quotePreview.subtotal)}
                  {quotePreview.tax > 0 ? ` + 税额 ${formatMoney(quotePreview.tax)}` : ""}
                  {quotePreview.convertedLabel ? ` · ${quotePreview.convertedLabel}` : ""}
                </span>
              </div>

              {quoteError && (
                <div className="status-banner status-banner-error" role="alert">
                  <div className="banner-title-row">
                    <IconAlert size={16} />
                    <span>暂时没能生成报价单</span>
                  </div>
                  <p className="body-copy">{quoteError}</p>
                </div>
              )}

              <div className="deliverable-actions">
                <button
                  type="submit"
                  className="btn btn-primary"
                  data-testid="quote-submit-btn"
                  disabled={quoteBusy}
                >
                  <IconCheck size={16} />
                  <span>{quoteBusy ? "正在生成 Excel 报价单…" : "一键生成 Excel 报价单"}</span>
                </button>
              </div>

              {quoteReceipt && (
                <section
                  className="status-banner status-banner-success"
                  aria-live="polite"
                  data-testid="quote-result-card"
                >
                  <div className="banner-title-row">
                    <IconCheck size={16} />
                    <span>含自动汇总公式 · 已保存到导出目录</span>
                  </div>
                  <p className="body-copy">
                    {quoteReceipt.customer_name} · 共 {quoteReceipt.item_count} 项产品 · 合计{" "}
                    {quoteReceipt.currency} {formatMoney(quoteReceipt.grand_total)}
                    {quoteReceipt.converted_currency && quoteReceipt.converted_total != null
                      ? `（折合 ${quoteReceipt.converted_currency} ${formatMoney(quoteReceipt.converted_total)}）`
                      : ""}
                    · 内含 {quoteReceipt.formula_count} 条实时公式
                  </p>
                  {quoteReceipt.template_used && (
                    <p className="muted-copy">已只读参考模板夹命名，原模板完好未改动。</p>
                  )}
                  <p className="muted-copy mono">{quoteReceipt.output_path}</p>
                  <div className="deliverable-actions">
                    <button
                      type="button"
                      className="btn btn-compact"
                      data-testid="quote-open-file-btn"
                      onClick={() => void handleRevealOrOpen(quoteReceipt.output_path, true)}
                    >
                      <IconSendExternal size={16} />
                      <span>打开报价单</span>
                    </button>
                    <button
                      type="button"
                      className="btn btn-compact"
                      data-testid="quote-reveal-finder-btn"
                      onClick={() => void handleRevealOrOpen(quoteReceipt.output_path, false)}
                    >
                      <IconFolder size={16} />
                      <span>在访达中显示</span>
                    </button>
                  </div>
                </section>
              )}
            </form>
          )}
        </div>
      )}
    </dialog>
  );
});
