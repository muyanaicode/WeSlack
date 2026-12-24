import type { ReactElement } from "react";
import { BrandLogoMark } from "../components/Icons";
import type { OnboardingAhaHighlight } from "../lib/decisionStream";
import type { ChatSession } from "../types";

export function OnboardingOverlay({
  step,
  sessions,
  candidates,
  selectedIds,
  busy,
  busyAction,
  result,
  ahaHighlight,
  onSyncSessions,
  onBeginPick,
  onToggleSession,
  onActivate,
  onComplete,
}: {
  step: number;
  sessions: ChatSession[];
  candidates: ChatSession[];
  selectedIds: Set<string>;
  busy: boolean;
  busyAction: string | null;
  result: { channels: number; spans: number } | null;
  ahaHighlight: OnboardingAhaHighlight | null;
  onSyncSessions: () => void;
  onBeginPick: () => void;
  onToggleSession: (sessionId: string) => void;
  onActivate: () => void;
  onComplete: () => void;
}): ReactElement {
  return (
    <section className="onboarding-overlay" data-testid="onboarding" aria-label="首次使用引导">
      <div className="onboarding-card">
        <div className="onboarding-brand">
          <BrandLogoMark size={20} className="brand-logo-mark onboarding-logo" />
          <div>
            <p className="onboarding-eyebrow">首次使用 · 约 30 秒</p>
            <h2 className="onboarding-title">
              {step === 0 && "先确认微信在身边"}
              {step === 1 && "选择要替你聆听的会话"}
              {step === 2 && "你的微信分身已就绪"}
            </h2>
          </div>
        </div>
        <ol className="onboarding-progress" aria-hidden="true">
          {[0, 1, 2].map((i) => (
            <li key={i} className={i <= step ? "is-active" : ""} />
          ))}
        </ol>

        {step === 0 && (
          <>
            <p className="onboarding-copy">
              {sessions.length > 0
                ? `已在这台电脑上发现 ${sessions.length} 个微信会话。所有原始聊天只留在本机，只有你勾选的会话才会被只读整理。`
                : "还没有检测到微信会话。请先打开并登录桌面微信，然后点击「扫描本机微信」。"}
            </p>
            <div className="onboarding-actions">
              <button
                type="button"
                className={candidates.length === 0 ? "btn btn-primary" : "btn"}
                disabled={busyAction === "onboarding-sync"}
                onClick={onSyncSessions}
              >
                {busyAction === "onboarding-sync" ? "扫描中" : candidates.length === 0 ? "扫描本机微信" : "重新扫描"}
              </button>
              <button
                type="button"
                className={candidates.length > 0 ? "btn btn-primary" : "btn"}
                onClick={onBeginPick}
                disabled={candidates.length === 0}
              >
                发现我的工作群
              </button>
              <button type="button" className="btn btn-ghost" onClick={onComplete}>
                跳过引导
              </button>
            </div>
          </>
        )}

        {step === 1 && (
          <>
            <p className="onboarding-copy">
              默认全选所有业务会话做只读降噪，家人私密不会出现在这里；也可取消勾选，随时在设置里调整。
            </p>
            <ul className="onboarding-sessions">
              {candidates.map((s) => (
                <li key={s.session_id}>
                  <label className="onboarding-session checkbox-label">
                    <input
                      className="checkbox-input"
                      type="checkbox"
                      checked={selectedIds.has(s.session_id)}
                      onChange={() => onToggleSession(s.session_id)}
                    />
                    <span className="onboarding-session-main">
                      <span className="onboarding-session-title">{s.title}</span>
                      <span className="onboarding-session-meta">
                        {s.is_group ? `群 · ${s.participant_count} 人` : "私聊"} · {s.message_count} 条
                      </span>
                    </span>
                  </label>
                </li>
              ))}
            </ul>
            <div className="onboarding-actions">
              <button
                type="button"
                className="btn btn-primary"
                onClick={onActivate}
                disabled={busy || selectedIds.size === 0}
              >
                {busy ? "正在整理你的频道…" : `开始只读聆听（${selectedIds.size}）`}
              </button>
              <button type="button" className="btn btn-ghost" onClick={onComplete}>
                稍后再说
              </button>
            </div>
          </>
        )}

        {step === 2 && (
          <>
            <div className="onboarding-aha">
              <div className="onboarding-stat">
                <strong className="mono">{result?.channels ?? 0}</strong>
                <span>客户频道</span>
              </div>
              <div className="onboarding-stat">
                <strong className="mono">{result?.spans ?? 0}</strong>
                <span>段对话已归位</span>
              </div>
              <div className="onboarding-stat">
                <strong className="mono">{sessions.filter((s) => s.whitelisted).length}</strong>
                <span>会话在聆听</span>
              </div>
            </div>

            {ahaHighlight ? (
              <div className="aha-preview-card" data-testid="onboarding-aha-card">
                <div className="card-header">
                  <span className="tag-badge tag-accent">{ahaHighlight.badge}</span>
                  <span className="muted-copy">{ahaHighlight.sessionTitle}</span>
                </div>
                <p className="field-label">{ahaHighlight.title}</p>
                <p className="muted-copy">{ahaHighlight.summary}</p>
                {ahaHighlight.suggestedReply && (
                  <p className="handoff-reply-preview">
                    建议回复：{ahaHighlight.suggestedReply}
                  </p>
                )}
              </div>
            ) : (
              <p className="onboarding-copy">
                后台正在全量回填会话（每轮 10 个，不阻塞操作）；进入工作台后频道与待拍板事项会边整理边浮出。
              </p>
            )}

            <div className="onboarding-actions">
              <button type="button" className="btn btn-primary" onClick={onComplete}>
                {ahaHighlight ? "立即拍板处理" : "进入分身工作台"}
              </button>
            </div>
          </>
        )}
      </div>
    </section>
  );
}
