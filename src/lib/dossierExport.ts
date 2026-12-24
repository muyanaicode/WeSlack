/**
 * Offline printable dossier builder and native print dispatcher.
 * Produces clean system-font HTML without external stylesheets or scripts.
 */
export interface DossierSection {
  heading: string;
  bullets: string[];
}

export interface DossierPayload {
  title: string;
  subtitle: string;
  circle?: string;
  generatedAt: string;
  summary?: string;
  facts?: string[];
  commitments?: string[];
  timeline?: Array<{ when: string; label: string; detail: string }>;
  sections?: DossierSection[];
}

export function escapeHtml(raw: string): string {
  return raw
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

function renderListSection(heading: string, items: string[]): string {
  if (items.length === 0) return "";
  const listHtml = items.map((item) => `<li>${escapeHtml(item)}</li>`).join("");
  return `<section class="block"><h2>${escapeHtml(heading)}</h2><ul class="bullet-list">${listHtml}</ul></section>`;
}

export function buildDossierHtml(payload: DossierPayload): string {
  const safeTitle = escapeHtml(payload.title || "未命名简档");
  const safeSubtitle = escapeHtml(payload.subtitle || "");
  const safeCircle = payload.circle ? escapeHtml(payload.circle) : "";
  const safeGeneratedAt = escapeHtml(payload.generatedAt);

  const summaryHtml = payload.summary?.trim()
    ? `<section class="block"><h2>概况摘要</h2><p class="summary">${escapeHtml(payload.summary.trim())}</p></section>`
    : "";

  const factsHtml = payload.facts ? renderListSection("关键事实", payload.facts) : "";
  const commitmentsHtml = payload.commitments
    ? renderListSection("约定与偏好", payload.commitments)
    : "";

  const timelineHtml =
    payload.timeline && payload.timeline.length > 0
      ? `<section class="block"><h2>往来脉络</h2><ol class="timeline">${payload.timeline
          .map(
            (ev) =>
              `<li class="timeline-row"><span class="timeline-when">${escapeHtml(ev.when)}</span><div class="timeline-body"><strong>${escapeHtml(ev.label)}</strong>${ev.detail ? `<p>${escapeHtml(ev.detail)}</p>` : ""}</div></li>`,
          )
          .join("")}</ol></section>`
      : "";

  const extraSectionsHtml = (payload.sections ?? [])
    .map((sec) => renderListSection(sec.heading, sec.bullets))
    .join("");

  return `<!doctype html>
<html lang="zh-CN">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>${safeTitle} · WeSlack 简档</title>
  <style>
    @page {
      size: A4;
      margin: 16mm;
    }
    *, *::before, *::after {
      box-sizing: border-box;
    }
    html, body {
      margin: 0;
      padding: 0;
      background: #ffffff;
      color: #14171a;
      font-family: "PingFang SC", -apple-system, BlinkMacSystemFont, "Hiragino Sans GB", "Noto Sans SC", system-ui, sans-serif;
      font-size: 13px;
      line-height: 1.6;
      -webkit-font-smoothing: antialiased;
    }
    .sheet {
      max-width: 720px;
      margin: 0 auto;
      padding: 20px 16px 28px;
    }
    .header {
      border-bottom: 1.5px solid #04783b;
      padding-bottom: 12px;
      margin-bottom: 18px;
    }
    .eyebrow {
      font-size: 11px;
      color: #04783b;
      font-weight: 600;
      letter-spacing: 0.04em;
      margin-bottom: 4px;
    }
    h1 {
      margin: 0;
      font-size: 20px;
      line-height: 1.25;
      letter-spacing: -0.02em;
      color: #14171a;
    }
    .subtitle {
      margin: 4px 0 0;
      font-size: 13px;
      color: #525960;
    }
    .meta {
      margin-top: 8px;
      display: flex;
      flex-wrap: wrap;
      gap: 10px;
      font-size: 11px;
      color: #525960;
      font-family: "SF Mono", ui-monospace, Menlo, Consolas, monospace;
    }
    .circle-tag {
      border: 0.5px solid #04783b;
      color: #04783b;
      border-radius: 4px;
      padding: 1px 6px;
      font-family: "PingFang SC", -apple-system, BlinkMacSystemFont, "Hiragino Sans GB", "Noto Sans SC", system-ui, sans-serif;
    }
    .block {
      margin-top: 16px;
      break-inside: avoid;
    }
    h2 {
      margin: 0 0 8px;
      font-size: 13px;
      font-weight: 600;
      color: #14171a;
      border-left: 3px solid #04783b;
      padding-left: 8px;
    }
    .summary {
      margin: 0;
      padding: 10px 12px;
      background: #f6f7f8;
      border-radius: 4px;
      white-space: pre-wrap;
    }
    .bullet-list {
      margin: 0;
      padding-left: 18px;
    }
    .bullet-list li {
      margin-bottom: 4px;
      overflow-wrap: anywhere;
    }
    .timeline {
      list-style: none;
      margin: 0;
      padding: 0;
      border-top: 0.5px solid #d5dae0;
    }
    .timeline-row {
      display: grid;
      grid-template-columns: 116px minmax(0, 1fr);
      gap: 10px;
      padding: 7px 0;
      border-bottom: 0.5px solid #e4e7eb;
      break-inside: avoid;
    }
    .timeline-when {
      font-size: 11px;
      color: #525960;
      font-family: "SF Mono", ui-monospace, Menlo, Consolas, monospace;
    }
    .timeline-body p {
      margin: 2px 0 0;
      color: #3d444b;
      overflow-wrap: anywhere;
    }
    .footer {
      margin-top: 24px;
      padding-top: 10px;
      border-top: 0.5px solid #d5dae0;
      font-size: 11px;
      color: #6b7280;
      display: flex;
      justify-content: space-between;
      gap: 8px;
    }
    @media print {
      .sheet {
        max-width: none;
        padding: 0;
      }
      .summary {
        background: #f6f7f8;
        print-color-adjust: exact;
        -webkit-print-color-adjust: exact;
      }
    }
  </style>
</head>
<body>
  <main class="sheet">
    <header class="header">
      <div class="eyebrow">WeSlack 本地简档</div>
      <h1>${safeTitle}</h1>
      ${safeSubtitle ? `<p class="subtitle">${safeSubtitle}</p>` : ""}
      <div class="meta">
        ${safeCircle ? `<span class="circle-tag">${safeCircle}</span>` : ""}
        <span>生成时间：${safeGeneratedAt}</span>
      </div>
    </header>
    ${summaryHtml}
    ${factsHtml}
    ${commitmentsHtml}
    ${timelineHtml}
    ${extraSectionsHtml}
    <footer class="footer">
      <span>由 WeSlack 本地离线生成，未经过外部网络</span>
      <span>${safeGeneratedAt}</span>
    </footer>
  </main>
</body>
</html>`;
}

export function printDossier(payload: DossierPayload): "window" | "iframe" | "blocked" {
  if (typeof window === "undefined" || typeof document === "undefined") {
    return "blocked";
  }

  const html = buildDossierHtml(payload);

  try {
    const popup = window.open("", "_blank", "width=860,height=960");
    if (popup && popup.document) {
      popup.opener = null;
      popup.document.open();
      popup.document.write(html);
      popup.document.close();
      popup.focus();
      popup.print();
      return "window";
    }
  } catch (err) {
    console.warn("[dossierExport] window.open print failed, falling back to iframe:", err);
  }

  try {
    const iframe = document.createElement("iframe");
    iframe.className = "visually-hidden";
    iframe.setAttribute("aria-hidden", "true");
    iframe.title = "简档打印预览";
    document.body.appendChild(iframe);

    const frameDoc = iframe.contentDocument;
    const frameWin = iframe.contentWindow;
    if (!frameDoc || !frameWin) {
      iframe.remove();
      return "blocked";
    }

    frameDoc.open();
    frameDoc.write(html);
    frameDoc.close();
    frameWin.focus();
    frameWin.print();

    window.setTimeout(() => {
      iframe.remove();
    }, 60_000);
    return "iframe";
  } catch (err) {
    console.warn("[dossierExport] iframe print fallback failed:", err);
    return "blocked";
  }
}
