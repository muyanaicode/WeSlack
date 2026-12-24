import { memo, useDeferredValue, useId, useMemo, useState, type FormEvent, type ReactElement, type RefObject } from "react";
import { IconAlert, IconChevronDown, IconClose } from "../components/Icons";
import {
  PROVIDER_META,
  type ProviderDraftState,
  type ShellMode,
} from "../lib/formatters";
import type { UxTelemetryCounters } from "../lib/frictionTelemetry";
import type {
  AppSettings,
  ChatSession,
  CloudCatalog,
  HardwarePodStatus,
  LocalRuntimeStatus,
  ProactiveSettings,
  ProviderPresetItem,
  ProviderProtocol,
  ProviderSlotId,
  PublicProviderSettings,
} from "../types";

export const SettingsDialog = memo(function SettingsDialog({
  dialogRef,
  open = false,
  providerFieldsetRef,
  settings,
  onSettingsChange,
  providerDraft,
  onProviderDraftChange,
  providerSettings,
  providerPresets,
  onApplyPreset,
  localRuntime,
  hardwarePod,
  activeSessionId,
  onRefreshLocalRuntime,
  onControlLocalRuntime,
  onRehearseHardwarePod,
  onOpenPairingDialog,
  proactiveSettings,
  onProactiveSettingsChange,
  sessions,
  settingsSessionQuery,
  onSettingsSessionQueryChange,
  onToggleSessionWhitelist,
  onApplyDenoiseAll,
  onReplayOnboarding,
  onRebuildVectors,
  themePref,
  onThemePrefChange,
  shellMode,
  onShellModeChange,
  telemetry,
  onResetTelemetry,
  cloudCatalog,
  onOpenCloudModal,
  onSaveSettings,
  busyAction,
}: {
  dialogRef: RefObject<HTMLDialogElement | null>;
  open?: boolean;
  providerFieldsetRef: RefObject<HTMLFieldSetElement | null>;
  settings: AppSettings | null;
  onSettingsChange: (next: AppSettings) => void;
  providerDraft: ProviderDraftState | null;
  onProviderDraftChange: (next: ProviderDraftState) => void;
  providerSettings: PublicProviderSettings | null;
  providerPresets: ProviderPresetItem[];
  onApplyPreset: (preset: ProviderPresetItem) => void;
  localRuntime: LocalRuntimeStatus | null;
  hardwarePod: HardwarePodStatus | null;
  activeSessionId: string;
  onRefreshLocalRuntime: () => void;
  onControlLocalRuntime: (action: "start" | "stop", modelPath?: string) => void;
  onRehearseHardwarePod: (sessionId: string) => void;
  onOpenPairingDialog?: () => void;
  proactiveSettings: ProactiveSettings | null;
  onProactiveSettingsChange: (next: ProactiveSettings) => void;
  sessions: ChatSession[];
  settingsSessionQuery: string;
  onSettingsSessionQueryChange: (val: string) => void;
  onToggleSessionWhitelist: (sessionId: string, whitelisted: boolean) => void;
  onApplyDenoiseAll: () => void;
  onReplayOnboarding: () => void;
  onRebuildVectors: () => void;
  themePref: "system" | "light" | "dark";
  onThemePrefChange: (next: "system" | "light" | "dark") => void;
  shellMode: ShellMode;
  onShellModeChange: (next: ShellMode) => void;
  telemetry: UxTelemetryCounters;
  onResetTelemetry: () => void;
  cloudCatalog: CloudCatalog;
  onOpenCloudModal: () => void;
  onSaveSettings: (e: FormEvent<HTMLFormElement>) => void;
  busyAction: string | null;
}): ReactElement {
  const settingsTitleId = useId();
  const feishuInputId = useId();
  const feishuErrId = useId();
  const notionInputId = useId();
  const notionErrId = useId();
  const dimInputId = useId();
  const dimErrId = useId();

  const deferredSessionQuery = useDeferredValue(settingsSessionQuery);
  const [sessionLimit, setSessionLimit] = useState(60);
  const matchedSessions = useMemo(() => {
    if (!open) return [];
    const q = deferredSessionQuery.trim().toLowerCase();
    return q ? sessions.filter((s) => s.title.toLowerCase().includes(q)) : sessions;
  }, [open, sessions, deferredSessionQuery]);
  const filteredSessions = matchedSessions.slice(0, sessionLimit);
  const remainingSessions = Math.max(0, matchedSessions.length - filteredSessions.length);

  return (
    <dialog
      ref={dialogRef}
      className="modal-sheet"
      closedby="any"
      aria-labelledby={settingsTitleId}
    >
      <div className="modal-header">
        <h2 id={settingsTitleId} className="modal-title">
          隐私白名单、模型与连接器设置
        </h2>
        <button
          type="button"
          className="btn btn-compact"
          aria-label="关闭设置弹窗"
          onClick={() => dialogRef.current?.close()}
        >
          <IconClose size={16} />
        </button>
      </div>

      {open && settings && (
        <form className="modal-body" onSubmit={onSaveSettings}>
          <fieldset className="provider-fieldset">
            <legend className="field-label">界面形态、快捷键与本地体验统计</legend>
            <div className="inline-form-grid">
              <div className="field-group">
                <label htmlFor="shell-mode-select" className="field-label">
                  默认窗口形态（快捷键 ⌘\）
                </label>
                <div className="select-wrap">
                  <select
                    id="shell-mode-select"
                    className="select-control"
                    value={shellMode}
                    onChange={(e) => onShellModeChange(e.target.value as ShellMode)}
                  >
                    <option value="studio">宽屏深度工作台（1180px）</option>
                    <option value="sidecar">微信贴边伴侣窄栏（440px）</option>
                  </select>
                  <IconChevronDown size={16} className="select-chevron" />
                </div>
              </div>
              <div className="field-group">
                <label htmlFor="theme-select" className="field-label">
                  界面外观配色
                </label>
                <div className="select-wrap">
                  <select
                    id="theme-select"
                    className="select-control"
                    value={themePref}
                    onChange={(e) =>
                      onThemePrefChange(e.target.value as "system" | "light" | "dark")
                    }
                  >
                    <option value="system">跟随操作系统外观</option>
                    <option value="light">浅色外观</option>
                    <option value="dark">深色外观</option>
                  </select>
                  <IconChevronDown size={16} className="select-chevron" />
                </div>
              </div>
            </div>
            <div className="msg-item">
              <div className="card-header">
                <span className="field-label">本机零隐私交互遥测（仅统计按键与按钮使用率）</span>
                <button type="button" className="btn btn-compact" onClick={onResetTelemetry}>
                  重置统计
                </button>
              </div>
              <div className="meta-row mono">
                <span>⌘K 唤起 {telemetry.cmdKOpens}</span>
                <span>一键回传 {telemetry.primaryHandoffs}</span>
                <span>j/k 键盘选卡 {telemetry.keyboardNavSteps}</span>
                <span>贴边切换 {telemetry.sidecarModeSwitches}</span>
                <span>撤销挽回 {telemetry.undoSaves}</span>
              </div>
            </div>
          </fieldset>

          <div className="field-group">
            <label htmlFor="ingestion-mode-select" className="field-label">
              只读数据接入方式
            </label>
            <div className="select-wrap">
              <select
                id="ingestion-mode-select"
                className="select-control"
                value={settings.ingestion_mode}
                onChange={(e) =>
                  onSettingsChange({
                    ...settings,
                    ingestion_mode: e.target.value as AppSettings["ingestion_mode"],
                  })
                }
              >
                <option value="wechat_vault">本机微信只读数据底座（默认推荐）</option>
                <option value="visual_ocr">屏幕视觉 OCR 零侵入模式</option>
                <option value="local_staging">本地只读消息暂存目录监听</option>
                <option value="external_mcp">外部标准只读智能体服务接入</option>
              </select>
              <IconChevronDown size={16} className="select-chevron" />
            </div>
          </div>

          <div className="field-group">
            <label htmlFor="vault-cli-input" className="field-label">
              本地只读数据源命令路径
            </label>
            <input
              id="vault-cli-input"
              type="text"
              required
              className="text-input mono"
              value={settings.vault_cli_path}
              onChange={(e) => onSettingsChange({ ...settings, vault_cli_path: e.target.value })}
            />
          </div>

          <div className="msg-item msg-highlighted">
            <div className="card-header">
              <span className="field-label">开源自托管与 WeSlack Cloud 托管方案</span>
              <span className="snap-pill">{cloudCatalog.plans[0]?.badge}</span>
            </div>
            <button
              type="button"
              className="btn btn-compact"
              onClick={() => {
                dialogRef.current?.close();
                onOpenCloudModal();
              }}
            >
              查看开源与云托管方案
            </button>
          </div>

          {providerDraft && providerSettings && (
            <fieldset ref={providerFieldsetRef} className="provider-fieldset">
              <legend className="field-label">推理模型与数据流向（三选一）</legend>
              <span className="field-hint">
                密钥仅保存在个人目录受保护配置文件中，留空保存将保留原密钥。
              </span>
              {(["local", "byok", "cloud"] as ProviderSlotId[]).map((slotId) => {
                const meta = PROVIDER_META[slotId];
                const draft = providerDraft.providers[slotId];
                const savedInfo = providerSettings.providers[slotId];
                const isActive = providerDraft.active === slotId;
                return (
                  <div
                    key={slotId}
                    className={`provider-card ${isActive ? "provider-card-active" : ""}`}
                  >
                    <label className="radio-label">
                      <input
                        type="radio"
                        name="active_provider"
                        className="radio-input"
                        value={slotId}
                        checked={isActive}
                        onChange={() =>
                          onProviderDraftChange({ ...providerDraft, active: slotId })
                        }
                      />
                      <span>{meta.title}</span>
                    </label>
                    <span className="field-hint">{meta.hint}</span>

                    {providerPresets.filter((p) => p.slot === slotId).length > 0 && (
                      <div className="preset-chip-strip" data-testid={`presets-${slotId}`}>
                        <span className="field-label">一键预设：</span>
                        {providerPresets
                          .filter((p) => p.slot === slotId)
                          .map((preset) => (
                            <button
                              key={preset.preset_id}
                              type="button"
                              className="btn btn-compact"
                              title={`${preset.base_url || "内置规则引擎"} · ${preset.default_model}`}
                              onClick={() => onApplyPreset(preset)}
                            >
                              {preset.label}
                            </button>
                          ))}
                      </div>
                    )}

                    {slotId === "local" && (
                      <div className="field-group">
                        <label htmlFor="prov-proto-local" className="field-label">
                          本机回环接口协议
                        </label>
                        <div className="select-wrap">
                          <select
                            id="prov-proto-local"
                            className="select-control"
                            value={draft.type}
                            onChange={(e) =>
                              onProviderDraftChange({
                                ...providerDraft,
                                providers: {
                                  ...providerDraft.providers,
                                  local: {
                                    ...draft,
                                    type: e.target.value as ProviderProtocol,
                                  },
                                },
                              })
                            }
                          >
                            <option value="ollama">本机原生接口（/api/chat）</option>
                            <option value="local_agent">
                              本机已装智能体直推（Claude / Kimi / Codex 免配密钥）
                            </option>
                            <option value="openai">
                              OpenAI 兼容回环（LM Studio / llama.cpp / vLLM / Magpie）
                            </option>
                          </select>
                          <IconChevronDown size={16} className="select-chevron" />
                        </div>
                      </div>
                    )}

                    {!(slotId === "local" && draft.type === "local_agent") && (
                      <div className="field-group">
                        <label htmlFor={`prov-url-${slotId}`} className="field-label">
                          接口地址
                        </label>
                        <input
                          id={`prov-url-${slotId}`}
                          type="url"
                          className="text-input mono"
                          placeholder={meta.urlPlaceholder}
                          value={draft.base_url}
                          onChange={(e) =>
                            onProviderDraftChange({
                              ...providerDraft,
                              providers: {
                                ...providerDraft.providers,
                                [slotId]: { ...draft, base_url: e.target.value },
                              },
                            })
                          }
                        />
                      </div>
                    )}

                    <div className="field-group">
                      <label htmlFor={`prov-model-${slotId}`} className="field-label">
                        {slotId === "local" && draft.type === "local_agent"
                          ? "本机智能体执行器（auto / claude / kimi / codex / gemini / opencode / agy）"
                          : "模型名称"}
                      </label>
                      <input
                        id={`prov-model-${slotId}`}
                        type="text"
                        className="text-input mono"
                        placeholder={
                          slotId === "local" && draft.type === "local_agent"
                            ? "auto"
                            : meta.modelPlaceholder
                        }
                        value={draft.model}
                        onChange={(e) =>
                          onProviderDraftChange({
                            ...providerDraft,
                            providers: {
                              ...providerDraft.providers,
                              [slotId]: { ...draft, model: e.target.value },
                            },
                          })
                        }
                      />
                    </div>

                    {slotId === "local" && localRuntime && (
                      <div className="msg-item" data-testid="local-runtime-panel">
                        <div className="card-header">
                          <span className="field-label">
                            本机无云端推理就绪：已装 {localRuntime.ready_agent_count} 个智能体 ·{" "}
                            {localRuntime.llama_server_installed
                              ? localRuntime.loopback_alive
                                ? "Metal 离线服务在线"
                                : "llama-server 已安装"
                              : "未安装 llama-server"}
                          </span>
                          <div className="topbar-actions">
                            <button
                              type="button"
                              className="btn btn-compact"
                              onClick={onRefreshLocalRuntime}
                            >
                              刷新探测
                            </button>
                            {localRuntime.llama_server_installed &&
                              (localRuntime.managed_running ? (
                                <button
                                  type="button"
                                  className="btn btn-compact"
                                  disabled={busyAction === "local-rt-stop"}
                                  onClick={() => onControlLocalRuntime("stop")}
                                >
                                  停止离线服务
                                </button>
                              ) : localRuntime.gguf_models.length > 0 ? (
                                <button
                                  type="button"
                                  className="btn btn-compact"
                                  disabled={busyAction === "local-rt-start"}
                                  onClick={() =>
                                    onControlLocalRuntime("start", localRuntime.gguf_models[0]?.path)
                                  }
                                >
                                  启动离线权重
                                </button>
                              ) : null)}
                          </div>
                        </div>
                        <p className="muted-copy mono">
                          {localRuntime.gguf_models.length > 0
                            ? `本地权重：${localRuntime.gguf_models.map((m) => `${m.name} (${m.size_mb}MB)`).join(" · ")}`
                            : `离线拉起参考：${localRuntime.recommended_cli}`}
                        </p>
                      </div>
                    )}

                    {slotId !== "local" && (
                      <>
                        <div className="field-group">
                          <div className="card-header">
                            <label htmlFor={`prov-key-${slotId}`} className="field-label">
                              {slotId === "cloud" ? "托管访问令牌" : "接口密钥（API Key）"}
                            </label>
                            {savedInfo.has_saved_key && !draft.clear_key && (
                              <button
                                type="button"
                                className="btn btn-compact"
                                onClick={() =>
                                  onProviderDraftChange({
                                    ...providerDraft,
                                    providers: {
                                      ...providerDraft.providers,
                                      [slotId]: { ...draft, api_key: "", clear_key: true },
                                    },
                                  })
                                }
                              >
                                清除已存密钥
                              </button>
                            )}
                          </div>
                          <input
                            id={`prov-key-${slotId}`}
                            type="password"
                            autoComplete="new-password"
                            className="text-input mono"
                            placeholder={
                              draft.clear_key
                                ? "保存后将清除已存密钥"
                                : savedInfo.has_saved_key
                                  ? "已保存密钥（留空保持不变）"
                                  : "粘贴密钥，或留空读取下方环境变量"
                            }
                            value={draft.api_key}
                            onChange={(e) =>
                              onProviderDraftChange({
                                ...providerDraft,
                                providers: {
                                  ...providerDraft.providers,
                                  [slotId]: { ...draft, api_key: e.target.value, clear_key: false },
                                },
                              })
                            }
                          />
                        </div>
                        <div className="field-group">
                          <label htmlFor={`prov-env-${slotId}`} className="field-label">
                            备用密钥环境变量名
                          </label>
                          <input
                            id={`prov-env-${slotId}`}
                            type="text"
                            className="text-input mono"
                            value={draft.api_key_env}
                            onChange={(e) =>
                              onProviderDraftChange({
                                ...providerDraft,
                                providers: {
                                  ...providerDraft.providers,
                                  [slotId]: { ...draft, api_key_env: e.target.value },
                                },
                              })
                            }
                          />
                        </div>
                      </>
                    )}
                  </div>
                );
              })}
            </fieldset>
          )}

          {providerDraft && (
            <fieldset className="provider-fieldset">
              <legend className="field-label">CRM 自动报价连接器（可选）</legend>
              <div className="provider-card">
                <label htmlFor="crm-quote-endpoint" className="visually-hidden">
                  CRM 自动报价接收地址
                </label>
                <input
                  id="crm-quote-endpoint"
                  type="url"
                  className="text-input mono"
                  placeholder="https://console.paibaowork.com/api/crm/events/weslack"
                  value={providerDraft.crm_connector.endpoint_url}
                  onChange={(e) =>
                    onProviderDraftChange({
                      ...providerDraft,
                      crm_connector: {
                        ...providerDraft.crm_connector,
                        endpoint_url: e.target.value,
                      },
                    })
                  }
                />
                <label htmlFor="crm-quote-auth" className="visually-hidden">
                  CRM 访问密钥
                </label>
                <input
                  id="crm-quote-auth"
                  type="password"
                  autoComplete="new-password"
                  className="text-input mono"
                  placeholder="CRM 访问密钥（仅留本机，留空保持不变）"
                  value={providerDraft.crm_connector.auth_credential}
                  onChange={(e) =>
                    onProviderDraftChange({
                      ...providerDraft,
                      crm_connector: {
                        ...providerDraft.crm_connector,
                        auth_credential: e.target.value,
                        clear_auth: false,
                      },
                    })
                  }
                />
              </div>
            </fieldset>
          )}

          <fieldset className="provider-fieldset">
            <legend className="field-label">外部职场连接器（企业微信 / 钉钉 / 飞书 / Notion）</legend>
            <div className="field-group">
              <label htmlFor="wecom-webhook-input" className="field-label">
                企业微信群机器人消息推送地址
              </label>
              <input
                id="wecom-webhook-input"
                type="url"
                className="text-input"
                placeholder="粘贴企业微信群机器人的 https:// 接收链接"
                value={settings.wecom_webhook_url ?? ""}
                onChange={(e) =>
                  onSettingsChange({ ...settings, wecom_webhook_url: e.target.value })
                }
              />
            </div>
            <div className="field-group">
              <label htmlFor="dingtalk-webhook-input" className="field-label">
                钉钉自定义机器人消息推送地址
              </label>
              <input
                id="dingtalk-webhook-input"
                type="url"
                className="text-input"
                placeholder="粘贴钉钉群机器人的 https:// 接收链接"
                value={settings.dingtalk_webhook_url ?? ""}
                onChange={(e) =>
                  onSettingsChange({ ...settings, dingtalk_webhook_url: e.target.value })
                }
              />
            </div>
            <div className="field-group">
              <label htmlFor={feishuInputId} className="field-label">
                飞书多维表格 / 机器人消息推送地址
              </label>
              <input
                id={feishuInputId}
                type="url"
                className="text-input"
                placeholder="粘贴飞书机器人的 https:// 接收链接"
                value={settings.feishu_webhook_url}
                data-error={feishuErrId}
                onChange={(e) =>
                  onSettingsChange({ ...settings, feishu_webhook_url: e.target.value })
                }
              />
              <div id={feishuErrId} className="field-error">
                <IconAlert size={16} />
                <span>请输入合法的 https:// 飞书消息推送地址。</span>
              </div>
            </div>
            <div className="field-group">
              <label htmlFor={notionInputId} className="field-label">
                Notion 数据库消息推送地址
              </label>
              <input
                id={notionInputId}
                type="url"
                className="text-input"
                placeholder="https://api.notion.com/v1/pages"
                value={settings.notion_webhook_url}
                data-error={notionErrId}
                onChange={(e) =>
                  onSettingsChange({ ...settings, notion_webhook_url: e.target.value })
                }
              />
              <div id={notionErrId} className="field-error">
                <IconAlert size={16} />
                <span>请输入合法的 https:// Notion 连接器地址。</span>
              </div>
            </div>
          </fieldset>

          {proactiveSettings && (
            <fieldset className="provider-fieldset">
              <legend className="field-label">常驻守护、免打扰与索引维护</legend>
              <div className="provider-card">
                <label className="checkbox-label">
                  <input
                    type="checkbox"
                    className="checkbox-input"
                    checked={proactiveSettings.daemon_enabled}
                    onChange={(e) =>
                      onProactiveSettingsChange({
                        ...proactiveSettings,
                        daemon_enabled: e.target.checked,
                      })
                    }
                  />
                  <span>开启后台常驻增量巡检与防漏单守护</span>
                </label>
                <label className="checkbox-label">
                  <input
                    type="checkbox"
                    className="checkbox-input"
                    checked={proactiveSettings.desktop_notifications}
                    onChange={(e) =>
                      onProactiveSettingsChange({
                        ...proactiveSettings,
                        desktop_notifications: e.target.checked,
                      })
                    }
                  />
                  <span>到点弹出操作系统原生提醒通知</span>
                </label>
                <label className="checkbox-label">
                  <input
                    type="checkbox"
                    className="checkbox-input"
                    checked={proactiveSettings.family_bypass_quiet_hours}
                    onChange={(e) =>
                      onProactiveSettingsChange({
                        ...proactiveSettings,
                        family_bypass_quiet_hours: e.target.checked,
                      })
                    }
                  />
                  <span>「家人与至亲」紧急消息允许穿透夜间免打扰</span>
                </label>
                <div className="topbar-row">
                  <div className="search-input-wrap">
                    <label htmlFor={dimInputId} className="visually-hidden">
                      本地语义检索维度
                    </label>
                    <input
                      id={dimInputId}
                      type="number"
                      min={8}
                      max={4096}
                      required
                      className="text-input mono"
                      value={settings.embedding_dim}
                      data-error={dimErrId}
                      onChange={(e) =>
                        onSettingsChange({
                          ...settings,
                          embedding_dim: Number(e.target.value) || 64,
                        })
                      }
                    />
                    <div id={dimErrId} className="field-error">
                      <IconAlert size={16} />
                      <span>请输入 8 至 4096 之间的整数维度。</span>
                    </div>
                  </div>
                  <button
                    type="button"
                    className="btn btn-compact"
                    disabled={busyAction === "rebuild-vec"}
                    onClick={onRebuildVectors}
                  >
                    {busyAction === "rebuild-vec" ? "重建中" : "重建本地检索库"}
                  </button>
                </div>
              </div>
            </fieldset>
          )}

          {hardwarePod && (
            <fieldset className="provider-fieldset" data-testid="hardware-pod-fieldset">
              <legend className="field-label">
                软硬一体防封外设（ESP32-S3 Pod · macOS 演练沙盒）
              </legend>
              <div className="msg-item">
                <div className="card-header">
                  <span className="field-label">
                    {hardwarePod.mode === "usb_ready"
                      ? `已发现 USB 外设：${hardwarePod.usb_ports[0]}`
                      : "虚拟演练沙盒（未插 ESP32-S3 时仅做端侧标题核验与报文审计）"}
                  </span>
                  <div className="topbar-actions">
                    {onOpenPairingDialog && (
                      <button type="button" className="btn btn-compact" data-testid="open-pairing-otp-btn" onClick={onOpenPairingDialog}>
                        输入 6 位配对码
                      </button>
                    )}
                    <button
                      type="button"
                      className="btn btn-compact"
                      disabled={!activeSessionId || busyAction === `pod-rehearse-${activeSessionId}`}
                      onClick={() => onRehearseHardwarePod(activeSessionId)}
                    >
                      演练窗口 OCR 互锁
                    </button>
                  </div>
                </div>
                <div className="meta-row mono">
                  <span>协议 {hardwarePod.protocol}</span>
                  <span>
                    防封速率 {hardwarePod.hourly_used}/{hardwarePod.hourly_limit} 次每小时
                  </span>
                  <span>固件 {hardwarePod.firmware_sketch}</span>
                </div>
                {hardwarePod.recent_receipts.slice(0, 3).map((rec) => (
                  <p key={rec.receipt_id} className="muted-copy">
                    {rec.session_title} · {rec.interlock.passed ? "核验通过" : "已拦截"} · 停顿{" "}
                    {rec.reading_delay_ms}ms · {rec.interlock.reason}
                  </p>
                ))}
              </div>
            </fieldset>
          )}

          <div className="field-group">
            <span className="field-label">会话只读监听白名单（共 {sessions.length} 个会话）</span>
            <div className="topbar-row">
              <button
                type="button"
                className="btn btn-compact"
                onClick={onApplyDenoiseAll}
                disabled={busyAction === "denoise-all"}
              >
                {busyAction === "denoise-all" ? "开启中" : "全量降噪（跳过家人私密）"}
              </button>
              <button type="button" className="btn btn-compact" onClick={onReplayOnboarding}>
                重新播放新手引导
              </button>
            </div>
            <input
              type="text"
              className="text-input"
              placeholder="搜索会话名称…"
              value={settingsSessionQuery}
              onChange={(e) => onSettingsSessionQueryChange(e.target.value)}
              aria-label="搜索会话名称"
            />
            {filteredSessions.map((s) => (
              <label key={s.session_id} htmlFor={`wl-session-${s.session_id}`} className="checkbox-label settings-session-row">
                <input
                  id={`wl-session-${s.session_id}`}
                  type="checkbox"
                  className="checkbox-input"
                  aria-label={`监听会话 ${s.title}`}
                  checked={s.whitelisted}
                  onChange={(e) => onToggleSessionWhitelist(s.session_id, e.target.checked)}
                />
                <span>{s.title}</span>
              </label>
            ))}
            {remainingSessions > 0 && (
              <button type="button" className="btn btn-compact" onClick={() => setSessionLimit((n) => n + 60)}>
                显示更多（剩余 {remainingSessions} 条）
              </button>
            )}
          </div>

          <div className="modal-footer">
            <button type="button" className="btn" onClick={() => dialogRef.current?.close()}>
              取消
            </button>
            <button
              type="submit"
              className="btn btn-primary"
              disabled={busyAction === "save-settings"}
            >
              保存本地配置
            </button>
          </div>
        </form>
      )}
    </dialog>
  );
});
