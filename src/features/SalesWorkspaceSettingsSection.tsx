import { memo, useRef, useState, type ReactElement } from "react";
import { IconFolder } from "../components/Icons";
import { pickDirectory, revealInFinder } from "../lib/bridge";
import type { AppSettings } from "../types";

export interface SalesWorkspaceSettingsSectionProps {
  settings: AppSettings;
  onSettingsChange: (next: AppSettings) => void;
  onNotify?: (message: string) => void;
}

export const SalesWorkspaceSettingsSection = memo(function SalesWorkspaceSettingsSection({
  settings,
  onSettingsChange,
  onNotify,
}: SalesWorkspaceSettingsSectionProps): ReactElement {
  const [pickingField, setPickingField] = useState<string | null>(null);
  const latestSettingsRef = useRef<AppSettings>(settings);
  latestSettingsRef.current = settings;
  const rateValue =
    typeof settings.usd_cny_rate === "number" && Number.isFinite(settings.usd_cny_rate)
      ? String(settings.usd_cny_rate)
      : "";
  const limitValue =
    typeof settings.daily_token_limit === "number" && settings.daily_token_limit > 0
      ? String(settings.daily_token_limit)
      : "";
  const exportDirValue = settings.export_output_dir ?? "~/Downloads/WeSlack-Exports";

  const handlePickFolder = async (
    field: "product_catalog_dir" | "quote_template_dir" | "export_output_dir",
    title: string,
    currentVal: string,
  ) => {
    setPickingField(field);
    try {
      const res = await pickDirectory(title, currentVal);
      if (!res.supported) {
        onNotify?.("网页预览模式可直接输入路径；在桌面版点此按钮会弹出系统文件夹窗口。");
        return;
      }
      if (res.error) {
        onNotify?.(`打开文件夹窗口失败：${res.error}，请重试或直接输入路径。`);
        return;
      }
      if (res.path) {
        onSettingsChange({ ...latestSettingsRef.current, [field]: res.path });
        onNotify?.("已选好文件夹，记得点底部「保存设置」生效。");
      }
    } catch (err) {
      console.error("[SalesWorkspaceSettingsSection] pickDirectory failed:", err);
      onNotify?.("打开文件夹窗口时发生意外中断，请重试或直接输入路径。");
    } finally {
      setPickingField(null);
    }
  };

  const handleOpenExportDir = async () => {
    const target =
      latestSettingsRef.current.export_output_dir?.trim() || "~/Downloads/WeSlack-Exports";
    try {
      const res = await revealInFinder(target, false);
      if (!res.ok) {
        onNotify?.(res.error || "未能打开导出文件夹，请先检查文件夹路径并重试。");
        return;
      }
      onNotify?.(res.hint || "已在访达中定位导出文件夹");
    } catch (err) {
      console.error("[SalesWorkspaceSettingsSection] revealInFinder failed:", err);
      onNotify?.("未能打开导出文件夹，请先检查文件夹路径并重试。");
    }
  };

  return (
    <fieldset className="provider-fieldset" data-testid="sales-workspace-settings">
      <legend className="field-label">5. 价格表、报价模板与每日用量守护</legend>
      <h3 className="visually-hidden">价格表、报价模板与每日用量守护</h3>
      <span className="field-hint">
        点右侧「选择文件夹」即可直接挑选，不用手敲路径；产品资料文件夹与模板文件夹只读不改原件，新生成文件只存到导出文件夹。
      </span>

      <div className="field-group">
        <label htmlFor="dir-product-catalog" className="field-label">
          产品资料 / 价格表文件夹（只读，绝不改动原件）
        </label>
        <div className="path-picker-row">
          <input
            id="dir-product-catalog"
            type="text"
            className="text-input mono"
            placeholder="点右侧选择文件夹，或粘贴路径（选填）"
            value={settings.product_catalog_dir ?? ""}
            onChange={(e) =>
              onSettingsChange({ ...settings, product_catalog_dir: e.target.value })
            }
          />
          <button
            type="button"
            className="btn btn-compact"
            data-testid="pick-product-catalog-dir-btn"
            disabled={pickingField !== null}
            onClick={() =>
              void handlePickFolder(
                "product_catalog_dir",
                "选择产品资料 / 价格表文件夹（只读，绝不改动原件）",
                settings.product_catalog_dir ?? "",
              )
            }
          >
            <IconFolder size={16} />
            <span>{pickingField === "product_catalog_dir" ? "选择中…" : "选择文件夹"}</span>
          </button>
        </div>
      </div>

      <div className="field-group">
        <label htmlFor="dir-quote-template" className="field-label">
          报价单模板文件夹（只读，填好的另存到导出文件夹）
        </label>
        <div className="path-picker-row">
          <input
            id="dir-quote-template"
            type="text"
            className="text-input mono"
            placeholder="点右侧选择文件夹，或粘贴路径（选填）"
            value={settings.quote_template_dir ?? ""}
            onChange={(e) =>
              onSettingsChange({ ...settings, quote_template_dir: e.target.value })
            }
          />
          <button
            type="button"
            className="btn btn-compact"
            data-testid="pick-quote-template-dir-btn"
            disabled={pickingField !== null}
            onClick={() =>
              void handlePickFolder(
                "quote_template_dir",
                "选择报价单模板文件夹（只读，绝不改动原件）",
                settings.quote_template_dir ?? "",
              )
            }
          >
            <IconFolder size={16} />
            <span>{pickingField === "quote_template_dir" ? "选择中…" : "选择文件夹"}</span>
          </button>
        </div>
      </div>

      <div className="field-group">
        <label htmlFor="dir-export-output" className="field-label">
          生成的文件放在（独立导出文件夹）
        </label>
        <div className="path-picker-row">
          <input
            id="dir-export-output"
            type="text"
            className="text-input mono"
            placeholder="~/Downloads/WeSlack-Exports"
            value={exportDirValue}
            onChange={(e) =>
              onSettingsChange({ ...settings, export_output_dir: e.target.value })
            }
          />
          <button
            type="button"
            className="btn btn-compact"
            data-testid="pick-export-output-dir-btn"
            disabled={pickingField !== null}
            onClick={() =>
              void handlePickFolder(
                "export_output_dir",
                "选择导出文件夹（水印副本与报价单都将保存在这里）",
                exportDirValue,
              )
            }
          >
            <IconFolder size={16} />
            <span>{pickingField === "export_output_dir" ? "选择中…" : "选择文件夹"}</span>
          </button>
          <button
            type="button"
            className="btn btn-compact"
            data-testid="open-export-output-dir-btn"
            disabled={pickingField !== null}
            onClick={() => void handleOpenExportDir()}
          >
            <IconFolder size={16} />
            <span>打开导出文件夹</span>
          </button>
        </div>
      </div>

      <div className="inline-form-grid">
        <div className="field-group">
          <label htmlFor="usd-cny-rate-input" className="field-label">
            美元汇率（1 美元 = ? 人民币，不填则不换算）
          </label>
          <input
            id="usd-cny-rate-input"
            type="number"
            min={0.01}
            max={100}
            step="0.01"
            className="text-input mono"
            placeholder="留空表示不换算"
            value={rateValue}
            onChange={(e) => {
              const raw = e.target.value.trim();
              if (!raw) {
                onSettingsChange({ ...settings, usd_cny_rate: null });
                return;
              }
              const parsed = Number(raw);
              onSettingsChange({
                ...settings,
                usd_cny_rate: Number.isFinite(parsed) && parsed > 0 ? parsed : null,
              });
            }}
          />
        </div>

        <div className="field-group">
          <label htmlFor="daily-token-limit-input" className="field-label">
            每天最多用多少 token（超额自动暂停云端调用）
          </label>
          <input
            id="daily-token-limit-input"
            type="number"
            min={0}
            step={1000}
            className="text-input mono"
            placeholder="留空或填 0 表示不限制"
            value={limitValue}
            onChange={(e) => {
              const raw = e.target.value.trim();
              if (!raw) {
                onSettingsChange({ ...settings, daily_token_limit: null });
                return;
              }
              const parsed = Math.floor(Number(raw));
              onSettingsChange({
                ...settings,
                daily_token_limit: Number.isFinite(parsed) && parsed > 0 ? parsed : null,
              });
            }}
          />
        </div>
      </div>
    </fieldset>
  );
});
