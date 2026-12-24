import { memo, useId, type FormEvent, type ReactElement, type RefObject } from "react";
import { IconAlert, IconChevronDown, IconClose, IconSendExternal } from "../components/Icons";
import { HELP_BUNDLES } from "../i18n/helpContent";
import type { CloudCatalog } from "../types";

export const HelpAndPlansDialogs = memo(function HelpAndPlansDialogs({
  helpDialogRef,
  cloudDialogRef,
  helpOpen = false,
  cloudOpen = false,
  waitlistEmailRef,
  helpLang,
  onHelpLangChange,
  cloudCatalog,
  selectedPlanId,
  onSelectPlanId,
  waitlistEmail,
  onWaitlistEmailChange,
  waitlistScenario,
  onWaitlistScenarioChange,
  waitlistConsent,
  onWaitlistConsentChange,
  waitlistResult,
  onClearWaitlistResult,
  onSubmitCloudWaitlist,
  busyAction,
}: {
  helpDialogRef: RefObject<HTMLDialogElement | null>;
  cloudDialogRef: RefObject<HTMLDialogElement | null>;
  helpOpen?: boolean;
  cloudOpen?: boolean;
  waitlistEmailRef: RefObject<HTMLInputElement | null>;
  helpLang: "zh" | "en";
  onHelpLangChange: (lang: "zh" | "en") => void;
  cloudCatalog: CloudCatalog;
  selectedPlanId: string;
  onSelectPlanId: (id: string) => void;
  waitlistEmail: string;
  onWaitlistEmailChange: (val: string) => void;
  waitlistScenario: string;
  onWaitlistScenarioChange: (val: string) => void;
  waitlistConsent: boolean;
  onWaitlistConsentChange: (val: boolean) => void;
  waitlistResult: { summary: string; githubUrl: string } | null;
  onClearWaitlistResult: () => void;
  onSubmitCloudWaitlist: (e: FormEvent<HTMLFormElement>) => void;
  busyAction: string | null;
}): ReactElement {
  const helpTitleId = useId();
  const cloudTitleId = useId();
  const waitlistEmailId = useId();
  const waitlistEmailErrId = useId();
  const helpBundle = HELP_BUNDLES[helpLang];

  return (
    <>
      <dialog
        ref={helpDialogRef}
        className="modal-sheet"
        closedby="any"
        aria-labelledby={helpTitleId}
      >
        {helpOpen && (
          <>
            <div className="modal-header">
          <h2 id={helpTitleId} className="modal-title">
            {helpBundle.heading}
          </h2>
          <div className="topbar-row">
            <button
              type="button"
              className={`btn btn-compact ${helpLang === "zh" ? "btn-primary" : ""}`}
              onClick={() => onHelpLangChange("zh")}
            >
              中文
            </button>
            <button
              type="button"
              className={`btn btn-compact ${helpLang === "en" ? "btn-primary" : ""}`}
              onClick={() => onHelpLangChange("en")}
            >
              EN
            </button>
            <button
              type="button"
              className="btn btn-compact"
              aria-label="关闭帮助弹窗"
              onClick={() => helpDialogRef.current?.close()}
            >
              <IconClose size={16} />
            </button>
          </div>
        </div>

        <div className="modal-body">
          <p className="body-copy">{helpBundle.intro}</p>
          <ol className="decision-box">
            {helpBundle.quickSteps.map((step, idx) => (
              <li key={idx} className="decision-item">
                <span className="status-dot" aria-hidden="true" />
                <span>{step}</span>
              </li>
            ))}
          </ol>

          <h3 className="card-title">{helpBundle.errorsHeading}</h3>
          <div className="form-stack">
            {helpBundle.articles.map((art) => (
              <div key={art.code} className="msg-item">
                <div className="card-header">
                  <span className="field-label">{art.title}</span>
                  <code>{art.code}</code>
                </div>
                <p className="muted-copy">{art.fix}</p>
              </div>
            ))}
          </div>
        </div>

            <div className="modal-footer">
              <button
                type="button"
                className="btn"
                onClick={() => {
                  helpDialogRef.current?.close();
                  cloudDialogRef.current?.showModal();
                }}
              >
                {helpLang === "zh" ? "开源与云托管方案" : "OSS & Cloud Plans"}
              </button>
              <button
                type="button"
                className="btn btn-primary"
                {...({ autofocus: "" } as Record<string, string>)}
                onClick={() => helpDialogRef.current?.close()}
              >
                {helpLang === "zh" ? "我知道了" : "Close Guide"}
              </button>
            </div>
          </>
        )}
      </dialog>

      <dialog
        ref={cloudDialogRef}
        className="modal-sheet"
        closedby="any"
        aria-labelledby={cloudTitleId}
        data-testid="dialog-cloud-plans"
      >
        {cloudOpen && (
          <>
            <div className="modal-header">
          <h2 id={cloudTitleId} className="modal-title">
            WeSlack 开源自托管与 Cloud 托管方案
          </h2>
          <button
            type="button"
            className="btn btn-compact"
            aria-label="关闭云托管方案弹窗"
            onClick={() => cloudDialogRef.current?.close()}
          >
            <IconClose size={16} />
          </button>
        </div>

        <div className="modal-body">
          <div className="msg-item msg-highlighted">
            <div className="card-header">
              <span className="field-label">数据零上云隐私承诺</span>
              <span className="mono muted-copy">目录版本 {cloudCatalog.catalog_version}</span>
            </div>
            <p className="muted-copy">{cloudCatalog.compliance_pledge}</p>
          </div>

          <div className="form-stack">
            {cloudCatalog.plans.map((plan) => {
              const isSelected = selectedPlanId === plan.id;
              return (
                <article
                  key={plan.id}
                  className={`surface-card ${isSelected ? "card-selected" : ""}`}
                >
                  <div className="card-header">
                    <h3 className="card-title">{plan.name}</h3>
                    <span className="snap-pill">{plan.badge}</span>
                  </div>
                  <div className="topbar-row">
                    <span className="brand-title mono">{plan.price_label}</span>
                    <span className="muted-copy">/ {plan.billing_unit}</span>
                    <span className="tag-badge">{plan.annual_note}</span>
                  </div>
                  <p className="body-copy">{plan.target_audience}</p>
                  <p className="muted-copy">{plan.quota_note}</p>
                  <ul className="decision-box" aria-label={`${plan.name}核心权益`}>
                    {plan.highlights.map((item, idx) => (
                      <li key={`${plan.id}-h-${idx}`} className="decision-item">
                        <span className="status-dot" aria-hidden="true" />
                        <span>{item}</span>
                      </li>
                    ))}
                  </ul>
                  <div className="card-footer">
                    {plan.cta_mode === "active_oss" ? (
                      <a
                        className="btn btn-compact"
                        href={cloudCatalog.repo_url}
                        target="_blank"
                        rel="noopener noreferrer"
                      >
                        <IconSendExternal size={16} />
                        <span>访问 GitHub 开源仓库</span>
                      </a>
                    ) : (
                      <button
                        type="button"
                        className={`btn btn-compact ${isSelected ? "btn-primary" : ""}`}
                        onClick={() => {
                          onSelectPlanId(plan.id);
                          onClearWaitlistResult();
                          waitlistEmailRef.current?.focus();
                        }}
                      >
                        {plan.cta_label}
                      </button>
                    )}
                  </div>
                </article>
              );
            })}
          </div>

          <form
            className="surface-card"
            onSubmit={onSubmitCloudWaitlist}
            aria-label="托管版内测预约登记"
          >
            <div className="card-header">
              <h3 className="card-title">预约 WeSlack Cloud 托管席位</h3>
              <span className="snap-pill">
                {cloudCatalog.plans.find((p) => p.id === selectedPlanId)?.name}
              </span>
            </div>
            <div className="field-group">
              <label htmlFor={waitlistEmailId} className="field-label">
                接收开通通知的工作邮箱
              </label>
              <input
                ref={waitlistEmailRef}
                id={waitlistEmailId}
                type="email"
                required
                autoComplete="email"
                className="text-input"
                placeholder="name@company.com"
                value={waitlistEmail}
                data-error={waitlistEmailErrId}
                onChange={(e) => onWaitlistEmailChange(e.target.value)}
              />
              <div id={waitlistEmailErrId} className="field-error">
                <IconAlert size={16} />
                <span>请输入有效的工作邮箱地址。</span>
              </div>
            </div>
            <div className="field-group">
              <label htmlFor="waitlist-scenario-select" className="field-label">
                核心使用场景
              </label>
              <div className="select-wrap">
                <select
                  id="waitlist-scenario-select"
                  className="select-control"
                  value={waitlistScenario}
                  onChange={(e) => onWaitlistScenarioChange(e.target.value)}
                >
                  {cloudCatalog.scenarios.map((sc) => (
                    <option key={sc.value} value={sc.value}>
                      {sc.label}
                    </option>
                  ))}
                </select>
                <IconChevronDown size={16} className="select-chevron" />
              </div>
            </div>
            <label className="checkbox-label">
              <input
                type="checkbox"
                required
                className="checkbox-input"
                checked={waitlistConsent}
                onChange={(e) => onWaitlistConsentChange(e.target.checked)}
              />
              <span>
                我已知悉微信原始数据库 100% 留存本机，仅接收 {cloudCatalog.brand} 托管服务开通通知
              </span>
            </label>
            {waitlistResult && (
              <div className="status-banner status-banner-success" role="status">
                <p className="body-copy">{waitlistResult.summary}</p>
                <a
                  className="btn btn-compact"
                  href={waitlistResult.githubUrl}
                  target="_blank"
                  rel="noopener noreferrer"
                >
                  <IconSendExternal size={16} />
                  <span>在 GitHub 提交预约登记</span>
                </a>
              </div>
            )}
            <div className="card-footer">
              <button
                type="submit"
                className="btn btn-primary"
                disabled={busyAction === "cloud-waitlist"}
              >
                {busyAction === "cloud-waitlist" ? "提交中" : "提交托管预约"}
              </button>
              <button type="button" className="btn" onClick={() => cloudDialogRef.current?.close()}>
                返回工作台
              </button>
            </div>
          </form>
        </div>
          </>
        )}
      </dialog>
    </>
  );
});
