import {
  memo,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type FormEvent,
  type ReactElement,
} from "react";
import {
  IconAlert,
  IconCheck,
  IconChevronDown,
  IconClose,
  IconFolder,
  IconPlus,
  IconTrash,
} from "../components/Icons";
import { callBackendRpc, pickXlsxTemplateFile } from "../lib/bridge";
import type { FormulaQuoteExportReceipt } from "../types";

export interface FormulaQuoteExportPanelProps {
  panelId: string;
  tabId: string;
  hidden?: boolean;
  exportDirLabel: string;
  defaultFxRate?: number | null;
  defaultCustomerName?: string;
  openSignal: number;
  onRevealOrOpen: (targetPath: string, openFile: boolean) => Promise<void>;
  onNotify?: (message: string) => void;
}

interface DraftQuoteRow {
  id: string;
  name: string;
  qty: string;
  unitPrice: string;
  note: string;
}

function formatMoney(val: number): string {
  if (!Number.isFinite(val)) return "0.00";
  return val.toLocaleString("zh-CN", {
    minimumFractionDigits: 2,
    maximumFractionDigits: 2,
  });
}

function createEmptyRow(id: string): DraftQuoteRow {
  return { id, name: "", qty: "1", unitPrice: "", note: "" };
}

function extractFileName(rawPath: string): string {
  const clean = rawPath.trim().replace(/[\\/]+$/, "");
  if (!clean) return "";
  const segments = clean.split(/[\\/]/);
  return segments[segments.length - 1] || clean;
}

export const FormulaQuoteExportPanel = memo(function FormulaQuoteExportPanel({
  panelId,
  tabId,
  hidden = false,
  exportDirLabel,
  defaultFxRate = null,
  defaultCustomerName = "",
  openSignal,
  onRevealOrOpen,
  onNotify,
}: FormulaQuoteExportPanelProps): ReactElement {
  const customerInputId = useId();
  const customerErrorId = useId();
  const currencySelectId = useId();
  const fxInputId = useId();
  const taxInputId = useId();
  const templateInputId = useId();
  const templateHintId = useId();
  const notesInputId = useId();

  const [customerName, setCustomerName] = useState<string>("");
  const [customerTouched, setCustomerTouched] = useState<boolean>(false);
  const [quoteSubmitted, setQuoteSubmitted] = useState<boolean>(false);
  const [currency, setCurrency] = useState<"CNY" | "USD" | "EUR">("CNY");
  const [fxRateDraft, setFxRateDraft] = useState<string>("");
  const [taxPercentDraft, setTaxPercentDraft] = useState<string>("0");
  const [customTemplatePath, setCustomTemplatePath] = useState<string>("");
  const [lastSubmittedTemplatePath, setLastSubmittedTemplatePath] = useState<string>("");
  const [pickingTemplate, setPickingTemplate] = useState<boolean>(false);
  const [quoteNotes, setQuoteNotes] = useState<string>("");
  const [rows, setRows] = useState<DraftQuoteRow[]>(() => [createEmptyRow("row-1")]);
  const [quoteBusy, setQuoteBusy] = useState<boolean>(false);
  const [quoteError, setQuoteError] = useState<string | null>(null);
  const [quoteReceipt, setQuoteReceipt] = useState<FormulaQuoteExportReceipt | null>(null);

  const nextRowIdRef = useRef<number>(2);
  const lastSeedSignalRef = useRef<number>(0);
  const quoteInFlightRef = useRef<boolean>(false);
  const pickingTemplateRef = useRef<boolean>(false);
  const customerInputRef = useRef<HTMLInputElement | null>(null);
  const templateInputRef = useRef<HTMLInputElement | null>(null);

  // 仅在弹窗新打开（openSignal 递增）时回填默认汇率与客户名，绝不覆盖用户主动清空的操作
  useEffect(() => {
    if (openSignal === 0 || openSignal === lastSeedSignalRef.current) return;
    lastSeedSignalRef.current = openSignal;
    if (typeof defaultFxRate === "number" && Number.isFinite(defaultFxRate) && defaultFxRate > 0) {
      setFxRateDraft((prev) => (prev.trim() ? prev : String(defaultFxRate)));
    }
    const cleanDefault = defaultCustomerName.trim();
    if (cleanDefault) {
      setCustomerName((prev) => (prev.trim() ? prev : cleanDefault));
    }
  }, [openSignal, defaultFxRate, defaultCustomerName]);

  const showCustomerError = (quoteSubmitted || customerTouched) && !customerName.trim();

  const quotePreview = useMemo(() => {
    let subtotal = 0;
    for (const r of rows) {
      const q = Number(r.qty);
      const p = Number(r.unitPrice);
      if (Number.isFinite(q) && q > 0 && Number.isFinite(p) && p >= 0) {
        const line = q * p;
        if (Number.isFinite(line)) subtotal += line;
      }
    }
    const taxPct = Number(taxPercentDraft);
    const safeTaxPct = Number.isFinite(taxPct) && taxPct >= 0 && taxPct <= 100 ? taxPct : 0;
    const tax = subtotal * (safeTaxPct / 100);
    const grand = subtotal + tax;
    const fx = Number(fxRateDraft);
    const validFx = Number.isFinite(fx) && fx > 0 ? fx : null;
    let convertedLabel: string | null = null;
    if (validFx && Number.isFinite(grand) && grand > 0) {
      if (currency === "CNY") convertedLabel = `约 USD ${formatMoney(grand / validFx)}`;
      else if (currency === "USD") convertedLabel = `约 CNY ${formatMoney(grand * validFx)}`;
    }
    return { subtotal, tax, grand, convertedLabel };
  }, [rows, taxPercentDraft, fxRateDraft, currency]);

  const handleAddRow = () => {
    const nextId = `row-${nextRowIdRef.current}`;
    nextRowIdRef.current += 1;
    setRows((prev) => [...prev, createEmptyRow(nextId)]);
    setQuoteReceipt(null);
  };

  const handleRemoveRow = (id: string) => {
    setRows((prev) => (prev.length <= 1 ? prev : prev.filter((r) => r.id !== id)));
    setQuoteReceipt(null);
  };

  const handleUpdateRow = (
    id: string,
    field: "name" | "qty" | "unitPrice" | "note",
    value: string,
  ) => {
    setRows((prev) => prev.map((r) => (r.id === id ? { ...r, [field]: value } : r)));
    setQuoteError(null);
    setQuoteReceipt(null);
  };

  const handlePickTemplateFile = async () => {
    if (pickingTemplateRef.current || quoteInFlightRef.current) return;
    pickingTemplateRef.current = true;
    setPickingTemplate(true);
    let shouldFocusTemplateInput = false;
    try {
      const res = await pickXlsxTemplateFile(
        "请选择公司报价模板或客户 Excel 询价表（只读，绝不改动原件）",
      );
      if (quoteInFlightRef.current) {
        onNotify?.("当前正在生成报价单，此次选择的模板未覆盖，请待生成完成后重试。");
        return;
      }
      if (!res.supported) {
        setQuoteError(null);
        onNotify?.("当前环境暂不支持打开系统文件选择窗口，可直接粘贴 Excel 模板路径。");
        shouldFocusTemplateInput = true;
        return;
      }
      if (res.error) {
        setQuoteReceipt(null);
        setLastSubmittedTemplatePath("");
        setQuoteError("未能打开系统文件选择窗口，请重试或直接粘贴 Excel 模板文件路径。");
        shouldFocusTemplateInput = true;
        return;
      }
      if (res.path) {
        const picked = res.path.trim();
        if (!picked.toLowerCase().endsWith(".xlsx")) {
          setQuoteReceipt(null);
          setLastSubmittedTemplatePath("");
          setQuoteError("请选择标准 Excel 模板文件（.xlsx）后重试。");
          shouldFocusTemplateInput = true;
          return;
        }
        setQuoteError(null);
        setCustomTemplatePath(picked);
        setQuoteReceipt(null);
        setLastSubmittedTemplatePath("");
        shouldFocusTemplateInput = true;
        onNotify?.("已选择 Excel 模板，补全明细后点下方按钮即可尝试套用生成。");
      }
    } catch (err) {
      console.error("[FormulaQuoteExportPanel] pickXlsxTemplateFile failed:", err);
      setQuoteReceipt(null);
      setLastSubmittedTemplatePath("");
      setQuoteError("打开模板选择窗口时发生意外中断，请重试或直接粘贴 Excel 模板路径。");
    } finally {
      pickingTemplateRef.current = false;
      setPickingTemplate(false);
      if (shouldFocusTemplateInput) {
        window.setTimeout(() => {
          templateInputRef.current?.focus();
        }, 0);
      }
    }
  };

  const handleClearTemplate = () => {
    if (quoteInFlightRef.current || pickingTemplateRef.current) return;
    setCustomTemplatePath("");
    setLastSubmittedTemplatePath("");
    setQuoteError(null);
    setQuoteReceipt(null);
  };

  const handleExportQuote = async (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    if (quoteInFlightRef.current || pickingTemplateRef.current) return;
    setQuoteSubmitted(true);
    setQuoteError(null);
    setQuoteReceipt(null);
    setLastSubmittedTemplatePath("");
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
      const qtyRaw = r.qty.trim();
      const unitPriceRaw = r.unitPrice.trim();
      const qty = Number(qtyRaw);
      const unitPrice = Number(unitPriceRaw);
      if (!name) {
        setQuoteError(`第 ${i + 1} 行还没填产品名称，请补全后再点生成。`);
        return;
      }
      if (!qtyRaw || !Number.isFinite(qty) || qty <= 0) {
        setQuoteError(`第 ${i + 1} 行「${name}」的数量需要大于 0，请检查后重试。`);
        return;
      }
      if (!unitPriceRaw || !Number.isFinite(unitPrice) || unitPrice < 0) {
        setQuoteError(`第 ${i + 1} 行「${name}」的单价未填写或不能为负数，请补全后再试。`);
        return;
      }
      parsedItems.push({ name, qty, unit_price: unitPrice, note: r.note.trim() || undefined });
    }

    const fxRaw = fxRateDraft.trim();
    const fxNum = fxRaw === "" ? NaN : Number(fxRaw);
    if (fxRaw !== "" && (!Number.isFinite(fxNum) || fxNum <= 0 || fxNum > 1000)) {
      setQuoteError("美元汇率需填写大于 0 的有效数字（或留空不折算）。");
      return;
    }

    const taxRaw = taxPercentDraft.trim();
    const taxNum = taxRaw === "" ? 0 : Number(taxRaw);
    if (!Number.isFinite(taxNum) || taxNum < 0 || taxNum > 100) {
      setQuoteError("税率需在 0% 到 100% 之间，请检查后重试。");
      return;
    }

    const cleanTemplatePath = customTemplatePath.trim();
    if (cleanTemplatePath && !cleanTemplatePath.toLowerCase().endsWith(".xlsx")) {
      setQuoteError("模板文件仅支持 .xlsx 格式，请重新选择或清空后再试。");
      templateInputRef.current?.focus();
      return;
    }

    quoteInFlightRef.current = true;
    setQuoteBusy(true);
    try {
      const res = await callBackendRpc<FormulaQuoteExportReceipt>("export_formula_quote_xlsx", {
        customer_name: cleanCustomer,
        currency,
        usd_cny_rate: fxRaw !== "" ? fxNum : undefined,
        tax_rate_percent: taxNum,
        notes: quoteNotes.trim() || undefined,
        template_path: cleanTemplatePath || undefined,
        items: parsedItems,
      });
      if (!res.ok) {
        setLastSubmittedTemplatePath("");
        setQuoteError(
          `${res.error.message} ${res.error.hint || "请核对客户信息与导出文件夹后重试。"}`,
        );
        return;
      }
      setLastSubmittedTemplatePath(cleanTemplatePath);
      setQuoteReceipt(res.data);
      onNotify?.("自动算价 Excel 报价单已保存到导出文件夹，可在访达中定位后预览或拖入微信。");
    } catch (err) {
      console.error("[FormulaQuoteExportPanel] export_formula_quote_xlsx failed:", err);
      setQuoteError("生成 Excel 报价单时发生意外中断，请检查明细数字与导出文件夹后重试。");
    } finally {
      quoteInFlightRef.current = false;
      setQuoteBusy(false);
    }
  };

  return (
    <form
      id={panelId}
      role="tabpanel"
      aria-labelledby={tabId}
      hidden={hidden}
      className="form-stack"
      noValidate
      onSubmit={handleExportQuote}
      data-testid="formula-quote-panel"
    >
      <h3 className="visually-hidden">一键生成自动算价 Excel 报价单</h3>
      <p className="field-hint">
        生成的自动算价 Excel 报价单，打开 Excel 修改数量或单价会自动重算（含小计、税额与汇率换算），只保存到导出文件夹（
        <span className="mono">{exportDirLabel}</span>）。
      </p>

      <div className="field-group">
        <label htmlFor={templateInputId} className="field-label">
          套用 Excel 报价模板或客户询价表（选填，原件只读绝不改动）
        </label>
        <div className="path-picker-row">
          <input
            ref={templateInputRef}
            id={templateInputId}
            type="text"
            className="text-input mono"
            disabled={pickingTemplate || quoteBusy}
            aria-describedby={templateHintId}
            placeholder="点右侧选择 Excel 模板，或留空自动套用模板文件夹里的模板"
            value={customTemplatePath}
            onChange={(e) => {
              setCustomTemplatePath(e.target.value);
              setLastSubmittedTemplatePath("");
              setQuoteError(null);
              setQuoteReceipt(null);
            }}
          />
          <button
            type="button"
            className="btn btn-compact"
            data-testid="quote-pick-template-btn"
            disabled={pickingTemplate || quoteBusy}
            aria-busy={pickingTemplate ? "true" : undefined}
            onClick={() => void handlePickTemplateFile()}
          >
            <IconFolder size={16} />
            <span>{pickingTemplate ? "选择中…" : "选择 Excel 模板"}</span>
          </button>
          {customTemplatePath.trim() && (
            <button
              type="button"
              className="btn btn-compact"
              aria-label="清除已选择的 Excel 模板"
              data-testid="quote-clear-template-btn"
              disabled={pickingTemplate || quoteBusy}
              onClick={handleClearTemplate}
            >
              <IconClose size={16} />
              <span>清除</span>
            </button>
          )}
        </div>
        <p id={templateHintId} className="field-hint" data-testid="quote-template-hint">
          {customTemplatePath.trim()
            ? `已选择模板「${extractFileName(customTemplatePath)}」，导出时将尝试以只读方式套用，最终状态以导出结果为准。`
            : "未单独选择时，导出时会尝试自动套用「模板文件夹」里的第一个 Excel 模板文件。"}
        </p>
      </div>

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
            aria-invalid={showCustomerError ? "true" : "false"}
            aria-describedby={showCustomerError ? customerErrorId : undefined}
            className="text-input"
            placeholder="例如：北美五金-张总"
            value={customerName}
            onBlur={() => setCustomerTouched(true)}
            onChange={(e) => {
              setCustomerName(e.target.value);
              setQuoteError(null);
              setQuoteReceipt(null);
            }}
          />
          {showCustomerError && (
            <div id={customerErrorId} className="field-error field-error-visible">
              <IconAlert size={16} />
              <span>请先填写客户名称。</span>
            </div>
          )}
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
              onChange={(e) => {
                setCurrency(e.target.value as "CNY" | "USD" | "EUR");
                setQuoteReceipt(null);
              }}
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
            onChange={(e) => {
              setFxRateDraft(e.target.value);
              setQuoteReceipt(null);
            }}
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
            onChange={(e) => {
              setTaxPercentDraft(e.target.value);
              setQuoteReceipt(null);
            }}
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
          onChange={(e) => {
            setQuoteNotes(e.target.value);
            setQuoteReceipt(null);
          }}
        />
      </div>

      <div className="quote-summary-strip">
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
          disabled={quoteBusy || pickingTemplate}
        >
          <IconCheck size={16} />
          <span>{quoteBusy ? "正在生成 Excel 报价单…" : "一键生成自动算价 Excel 报价单"}</span>
        </button>
      </div>

      {quoteReceipt && (() => {
        const templateAppliedMode =
          quoteReceipt.template_mode === "template_placeholder_fill" ||
          quoteReceipt.template_mode === "template_sheet_append";
        // 仅当后端实际套用了模板或关联了原模板文件且 `template_untouched !== true` 时触发告警；
        // 标准回退（built_in 且无 template_used）或缺少 template_mode 时保持正常保存状态与中性文案。
        const templateIntegrityAlert =
          (Boolean(quoteReceipt.template_used) ||
            templateAppliedMode ||
            (Boolean(lastSubmittedTemplatePath) && quoteReceipt.template_mode !== "built_in")) &&
          quoteReceipt.template_untouched !== true;
        const templateVerified = !templateIntegrityAlert;
        const templateLabel = quoteReceipt.template_used
          ? extractFileName(quoteReceipt.template_used)
          : "";
        const preservedSheets =
          typeof quoteReceipt.preserved_sheet_count === "number" &&
          quoteReceipt.preserved_sheet_count > 0
            ? quoteReceipt.preserved_sheet_count
            : null;
        return (
          <section
            className={
              templateVerified
                ? "status-banner status-banner-success"
                : "status-banner status-banner-error"
            }
            role={templateVerified ? "status" : "alert"}
            aria-live={templateVerified ? "polite" : undefined}
            data-testid="quote-result-card"
          >
            <div className="banner-title-row">
              {templateVerified ? <IconCheck size={16} /> : <IconAlert size={16} />}
              <span>
                {templateVerified
                  ? "已保存到导出文件夹 · 打开 Excel 修改数量或单价会自动重算"
                  : "报价单已生成，但原模板状态未能确认一致 · 发送前请先核对"}
              </span>
            </div>
            <p className="body-copy">
              已保存副本，可在访达中定位后预览或拖入微信 · {quoteReceipt.customer_name} · 共{" "}
              {quoteReceipt.item_count} 项产品 · 合计 {quoteReceipt.currency}{" "}
              {formatMoney(quoteReceipt.grand_total)}
              {quoteReceipt.converted_currency && quoteReceipt.converted_total != null
                ? `（折合 ${quoteReceipt.converted_currency} ${formatMoney(quoteReceipt.converted_total)}）`
                : ""}
              · 已内置 {quoteReceipt.formula_count} 处自动汇总
            </p>
            {quoteReceipt.template_used && quoteReceipt.template_untouched === true && templateAppliedMode && (
              <p className="muted-copy">
                {preservedSheets !== null
                  ? `已只读套用模板「${templateLabel}」（保留 ${preservedSheets} 个工作表），原模板完好未改动。`
                  : `已只读套用模板「${templateLabel}」，原模板完好未改动。`}
              </p>
            )}
            {quoteReceipt.template_used && quoteReceipt.template_untouched === true && quoteReceipt.template_mode === "built_in" && (
              <p className="muted-copy">
                本次已按系统标准报价表生成报价单（参考模板「{templateLabel}」完好未改动）。如需套用原模板排版，请确认模板为标准未加密的 Excel 文件后重试。
              </p>
            )}
            {quoteReceipt.template_used && quoteReceipt.template_untouched === true && !templateAppliedMode && quoteReceipt.template_mode !== "built_in" && (
              <p className="muted-copy">
                已生成报价单，模板套用方式未返回（关联文件：{templateLabel}）。
              </p>
            )}
            {!quoteReceipt.template_used && lastSubmittedTemplatePath && templateAppliedMode && quoteReceipt.template_untouched === true && (
              <p className="muted-copy">
                已只读套用所选模板「{extractFileName(lastSubmittedTemplatePath)}」，原模板完好未改动。
              </p>
            )}
            {!quoteReceipt.template_used && lastSubmittedTemplatePath && templateAppliedMode && quoteReceipt.template_untouched !== true && (
              <p className="body-copy">
                注意：所选模板「{extractFileName(lastSubmittedTemplatePath)}」原件状态未能确认一致，发送前请先核对原模板文件。
              </p>
            )}
            {!quoteReceipt.template_used && lastSubmittedTemplatePath && quoteReceipt.template_mode === "built_in" && (
              <p className="muted-copy">
                本次未套用所选模板「{extractFileName(lastSubmittedTemplatePath)}」，已改用系统标准报价表生成。
              </p>
            )}
            {!quoteReceipt.template_used && lastSubmittedTemplatePath && !templateAppliedMode && quoteReceipt.template_mode !== "built_in" && quoteReceipt.template_untouched === true && (
              <p className="muted-copy">
                已生成报价单，所选模板「{extractFileName(lastSubmittedTemplatePath)}」的套用方式未返回，请打开文件核对排版。
              </p>
            )}
            {!quoteReceipt.template_used && lastSubmittedTemplatePath && !templateAppliedMode && quoteReceipt.template_mode !== "built_in" && quoteReceipt.template_untouched !== true && (
              <p className="body-copy">
                注意：所选模板「{extractFileName(lastSubmittedTemplatePath)}」原件状态未能确认一致，发送前请先核对原模板文件。
              </p>
            )}
            {quoteReceipt.template_used && quoteReceipt.template_untouched !== true && (
              <p className="body-copy">
                注意：原模板「{templateLabel}」状态未能确认一致，发送前请先核对原模板文件。
              </p>
            )}
            <p className="muted-copy mono">{quoteReceipt.output_path}</p>
            <div className="deliverable-actions">
              <button
                type="button"
                className="btn btn-compact"
                data-testid="quote-reveal-finder-btn"
                onClick={() => void onRevealOrOpen(quoteReceipt.output_path, false)}
              >
                <IconFolder size={16} />
                <span>在访达中显示报价单</span>
              </button>
            </div>
          </section>
        );
      })()}
    </form>
  );
});
