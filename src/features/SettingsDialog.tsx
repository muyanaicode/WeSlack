import { memo, useDeferredValue, useId, useMemo, useState, type FormEvent, type ReactElement, type RefObject } from "react";
import { IconChevronDown, IconClose } from "../components/Icons";
import {
  isTextOnlyModelHint,
  PROVIDER_META,
  type ProviderDraftState,
  type ShellMode,
} from "../lib/formatters";
import type { UxTelemetryCounters } from "../lib/frictionTelemetry";
import type {
  ApiProtocolMode,
  AppSettings,
  ChatSession,
  CloudCatalog,
  HardwarePodStatus,
  LocalRuntimeStatus,
  ProactiveSettings,
  ProviderPresetItem,
  ProviderSlotId,
  PublicProviderSettings,
  TrustAndUsageState,
} from "../types";
import { SalesWorkspaceSettingsSection } from "./SalesWorkspaceSettingsSection";
import { SettingsAdvancedPanel } from "./SettingsAdvancedPanel";
import { TrustAndUsageSection } from "./TrustAndUsageSection";

export interface SettingsDialogProps {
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
  trustState?: TrustAndUsageState | null;
  onLoadTrustAndUsage?: () => void;
  onCreateSnapshot?: () => void;
  onSaveAiBudget?: (monthlyLimitUsd: number, enforceBlock: boolean) => void;
  onResetLearnedRule?: (ruleId: string) => void;
  onNotify?: (message: string) => void;
  busyAction: string | null;
}

export const SettingsDialog = memo(function SettingsDialog(props: SettingsDialogProps): ReactElement {
  const {
    dialogRef, open = false, providerFieldsetRef, settings, onSettingsChange,
    providerDraft, onProviderDraftChange, providerSettings, providerPresets, onApplyPreset,
    proactiveSettings, onProactiveSettingsChange, sessions, settingsSessionQuery,
    onSettingsSessionQueryChange, onToggleSessionWhitelist, onApplyDenoiseAll, onReplayOnboarding,
    themePref, onThemePrefChange, shellMode, onShellModeChange, cloudCatalog, onOpenCloudModal,
    onSaveSettings, busyAction,
  } = props;
  const settingsTitleId = useId();
  const deferredSessionQuery = useDeferredValue(settingsSessionQuery);
  const [sessionLimit, setSessionLimit] = useState(40);

  const matchedSessions = useMemo(() => {
    if (!open) return [];
    const q = deferredSessionQuery.trim().toLowerCase();
    return q ? sessions.filter((s) => s.title.toLowerCase().includes(q)) : sessions;
  }, [open, sessions, deferredSessionQuery]);
  const filteredSessions = matchedSessions.slice(0, sessionLimit);
  const remainingSessions = Math.max(0, matchedSessions.length - filteredSessions.length);
  const selectedCount = useMemo(
    () => (open ? sessions.filter((s) => s.whitelisted).length : 0),
    [open, sessions],
  );

  return (
    <dialog ref={dialogRef} className="modal-sheet" closedby="any" aria-labelledby={settingsTitleId}>
      <div className="modal-header">
        <h2 id={settingsTitleId} className="modal-title">
          微信分身设置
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
            <legend className="field-label">
              1. 选择要听的微信聊天（已选 {selectedCount} / 共 {sessions.length} 个）
            </legend>
            <span className="field-hint">
              只读整理你勾选的聊天，未勾选和家人私密聊天绝不会发往外部。
            </span>
            <div className="topbar-row">
              <button
                type="button"
                className="btn btn-compact"
                onClick={onApplyDenoiseAll}
                disabled={busyAction === "denoise-all"}
              >
                {busyAction === "denoise-all" ? "开启中" : "一键选中工作群（跳过家人）"}
              </button>
              <button type="button" className="btn btn-compact" onClick={onReplayOnboarding}>
                重看新手引导
              </button>
            </div>
            <input
              type="search"
              className="text-input"
              placeholder="输入群名或好友备注快速查找…"
              value={settingsSessionQuery}
              onChange={(e) => onSettingsSessionQueryChange(e.target.value)}
              aria-label="查找微信聊天"
            />
            <div className="settings-session-list">
              {filteredSessions.map((s) => (
                <label
                  key={s.session_id}
                  htmlFor={`wl-session-${s.session_id}`}
                  className="checkbox-label settings-session-row"
                >
                  <input
                    id={`wl-session-${s.session_id}`}
                    type="checkbox"
                    className="checkbox-input"
                    aria-label={`允许查看聊天 ${s.title}`}
                    checked={s.whitelisted}
                    onChange={(e) => onToggleSessionWhitelist(s.session_id, e.target.checked)}
                  />
                  <span>{s.title}</span>
                </label>
              ))}
            </div>
            {remainingSessions > 0 && (
              <button
                type="button"
                className="btn btn-compact"
                onClick={() => setSessionLimit((n) => n + 60)}
              >
                显示更多（还有 {remainingSessions} 个聊天）
              </button>
            )}
          </fieldset>

          {proactiveSettings && (
            <fieldset className="provider-fieldset">
              <legend className="field-label">2. 提醒与免打扰</legend>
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
                  <span>后台自动留意新消息，重要事项及时提醒</span>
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
                  <span>到点弹出电脑桌面通知横幅</span>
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
                  <span>家人和至亲的紧急消息不受夜间免打扰限制</span>
                </label>
              </div>
            </fieldset>
          )}

          {providerDraft && providerSettings && (
            <fieldset ref={providerFieldsetRef} className="provider-fieldset">
              <legend className="field-label">3. AI 助手运行方式（三选一）</legend>
              <span className="field-hint">
                你的密钥只安全存在自己电脑里；留空保存会保留原先密钥。
              </span>
              {(["local", "byok", "cloud"] as ProviderSlotId[]).map((slotId) => {
                const meta = PROVIDER_META[slotId];
                const draft = providerDraft.providers[slotId];
                const savedInfo = providerSettings.providers[slotId];
                const isActive = providerDraft.active === slotId;
                const slotPresets = providerPresets.filter((p) => p.slot === slotId);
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
                        onChange={() => onProviderDraftChange({ ...providerDraft, active: slotId })}
                      />
                      <span>{meta.title}</span>
                    </label>
                    <span className="field-hint">{meta.hint}</span>
                    {isActive && slotId !== "local" && slotPresets.length > 0 && (
                      <div className="preset-chip-strip" data-testid={`presets-${slotId}`}>
                        <span className="field-label">快速选择：</span>
                        {slotPresets.map((preset) => (
                          <button
                            key={preset.preset_id}
                            type="button"
                            className="btn btn-compact"
                            onClick={() => onApplyPreset(preset)}
                          >
                            {preset.label}
                          </button>
                        ))}
                      </div>
                    )}
                    {isActive && slotId !== "local" && (
                      <div className="field-group">
                        <div className="card-header">
                          <label htmlFor={`prov-key-${slotId}`} className="field-label">
                            {slotId === "cloud" ? "托管访问密码" : "模型账号密钥"}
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
                                ? "已安全保存（留空保持不变）"
                                : "粘贴你的模型密钥"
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
                    )}
                    {isActive && (slotId !== "local" || draft.type === "openai") && (
                      <div className="form-stack">
                        <div className="field-group">
                          <label htmlFor={`prov-api-protocol-${slotId}`} className="field-label">
                            接口模式
                          </label>
                          <div className="select-wrap">
                            <select
                              id={`prov-api-protocol-${slotId}`}
                              className="select-control"
                              data-testid={`prov-api-protocol-${slotId}`}
                              value={draft.api_protocol}
                              onChange={(e) =>
                                onProviderDraftChange({
                                  ...providerDraft,
                                  providers: {
                                    ...providerDraft.providers,
                                    [slotId]: {
                                      ...draft,
                                      api_protocol: e.target.value as ApiProtocolMode,
                                    },
                                  },
                                })
                              }
                            >
                              <option value="chat_completions">标准对话（默认推荐）</option>
                              <option value="responses">
                                Responses（回答总是空的时候换这个）
                              </option>
                            </select>
                            <IconChevronDown size={16} className="select-chevron" />
                          </div>
                        </div>
                        {(() => {
                          const textOnly = isTextOnlyModelHint(draft.model);
                          return (
                            <div className="field-group">
                              <label className="checkbox-label">
                                <input
                                  type="checkbox"
                                  className="checkbox-input"
                                  data-testid={`prov-vision-toggle-${slotId}`}
                                  disabled={textOnly}
                                  checked={textOnly ? false : draft.vision_enabled}
                                  onChange={(e) =>
                                    onProviderDraftChange({
                                      ...providerDraft,
                                      providers: {
                                        ...providerDraft.providers,
                                        [slotId]: {
                                          ...draft,
                                          vision_enabled: textOnly ? false : e.target.checked,
                                        },
                                      },
                                    })
                                  }
                                />
                                <span>模型能看图片（DeepSeek 等纯文本模型请关掉）</span>
                              </label>
                              {textOnly && (
                                <span className="field-hint">
                                  当前模型只支持纯文字，已自动关闭看图开关（图片仍由本机离线识字）。
                                </span>
                              )}
                            </div>
                          );
                        })()}
                      </div>
                    )}
                  </div>
                );
              })}
            </fieldset>
          )}

          <fieldset className="provider-fieldset">
            <legend className="field-label">4. 外观与微信贴边形态</legend>
            <div className="inline-form-grid">
              <div className="field-group">
                <label htmlFor="shell-mode-select" className="field-label">
                  默认窗口宽度（快捷键 ⌘\）
                </label>
                <div className="select-wrap">
                  <select
                    id="shell-mode-select"
                    className="select-control"
                    value={shellMode}
                    onChange={(e) => onShellModeChange(e.target.value as ShellMode)}
                  >
                    <option value="studio">宽屏工作台（看全貌）</option>
                    <option value="sidecar">微信贴边窄栏（省空间）</option>
                  </select>
                  <IconChevronDown size={16} className="select-chevron" />
                </div>
              </div>
              <div className="field-group">
                <label htmlFor="theme-select" className="field-label">
                  界面配色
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
                    <option value="system">跟随电脑系统</option>
                    <option value="light">浅色护眼</option>
                    <option value="dark">深色夜间</option>
                  </select>
                  <IconChevronDown size={16} className="select-chevron" />
                </div>
              </div>
            </div>
            <label className="checkbox-label">
              <input
                type="checkbox"
                className="checkbox-input"
                data-testid="snap-to-wechat-right-toggle"
                checked={Boolean(settings.snap_to_wechat_right)}
                onChange={(e) =>
                  onSettingsChange({
                    ...settings,
                    snap_to_wechat_right: e.target.checked,
                    auto_snap_wechat: e.target.checked,
                  })
                }
              />
              <span>吸附在微信窗口右边（微信移动时自动紧贴跟随）</span>
            </label>
            <div className="msg-item">
              <div className="card-header">
                <span className="field-label">开源免费版与托管方案</span>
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
                查看方案说明
              </button>
            </div>
          </fieldset>

          <SalesWorkspaceSettingsSection
            settings={settings}
            onSettingsChange={onSettingsChange}
            onNotify={props.onNotify}
          />

          <TrustAndUsageSection
            trustState={props.trustState}
            busyAction={busyAction}
            onLoadTrustAndUsage={props.onLoadTrustAndUsage}
            onCreateSnapshot={props.onCreateSnapshot}
            onSaveAiBudget={props.onSaveAiBudget}
            onResetLearnedRule={props.onResetLearnedRule}
          />

          <SettingsAdvancedPanel
            settings={settings}
            onSettingsChange={onSettingsChange}
            providerDraft={providerDraft}
            onProviderDraftChange={onProviderDraftChange}
            providerPresets={providerPresets}
            onApplyPreset={onApplyPreset}
            localRuntime={props.localRuntime}
            hardwarePod={props.hardwarePod}
            activeSessionId={props.activeSessionId}
            onRefreshLocalRuntime={props.onRefreshLocalRuntime}
            onControlLocalRuntime={props.onControlLocalRuntime}
            onRehearseHardwarePod={props.onRehearseHardwarePod}
            onOpenPairingDialog={props.onOpenPairingDialog}
            onRebuildVectors={props.onRebuildVectors}
            telemetry={props.telemetry}
            onResetTelemetry={props.onResetTelemetry}
            busyAction={busyAction}
          />

          <div className="modal-footer">
            <button type="button" className="btn" onClick={() => dialogRef.current?.close()}>
              取消
            </button>
            <button type="submit" className="btn btn-primary" disabled={busyAction === "save-settings"}>
              保存设置
            </button>
          </div>
        </form>
      )}
    </dialog>
  );
});
