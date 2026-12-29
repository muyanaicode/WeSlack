import type { ReactElement } from "react";
import { BrandLogoMark, IconCheck, IconLock, IconSendExternal } from "../components/Icons";
import type { OnboardingAhaHighlight } from "../lib/decisionStream";
import type { ChatSession, DailyPulseReport, OwnerVoiceProfile } from "../types";

export interface OnboardingOverlayProps {
  step: number;
  sessions: ChatSession[];
  busy: boolean;
  busyAction: string | null;
  ownerVoiceProfile?: OwnerVoiceProfile | null;
  dailyPulse?: DailyPulseReport | null;
  ahaHighlight: OnboardingAhaHighlight | null;
  onSyncSessions: () => void;
  onQuickMagicStart: () => void;
  onComplete: () => void;
}

export function OnboardingOverlay({
  step,
  sessions,
  busy,
  busyAction,
  ownerVoiceProfile = null,
  dailyPulse = null,
  ahaHighlight,
  onSyncSessions,
  onQuickMagicStart,
  onComplete,
}: OnboardingOverlayProps): ReactElement {
  const hasSessions = sessions.length > 0;
  const firstPulse = dailyPulse?.cards[0] ?? null;
  const filteredNoise = dailyPulse?.total_filtered_noise ?? 0;
  const voiceSummary = ownerVoiceProfile?.style_summary?.trim() || "短句直接、自然真实、不说客套话";
  const isReadyStep = step >= 1;

  return (
    <section className="onboarding-overlay" data-testid="onboarding" aria-label="首次认识你的微信分身">
      <div className="onboarding-card">
        <div className="onboarding-brand">
          <BrandLogoMark size={20} className="brand-logo-mark onboarding-logo" />
          <div>
            <p className="onboarding-eyebrow">60 秒零配置启用</p>
            <h2 className="onboarding-title">
              {!isReadyStep ? "你好，我是你的本机微信分身" : "我已经初步认识你了"}
            </h2>
          </div>
        </div>

        <ol className="onboarding-progress" aria-hidden="true">
          {[0, 1].map((i) => (
            <li key={i} className={i <= (isReadyStep ? 1 : 0) ? "is-active" : ""} />
          ))}
        </ol>

        <div className="onboarding-trust-bar" data-testid="onboarding-trust-bar">
          <IconLock size={16} />
          <span>全程本机运行 · 聊天不离你的电脑 · 绝不自动代发</span>
        </div>

        {!isReadyStep ? (
          <>
            <p className="onboarding-copy">
              {hasSessions
                ? `已自动找到你电脑上的微信（共 ${sessions.length} 个对话）。不用逐个勾群，也不用填密钥，点一下就能开始。`
                : "还没有检测到微信记录。请先打开并登录电脑版微信，再点下面按钮让分身打个招呼。"}
            </p>

            <ul className="onboarding-magic-list">
              <li className="onboarding-magic-item">
                <IconCheck size={16} />
                <span className="body-copy">自动学会你的说话口吻，帮你想回复更像你本人。</span>
              </li>
              <li className="onboarding-magic-item">
                <IconCheck size={16} />
                <span className="body-copy">自动挡掉广告与水群杂音，家人私密聊天默认本机加锁。</span>
              </li>
              <li className="onboarding-magic-item">
                <IconCheck size={16} />
                <span className="body-copy">每天只精选最多 5 件真正要管的事，其余静默守候。</span>
              </li>
            </ul>

            <div className="onboarding-actions">
              {hasSessions ? (
                <button
                  type="button"
                  className="btn btn-primary"
                  data-testid="onboarding-magic-start-btn"
                  disabled={busy || busyAction === "onboarding-sync"}
                  onClick={onQuickMagicStart}
                >
                  <IconSendExternal size={16} />
                  <span>{busy ? "正在认识你的微信…" : "一键认识我的微信"}</span>
                </button>
              ) : (
                <button
                  type="button"
                  className="btn btn-primary"
                  disabled={busyAction === "onboarding-sync"}
                  onClick={onSyncSessions}
                >
                  <span>{busyAction === "onboarding-sync" ? "正在发现微信…" : "扫描本机微信"}</span>
                </button>
              )}
              <button type="button" className="btn btn-ghost" onClick={onComplete}>
                直接进入首页
              </button>
            </div>
          </>
        ) : (
          <>
            <p className="onboarding-copy">
              我刚安静翻看了你最近的微信，记住了你的说话习惯（{voiceSummary}）
              {filteredNoise > 0 ? `，并替你挡掉了 ${filteredNoise} 条群聊杂音。` : "，也自动屏蔽了无关水群。"}
            </p>

            {firstPulse ? (
              <div className="aha-preview-card" data-testid="onboarding-aha-card">
                <div className="card-header">
                  <span className="tag-badge tag-accent">{firstPulse.badge}</span>
                  <span className="muted-copy">{firstPulse.session_title || firstPulse.contact_name}</span>
                </div>
                <p className="field-label">{firstPulse.verdict}</p>
                {firstPulse.evidence_excerpt && (
                  <p className="muted-copy">原话：{firstPulse.evidence_excerpt}</p>
                )}
                {firstPulse.suggested_reply && (
                  <p className="handoff-reply-preview">按你口吻拟好的回复：{firstPulse.suggested_reply}</p>
                )}
              </div>
            ) : ahaHighlight ? (
              <div className="aha-preview-card" data-testid="onboarding-aha-card">
                <div className="card-header">
                  <span className="tag-badge tag-accent">{ahaHighlight.badge}</span>
                  <span className="muted-copy">{ahaHighlight.sessionTitle}</span>
                </div>
                <p className="field-label">{ahaHighlight.title}</p>
                <p className="muted-copy">{ahaHighlight.summary}</p>
                {ahaHighlight.suggestedReply && (
                  <p className="handoff-reply-preview">按你口吻拟好的回复：{ahaHighlight.suggestedReply}</p>
                )}
              </div>
            ) : (
              <div className="pulse-zero-state" data-testid="onboarding-aha-card">
                <span className="status-dot" aria-hidden="true" />
                <span>目前没有急着回的消息，我会继续替你静默盯着微信。</span>
              </div>
            )}

            <div className="onboarding-nl-tip">
              <span className="field-label">有什么规矩或要盯的事，像发微信一样直接说就行</span>
              <p className="muted-copy">例如：「以后不重要的水群别烦我」或「明天下午前客户没回报价提醒我」。</p>
            </div>

            <div className="onboarding-actions">
              <button type="button" className="btn btn-primary" data-testid="onboarding-complete-btn" onClick={onComplete}>
                <span>开始和分身对话</span>
              </button>
            </div>
          </>
        )}
      </div>
    </section>
  );
}
