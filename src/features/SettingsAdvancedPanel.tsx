import { memo, useId, type ReactElement } from "react";
import { IconAlert, IconChevronDown } from "../components/Icons";
import type { ProviderDraftState } from "../lib/formatters";
import type { UxTelemetryCounters } from "../lib/frictionTelemetry";
import type {
  AppSettings,
  HardwarePodStatus,
  LocalRuntimeStatus,
  ProviderPresetItem,
  ProviderProtocol,
  ProviderSlotId,
} from "../types";

export interface SettingsAdvancedPanelProps {
  settings: AppSettings;
  onSettingsChange: (next: AppSettings) => void;
  providerDraft: ProviderDraftState | null;
  onProviderDraftChange: (next: ProviderDraftState) => void;
  providerPresets?: ProviderPresetItem[];
  onApplyPreset?: (preset: ProviderPresetItem) => void;
  localRuntime: LocalRuntimeStatus | null;
  hardwarePod: HardwarePodStatus | null;
  activeSessionId: string;
  onRefreshLocalRuntime: () => void;
  onControlLocalRuntime: (action: "start" | "stop", modelPath?: string) => void;
  onRehearseHardwarePod: (sessionId: string) => void;
  onOpenPairingDialog?: () => void;
  onRebuildVectors: () => void;
  telemetry: UxTelemetryCounters;
  onResetTelemetry: () => void;
  busyAction: string | null;
}

export const SettingsAdvancedPanel = memo(function SettingsAdvancedPanel(
  props: SettingsAdvancedPanelProps,
): ReactElement {
  const { settings, onSettingsChange, providerDraft, onProviderDraftChange, localRuntime, hardwarePod, activeSessionId, telemetry, busyAction } = props;
  const feishuInputId = useId();
  const feishuErrId = useId();
  const notionInputId = useId();
  const notionErrId = useId();
  const dimInputId = useId();
  const dimErrId = useId();

  const updateProviderField = (
    slotId: ProviderSlotId,
    patch: Partial<ProviderDraftState["providers"][ProviderSlotId]>,
  ) => {
    if (!providerDraft) return;
    onProviderDraftChange({
      ...providerDraft,
      providers: { ...providerDraft.providers, [slotId]: { ...providerDraft.providers[slotId], ...patch } },
    });
  };

  return (
    <section aria-label="高级与开发者选项">
      <h3 className="visually-hidden">高级与开发者选项</h3>
      <details className="entry-details settings-advanced-details" data-testid="settings-advanced-panel">
        <summary className="entry-summary">
          <div className="card-header">
            <span className="field-label">高级与开发者选项（一般用户无需改动）</span>
            <span className="muted-copy">模型地址、办公群同步、本地引擎与外设</span>
          </div>
        </summary>

        <div className="entry-body form-stack">
          <fieldset className="provider-fieldset">
            <legend className="field-label">本机微信读取方式与搜索索引</legend>
            <div className="inline-form-grid">
              <div className="field-group">
                <label htmlFor="ingestion-mode-select" className="field-label">读取微信记录的方式</label>
                <div className="select-wrap">
                  <select
                    id="ingestion-mode-select"
                    className="select-control"
                    value={settings.ingestion_mode}
                    onChange={(e) => onSettingsChange({ ...settings, ingestion_mode: e.target.value as AppSettings["ingestion_mode"] })}
                  >
                    <option value="wechat_vault">本机微信只读记录库（默认推荐）</option>
                    <option value="visual_ocr">纯屏幕文字识别模式</option>
                    <option value="local_staging">本地只读暂存目录</option>
                    <option value="external_mcp">外部只读数据服务</option>
                  </select>
                  <IconChevronDown size={16} className="select-chevron" />
                </div>
              </div>
              <div className="field-group">
                <label htmlFor="vault-cli-input" className="field-label">本机只读数据程序路径</label>
                <input
                  id="vault-cli-input"
                  type="text"
                  required
                  className="text-input mono"
                  value={settings.vault_cli_path}
                  onChange={(e) => onSettingsChange({ ...settings, vault_cli_path: e.target.value })}
                />
              </div>
            </div>

            <div className="topbar-row">
              <div className="search-input-wrap">
                <label htmlFor={dimInputId} className="field-label">搜索索引精细度（默认 64 即可）</label>
                <input
                  id={dimInputId}
                  type="number"
                  min={8}
                  max={4096}
                  required
                  className="text-input mono"
                  value={settings.embedding_dim}
                  data-error={dimErrId}
                  onChange={(e) => onSettingsChange({ ...settings, embedding_dim: Number(e.target.value) || 64 })}
                />
                <div id={dimErrId} className="field-error">
                  <IconAlert size={16} />
                  <span>请输入 8 至 4096 之间的整数。</span>
                </div>
              </div>
              <button type="button" className="btn btn-compact" disabled={busyAction === "rebuild-vec"} onClick={props.onRebuildVectors}>
                {busyAction === "rebuild-vec" ? "重建中" : "重建本机搜索索引"}
              </button>
            </div>
          </fieldset>

          {providerDraft && (
            <fieldset className="provider-fieldset">
              <legend className="field-label">本机离线引擎与自定义模型地址</legend>
              {props.providerPresets && props.onApplyPreset && (
                <div className="preset-chip-strip" data-testid="presets-local">
                  <span className="field-label">本机引擎预设：</span>
                  {props.providerPresets
                    .filter((p) => p.slot === "local")
                    .map((preset) => (
                      <button
                        key={preset.preset_id}
                        type="button"
                        className="btn btn-compact"
                        onClick={() => props.onApplyPreset?.(preset)}
                      >
                        {preset.label}
                      </button>
                    ))}
                </div>
              )}
              <div className="field-group">
                <label htmlFor="prov-proto-local" className="field-label">本机运行方式</label>
                <div className="select-wrap">
                  <select
                    id="prov-proto-local"
                    className="select-control"
                    value={providerDraft.providers.local.type}
                    onChange={(e) => updateProviderField("local", { type: e.target.value as ProviderProtocol })}
                  >
                    <option value="ollama">内置离线整理或本机默认服务</option>
                    <option value="local_agent">直连本机已装智能体（免填密钥）</option>
                    <option value="openai">本机兼容模型服务（MLX-Serve / LM Studio / llama.cpp）</option>
                  </select>
                  <IconChevronDown size={16} className="select-chevron" />
                </div>
              </div>

              {(["local", "byok", "cloud"] as ProviderSlotId[]).map((slotId) => {
                const draft = providerDraft.providers[slotId];
                const slotName = slotId === "local" ? "本机引擎" : slotId === "byok" ? "自有模型账号" : "托管服务";
                return (
                  <div key={`adv-${slotId}`} className="provider-card">
                    <span className="field-label">{slotName}高级参数</span>
                    <div className="inline-form-grid">
                      {!(slotId === "local" && draft.type === "local_agent") && (
                        <div className="field-group">
                          <label htmlFor={`prov-url-${slotId}`} className="field-label">服务地址</label>
                          <input
                            id={`prov-url-${slotId}`}
                            type="url"
                            className="text-input mono"
                            placeholder={slotId === "local" ? "留空走内置规则引擎" : "https://..."}
                            value={draft.base_url}
                            onChange={(e) => updateProviderField(slotId, { base_url: e.target.value })}
                          />
                        </div>
                      )}
                      <div className="field-group">
                        <label htmlFor={`prov-model-${slotId}`} className="field-label">
                          {slotId === "local" && draft.type === "local_agent" ? "本机智能体（auto 自动）" : "指定模型名称"}
                        </label>
                        <input
                          id={`prov-model-${slotId}`}
                          type="text"
                          className="text-input mono"
                          value={draft.model}
                          onChange={(e) => updateProviderField(slotId, { model: e.target.value })}
                        />
                      </div>
                    </div>
                    {slotId !== "local" && (
                      <div className="field-group">
                        <label htmlFor={`prov-env-${slotId}`} className="field-label">备用系统环境变量名（留空忽略）</label>
                        <input
                          id={`prov-env-${slotId}`}
                          type="text"
                          className="text-input mono"
                          value={draft.api_key_env}
                          onChange={(e) => updateProviderField(slotId, { api_key_env: e.target.value })}
                        />
                      </div>
                    )}
                  </div>
                );
              })}

              {localRuntime && (
                <div className="msg-item" data-testid="local-runtime-panel">
                  <div className="card-header">
                    <span className="field-label">
                      本机离线能力：已就绪 {localRuntime.ready_agent_count} 个智能体 ·{" "}
                      {localRuntime.loopback_alive ? "本地模型服务在线" : localRuntime.llama_server_installed ? "离线模型引擎已安装" : "内置轻量引擎"}
                    </span>
                    <div className="topbar-actions">
                      <button type="button" className="btn btn-compact" onClick={props.onRefreshLocalRuntime}>刷新状态</button>
                      {localRuntime.llama_server_installed &&
                        (localRuntime.managed_running ? (
                          <button type="button" className="btn btn-compact" disabled={busyAction === "local-rt-stop"} onClick={() => props.onControlLocalRuntime("stop")}>停止本地模型</button>
                        ) : localRuntime.gguf_models.length > 0 ? (
                          <button type="button" className="btn btn-compact" disabled={busyAction === "local-rt-start"} onClick={() => props.onControlLocalRuntime("start", localRuntime.gguf_models[0]?.path)}>启动本地模型</button>
                        ) : null)}
                    </div>
                  </div>
                  {localRuntime.gguf_models.length > 0 && (
                    <p className="muted-copy mono">
                      已发现本地模型：{localRuntime.gguf_models.map((m) => `${m.name} (${m.size_mb}MB)`).join(" · ")}
                    </p>
                  )}
                </div>
              )}
            </fieldset>
          )}

          <fieldset className="provider-fieldset">
            <legend className="field-label">同步到办公群与报价系统（可选）</legend>
            <div className="inline-form-grid">
              <div className="field-group">
                <label htmlFor="wecom-webhook-input" className="field-label">企业微信群接收链接</label>
                <input id="wecom-webhook-input" type="url" className="text-input" placeholder="粘贴企业微信群机器人的 https:// 链接" value={settings.wecom_webhook_url ?? ""} onChange={(e) => onSettingsChange({ ...settings, wecom_webhook_url: e.target.value })} />
              </div>
              <div className="field-group">
                <label htmlFor="dingtalk-webhook-input" className="field-label">钉钉群接收链接</label>
                <input id="dingtalk-webhook-input" type="url" className="text-input" placeholder="粘贴钉钉群机器人的 https:// 链接" value={settings.dingtalk_webhook_url ?? ""} onChange={(e) => onSettingsChange({ ...settings, dingtalk_webhook_url: e.target.value })} />
              </div>
              <div className="field-group">
                <label htmlFor={feishuInputId} className="field-label">飞书机器人接收链接</label>
                <input id={feishuInputId} type="url" className="text-input" placeholder="粘贴飞书机器人的 https:// 链接" value={settings.feishu_webhook_url} data-error={feishuErrId} onChange={(e) => onSettingsChange({ ...settings, feishu_webhook_url: e.target.value })} />
                <div id={feishuErrId} className="field-error">
                  <IconAlert size={16} />
                  <span>请输入合法的 https:// 飞书接收链接。</span>
                </div>
              </div>
              <div className="field-group">
                <label htmlFor={notionInputId} className="field-label">Notion 同步链接</label>
                <input id={notionInputId} type="url" className="text-input" placeholder="https://api.notion.com/v1/pages" value={settings.notion_webhook_url} data-error={notionErrId} onChange={(e) => onSettingsChange({ ...settings, notion_webhook_url: e.target.value })} />
                <div id={notionErrId} className="field-error">
                  <IconAlert size={16} />
                  <span>请输入合法的 https:// Notion 同步链接。</span>
                </div>
              </div>
            </div>
            {providerDraft && (
              <div className="inline-form-grid">
                <input id="crm-quote-endpoint" type="url" aria-label="自动报价接收地址" className="text-input mono" placeholder="自动报价接收地址（选填）" value={providerDraft.crm_connector.endpoint_url} onChange={(e) => onProviderDraftChange({ ...providerDraft, crm_connector: { ...providerDraft.crm_connector, endpoint_url: e.target.value } })} />
                <input id="crm-quote-auth" type="password" autoComplete="new-password" aria-label="报价服务访问密钥" className="text-input mono" placeholder="报价访问密钥（留空保持不变）" value={providerDraft.crm_connector.auth_credential} onChange={(e) => onProviderDraftChange({ ...providerDraft, crm_connector: { ...providerDraft.crm_connector, auth_credential: e.target.value, clear_auth: false } })} />
              </div>
            )}
          </fieldset>

          {hardwarePod && (
            <fieldset className="provider-fieldset" data-testid="hardware-pod-fieldset">
              <legend className="field-label">实体拍板外设与设备配对（可选）</legend>
              <div className="msg-item">
                <div className="card-header">
                  <span className="field-label">
                    {hardwarePod.mode === "usb_ready" ? `已连接桌面拍板外设：${hardwarePod.usb_ports[0]}` : "未连接实体外设（仅演练防错群核验）"}
                  </span>
                  <div className="topbar-actions">
                    {props.onOpenPairingDialog && (
                      <button type="button" className="btn btn-compact" data-testid="open-pairing-otp-btn" onClick={props.onOpenPairingDialog}>输入 6 位配对码</button>
                    )}
                    <button type="button" className="btn btn-compact" disabled={!activeSessionId || busyAction === `pod-rehearse-${activeSessionId}`} onClick={() => props.onRehearseHardwarePod(activeSessionId)}>演练防错群核验</button>
                  </div>
                </div>
                <p className="muted-copy mono">安全限速 {hardwarePod.hourly_used}/{hardwarePod.hourly_limit} 次/小时</p>
                {hardwarePod.recent_receipts.slice(0, 2).map((rec) => (
                  <p key={rec.receipt_id} className="muted-copy">
                    {rec.session_title} · {rec.interlock.passed ? "核验通过" : "已拦截"} · {rec.interlock.reason}
                  </p>
                ))}
              </div>
            </fieldset>
          )}

          <div className="msg-item">
            <div className="card-header">
              <span className="field-label">本机按键使用统计（不上传任何内容）</span>
              <button type="button" className="btn btn-compact" onClick={props.onResetTelemetry}>清零统计</button>
            </div>
            <div className="meta-row mono">
              <span>⌘K 快捷搜索 {telemetry.cmdKOpens}</span>
              <span>一键回传 {telemetry.primaryHandoffs}</span>
              <span>键盘切换 {telemetry.keyboardNavSteps}</span>
              <span>贴边切换 {telemetry.sidecarModeSwitches}</span>
              <span>撤销挽回 {telemetry.undoSaves}</span>
            </div>
          </div>
        </div>
      </details>
    </section>
  );
});
