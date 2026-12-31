import { memo, type ReactElement } from "react";
import type { AppSettings } from "../types";

export interface SalesWorkspaceSettingsSectionProps {
  settings: AppSettings;
  onSettingsChange: (next: AppSettings) => void;
}

export const SalesWorkspaceSettingsSection = memo(function SalesWorkspaceSettingsSection({
  settings,
  onSettingsChange,
}: SalesWorkspaceSettingsSectionProps): ReactElement {
  const rateValue =
    typeof settings.usd_cny_rate === "number" && Number.isFinite(settings.usd_cny_rate)
      ? String(settings.usd_cny_rate)
      : "";
  const limitValue =
    typeof settings.daily_token_limit === "number" && settings.daily_token_limit > 0
      ? String(settings.daily_token_limit)
      : "";

  return (
    <fieldset className="provider-fieldset" data-testid="sales-workspace-settings">
      <legend className="field-label">5. 价格表、报价模板与每日用量守护</legend>
      <h3 className="visually-hidden">价格表、报价模板与每日用量守护</h3>
      <span className="field-hint">
        资料夹与模板夹只读不改原件，新生成的 Excel 或报价单只保存到独立导出目录。
      </span>

      <div className="field-group">
        <label htmlFor="dir-product-catalog" className="field-label">
          产品资料 / 价格表文件夹（只读，绝不改动原件）
        </label>
        <input
          id="dir-product-catalog"
          type="text"
          className="text-input mono"
          placeholder="例如 ~/Documents/产品价格表（选填）"
          value={settings.product_catalog_dir ?? ""}
          onChange={(e) =>
            onSettingsChange({ ...settings, product_catalog_dir: e.target.value })
          }
        />
      </div>

      <div className="field-group">
        <label htmlFor="dir-quote-template" className="field-label">
          PI / 报价单模板文件夹（只读，填好的另存）
        </label>
        <input
          id="dir-quote-template"
          type="text"
          className="text-input mono"
          placeholder="例如 ~/Documents/PI报价单模板（选填）"
          value={settings.quote_template_dir ?? ""}
          onChange={(e) =>
            onSettingsChange({ ...settings, quote_template_dir: e.target.value })
          }
        />
      </div>

      <div className="field-group">
        <label htmlFor="dir-export-output" className="field-label">
          生成的文件放在（独立导出目录）
        </label>
        <input
          id="dir-export-output"
          type="text"
          className="text-input mono"
          placeholder="~/Downloads/WeSlack-Exports"
          value={settings.export_output_dir ?? "~/Downloads/WeSlack-Exports"}
          onChange={(e) =>
            onSettingsChange({ ...settings, export_output_dir: e.target.value })
          }
        />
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
