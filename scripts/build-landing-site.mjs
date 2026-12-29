#!/usr/bin/env node
/**
 * Builds the static flagship marketing & download site for https://weslack.paibaowork.com
 * Single Sources of Truth:
 *   - design/tokens.css           (exact design tokens, zero raw hex / zero gradients in styles.css)
 *   - src/catalog/plans.json      (exact commercial pricing, quotas, compliance pledge)
 *   - docs/evidence/screenshots/  (real desktop workbench screenshot)
 *   - design/brand/               (official geometric vector mark)
 */
import { copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const REPO_ROOT = resolve(fileURLToPath(new URL("..", import.meta.url)));
const SITE_DIR = join(REPO_ROOT, "docs/site");
const PUBLIC_DIR = join(SITE_DIR, "public");
const ASSETS_DIR = join(PUBLIC_DIR, "assets");

const PKG_VERSION = JSON.parse(readFileSync(join(REPO_ROOT, "package.json"), "utf8")).version;
export const RELEASE_VERSION = `v${PKG_VERSION}`;
export const RELEASE_ASSET_NAME = `WeSlack-${PKG_VERSION}-macos-universal.dmg`;
export const SITE_ORIGIN = "https://weslack.paibaowork.com";
export const GITHUB_REPO_URL = "https://github.com/muyanaicode/WeSlack";
export const GITHUB_RELEASES_URL = `${GITHUB_REPO_URL}/releases/tag/${RELEASE_VERSION}`;
export const GITHUB_DOWNLOAD_URL = `${GITHUB_REPO_URL}/releases/download/${RELEASE_VERSION}/${RELEASE_ASSET_NAME}`;

function esc(str) {
  return String(str ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

/**
 * Translates engineering-heavy strings from src/catalog/plans.json into
 * buyer-outcome language (FM-072), keeping every price, quota, and fact verbatim.
 */
function toBuyerHighlight(raw) {
  const map = new Map([
    [
      "完整 Tauri 2.0 原生桌面个人分身工作台与本地只读白名单全模态接入（文字/图片/合并转发/离线语音）",
      "macOS 原生桌面贴边分身，本地只读吃透你勾选工作群的文字、截图、多层合并转发与长语音",
    ],
    [
      "单文件 SQLite WAL + 结巴中文分词 FTS5 + 向量 RRF 毫秒级混合检索与人物事项长期记忆",
      "毫秒级中文全文与语义联合检索，自动沉淀客户人物与项目事项长期记忆并预警前后报价冲突",
    ],
    [
      "内置 6 个标准只读 MCP 工具供桌面智能体按需查询聊天记录与长期记忆档案",
      "本机隐私白名单隔离，家人群物理锁死不外流，支持随时授权本机智能体只读调用记忆档案",
    ],
    [
      "本机 ACP 多执行器自主派单、技能生态自动挂载与 2 秒剪贴板回传闭环",
      "免配云端密钥直连本机已装智能体改合同、配资料，拟好纯人话回复 2 秒装填剪贴板回微信",
    ],
    [
      "开箱即用职场专调中文聚类与行动项抽取网关，免配 API Key（出站本地脱敏，零服务端留存）",
      "开箱即用的职场中文对话折叠与行动项提取服务，免配模型密钥，出站前自动本地脱敏且云端零留存",
    ],
    [
      "端到端加密（AES-256-GCM）跨设备同步结构化待办卡片与手机端每日晨报",
      "端到端加密跨设备同步待办卡片与手机端每日晨报，离开电脑也不漏掉关键客户节点",
    ],
    [
      "飞书多维表格与 Notion 官方 OAuth 一键授权及完成态双向回写，免手配 Webhook",
      "一键授权同步飞书、企业微信、钉钉与 Notion，办妥状态双向更新，告别手工来回粘贴",
    ],
    [
      "内置外贸询盘（FOB 船期）、猎头寻访（薪资到岗期）、咨询交付三大行业提取模板",
      "内置外贸询盘跟单、猎头寻访推进、咨询交付三大行业业务模板，上线当天就能提效",
    ],
    [
      "团队统一飞书多维表格及 CRM 字段映射模板、共享额度账本与角色权限审计",
      "团队统一商机字段模板与权限审计，老板透明掌握交期与跟进节奏，同时守住员工私聊边界",
    ],
    [
      "企业专属 VPC 模型网关接入与强制屏幕视觉 OCR 零落盘合规策略锁",
      "企业专属隔离推理环境与零落盘视觉合规策略锁，满足金融、律所与大型制造合规要求",
    ],
    [
      "提供 Skill、MCP、A2A 与 CLI 四大标准受控入口，共用租户鉴权、计费与安全审计",
      "提供企业级统一权限鉴权、用量审计与多端协同受控接入，按组织架构灵活管理",
    ],
  ]);
  if (map.has(raw)) return map.get(raw);
  return raw
    .replace(/\b(Tauri 2\.0|SQLite WAL|FTS5|RRF|MCP|A2A|CLI|ACP|OAuth|Webhook|VPC|OCR|API Key|AES-256-GCM)\b/gi, "")
    .replace(/\s{2,}/g, " ")
    .replace(/（\s*）/g, "")
    .trim();
}

function toBuyerText(raw) {
  return String(raw ?? "")
    .replace(
      /适合开发者、Claude \/ Cursor \/ DSH 等 MCP 用户与本地自托管极客/g,
      "适合开发者、效率极客与本地优先个人用户",
    )
    .replace(
      /自备 OpenAI 或 DeepSeek 兼容 API Key，按实际消耗直付模型商/g,
      "支持免密钥直连本机已装智能体、离线本地模型或自备主流国产模型账号",
    )
    .replace(/50,000 条高维语义向量托管配额/g, "50,000 条跨群历史记忆托管容量")
    .replace(/独享 VPC 模型推理网关/g, "独享企业专属隔离推理网关")
    .replace(/（AES-256-GCM）/g, "")
    .replace(/\s{2,}/g, " ")
    .trim();
}

function renderPlansHtml(catalog) {
  return catalog.plans
    .map((plan) => {
      const isOss = plan.cta_mode === "active_oss";
      const ctaHref = isOss
        ? "/download/macos"
        : `${catalog.waitlist.github_issue_url}?labels=${encodeURIComponent(catalog.waitlist.issue_label)}&title=${encodeURIComponent(`[WeSlack 方案咨询] ${plan.name}`)}`;
      const ctaLabel = isOss ? "立即免费下载 macOS 版" : plan.cta_label;
      const highlightsHtml = plan.highlights
        .map((h) => `<li>${esc(toBuyerHighlight(h))}</li>`)
        .join("\n              ");
      return `          <article class="plan-card${isOss ? " plan-card-featured" : ""}">
            <div class="plan-head">
              <div>
                <span class="badge${isOss ? " badge-accent" : ""}">${esc(plan.badge)}</span>
                <h3 class="plan-name">${esc(plan.name)}</h3>
              </div>
              <div class="plan-price">
                <span class="price-figure tabular">${esc(plan.price_label)}</span>
                <span class="price-unit">${esc(plan.billing_unit)}</span>
              </div>
            </div>
            <p class="plan-audience">${esc(toBuyerText(plan.target_audience))}</p>
            <p class="plan-meta">${esc(toBuyerText(plan.annual_note))}；${esc(toBuyerText(plan.quota_note))}</p>
            <ul class="plan-list">
              ${highlightsHtml}
            </ul>
            <a class="btn ${isOss ? "btn-primary" : "btn-secondary"} plan-cta" href="${esc(ctaHref)}"${isOss ? "" : ' target="_blank" rel="noopener noreferrer"'}>${esc(ctaLabel)}</a>
          </article>`;
    })
    .join("\n");
}

function renderMicroSculpturesHtml() {
  const tiles = [
    {
      title: "每日聚焦 ≤5 卡",
      sub: "380 条杂音收敛成 3–5 件拍板成品",
      art: `<div class="tile-art tile-art-pulse" aria-hidden="true">
              <div class="art-card art-card-ghost"></div>
              <div class="art-card art-card-mid"></div>
              <div class="art-card art-card-front">
                <span class="art-dot art-dot-live"></span>
                <span class="art-bar art-bar-lg"></span>
                <span class="art-pill-accent">≤5</span>
              </div>
            </div>`,
    },
    {
      title: "一句话改大脑",
      sub: "像发微信一样立规矩，支持一键撤销",
      art: `<div class="tile-art tile-art-brain" aria-hidden="true">
              <div class="art-bubble">只看报价，其他静音</div>
              <div class="art-diff-chip">
                <span class="art-dot art-dot-live"></span>
                <span>已更新 · 规矩</span>
                <span class="art-undo-tag">撤销</span>
              </div>
            </div>`,
    },
    {
      title: "长语音直译",
      sub: "50 秒方言语音本机离线转字",
      art: `<div class="tile-art tile-art-voice" aria-hidden="true">
              <div class="art-wave">
                <span class="wave-bar w-1"></span><span class="wave-bar w-2"></span><span class="wave-bar w-3"></span><span class="wave-bar w-4"></span><span class="wave-bar w-2"></span><span class="wave-bar w-3"></span>
                <span class="mono art-sec">48″</span>
              </div>
              <div class="art-transcript">周三前确认 26.8 万含税报价</div>
            </div>`,
    },
    {
      title: "合并转发拆解",
      sub: "十层聊天记录自动展开还原脉络",
      art: `<div class="tile-art tile-art-forward" aria-hidden="true">
              <div class="art-layer art-layer-1">合同 v3 · 12 条合并转发</div>
              <div class="art-layer art-layer-2">第 6.2 条违约上限变动</div>
              <div class="art-layer art-layer-3">已标注 3 处修订建议</div>
            </div>`,
    },
    {
      title: "报价冲突预警",
      sub: "跨群记住历史底价，压价即刻提醒",
      art: `<div class="tile-art tile-art-conflict" aria-hidden="true">
              <div class="art-price-row">
                <span class="mono art-price-old">26.8万</span>
                <span class="art-arrow">→</span>
                <span class="mono art-price-new">24.5万</span>
              </div>
              <div class="art-warn-chip">差额 2.3 万 · 冲突预警</div>
            </div>`,
    },
    {
      title: "家人群物理锁死",
      sub: "私密对话本机硬隔离，零外发风险",
      art: `<div class="tile-art tile-art-lock" aria-hidden="true">
              <div class="art-lock-badge">
                <svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/></svg>
              </div>
              <span class="art-lock-caption">仅留本机 · 永不外发</span>
            </div>`,
    },
    {
      title: "2 秒回传微信",
      sub: "拟好人话装填剪贴板，⌘V 粘贴即发",
      art: `<div class="tile-art tile-art-keycap" aria-hidden="true">
              <div class="art-key-group">
                <span class="art-mini-key mono">⌘</span>
                <span class="art-mini-key art-mini-key-accent mono">V</span>
              </div>
              <span class="art-lock-caption">由你亲自确认发出</span>
            </div>`,
    },
    {
      title: "离线全本机",
      sub: "断网亦可运行，聊天原文 0 上传",
      art: `<div class="tile-art tile-art-local" aria-hidden="true">
              <div class="art-local-frame">
                <span class="art-dot art-dot-live"></span>
                <span class="mono art-local-code">100% LOCAL</span>
              </div>
              <span class="art-lock-caption">原库永不出电脑</span>
            </div>`,
    },
  ];

  return tiles
    .map(
      (t) => `          <article class="feature-tile">
            <div class="tile-stage">
              ${t.art}
            </div>
            <div class="tile-copy">
              <h3>${esc(t.title)}</h3>
              <p>${esc(t.sub)}</p>
            </div>
          </article>`,
    )
    .join("\n");
}

function buildIndexHtml(catalog) {
  const jsonLd = {
    "@context": "https://schema.org",
    "@type": "SoftwareApplication",
    name: "WeSlack",
    applicationCategory: "BusinessApplication",
    operatingSystem: "macOS 13.0+",
    softwareVersion: RELEASE_VERSION,
    url: `${SITE_ORIGIN}/`,
    downloadUrl: `${SITE_ORIGIN}/download/macos`,
    codeRepository: GITHUB_REPO_URL,
    license: "https://opensource.org/licenses/MIT",
    description:
      "长在桌面微信旁的本地个人智能体分身。0 迁移、0 封号、原始聊天 100% 留在本机，3 分钟读懂工作群语音、截图与合并转发，每天只给你 3–5 件该拍板的事，2 秒剪贴板回传得体回复。",
    offers: {
      "@type": "Offer",
      price: "0",
      priceCurrency: "CNY",
    },
    publisher: {
      "@type": "Organization",
      name: catalog.brand,
      url: "https://www.paibaowork.com",
    },
  };

  return `<!doctype html>
<html lang="zh-CN">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <meta name="color-scheme" content="light dark">
  <script>
    try {
      var savedScheme = localStorage.getItem("weslack-color-scheme");
      if (savedScheme === "light" || savedScheme === "dark") {
        document.querySelector('meta[name="color-scheme"]').setAttribute("content", savedScheme);
        document.documentElement.dataset.theme = savedScheme;
      }
    } catch (err) {
      /* storage unavailable */
    }
  </script>
  <title>WeSlack — 微信不用换，分身今天就上岗</title>
  <meta name="description" content="长在桌面微信旁的本地个人智能体分身。0 迁移、0 封号、原始聊天 100% 留在本机——3 分钟读懂工作群，每天只给你 3–5 件该拍板的事。MIT 开源免费下载。">
  <link rel="canonical" href="${SITE_ORIGIN}/">
  <link rel="icon" href="/assets/weslack-icon.svg" type="image/svg+xml">
  <meta property="og:type" content="website">
  <meta property="og:url" content="${SITE_ORIGIN}/">
  <meta property="og:title" content="WeSlack — 微信不用换，分身今天就上岗">
  <meta property="og:description" content="长在桌面微信旁的本地个人智能体分身。0 迁移、0 封号、原始聊天 100% 留在本机，每天只给你 3–5 件该拍板的事。">
  <meta property="og:image" content="${SITE_ORIGIN}/assets/weslack-desktop.png">
  <meta name="twitter:card" content="summary_large_image">
  <link rel="stylesheet" href="/tokens.css">
  <link rel="stylesheet" href="/styles.css">
  <script type="application/ld+json">${JSON.stringify(jsonLd)}</script>
</head>
<body>
  <a class="skip-link" href="#main-content">跳到正文内容</a>

  <header class="floating-nav-wrap">
    <div class="floating-nav">
      <a class="brand" href="#top" aria-label="WeSlack 首页">
        <img src="/assets/weslack-icon.svg" alt="" width="22" height="22" class="brand-mark">
        <span class="brand-name">WeSlack</span>
        <span class="version-tag mono tabular">${RELEASE_VERSION}</span>
      </a>
      <nav class="header-nav" aria-label="页面导航">
        <a href="#pain">痛点</a>
        <a href="#features">能力</a>
        <a href="#advantages">对比</a>
        <a href="#value">方案</a>
      </nav>
      <div class="header-actions">
        <button type="button" class="icon-toggle-btn" id="page-theme-toggle" aria-label="切换页面浅色与深色模式" data-testid="page-theme-toggle">
          <span class="theme-icon-sun" aria-hidden="true">
            <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="4"/><path d="M12 2v2m0 16v2M4.93 4.93l1.41 1.41m11.32 11.32 1.41 1.41M2 12h2m16 0h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41"/></svg>
          </span>
          <span class="theme-icon-moon" aria-hidden="true">
            <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z"/></svg>
          </span>
        </button>
        <a class="nav-cta" href="/download/macos" data-testid="nav-download-btn">免费下载 macOS</a>
      </div>
    </div>
  </header>

  <main id="main-content">
    <section id="top" class="hero-section">
      <div class="container hero-center">
        <p class="hero-pill">
          <span class="live-dot" aria-hidden="true"></span>
          <span>桌面微信本地个人分身 · MIT 开源现已发布</span>
        </p>
        <h1 class="hero-title">微信不用换，分身今天就上岗</h1>
        <p class="hero-lead">长在桌面微信旁的本地个人智能体分身。0 迁移、0 封号、原始聊天 100% 留在本机——3 分钟读懂工作群，每天只给你 3–5 件该拍板的事。</p>

        <div class="keycap-row">
          <a class="keycap keycap-primary" href="/download/macos" data-testid="hero-download-btn">
            <span class="keycap-top">
              <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="7 10 12 15 17 10"/><line x1="12" y1="15" x2="12" y2="3"/></svg>
              <span class="keycap-title">macOS 通用安装包 · 免费下载</span>
            </span>
            <span class="keycap-sub mono tabular">${RELEASE_VERSION} · Apple Silicon &amp; Intel · 今天可用</span>
          </a>
          <a class="keycap keycap-secondary" href="${GITHUB_REPO_URL}" target="_blank" rel="noopener noreferrer" data-testid="hero-github-btn">
            <span class="keycap-top">
              <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9 19c-5 1.5-5-2.5-7-3m14 6v-3.87a3.37 3.37 0 0 0-.94-2.61c3.14-.35 6.44-1.54 6.44-7A5.44 5.44 0 0 0 20 4.77 5.07 5.07 0 0 0 19.91 1S18.73.65 16 2.48a13.38 13.38 0 0 0-7 0C6.27.65 5.09 1 5.09 1A5.07 5.07 0 0 0 5 4.77a5.44 5.44 0 0 0-1.5 3.78c0 5.42 3.3 6.61 6.44 7A3.37 3.37 0 0 0 9 18.13V22"/></svg>
              <span class="keycap-title">GitHub 开源仓库</span>
            </span>
            <span class="keycap-sub">MIT 开源 · 代码透明可审计</span>
          </a>
        </div>

        <ul class="trust-facts" aria-label="核心信任事实">
          <li>不改微信进程</li>
          <li>绝不自动代发</li>
          <li>家人群物理锁死</li>
          <li>免密钥本机离线可用</li>
        </ul>
      </div>
    </section>

    <section id="pain" class="showcase-section">
      <div class="container">
        <div class="hardware-shell" id="live-theater" data-theater-theme="light" data-testid="hardware-theater">
          <div class="hardware-topbar">
            <div class="hardware-dots" aria-hidden="true">
              <span class="hw-dot"></span>
              <span class="hw-dot"></span>
              <span class="hw-dot hw-dot-emerald"></span>
              <span class="hw-window-title">WeSlack · 今日分身实景演练</span>
            </div>

            <div class="theater-tabs" role="tablist" aria-label="切换微信个人分身真实工作场景">
              <button type="button" role="tab" class="theater-tab" id="tab-pulse" aria-selected="true" data-scenario="pulse">每日精选 ≤5 卡</button>
              <button type="button" role="tab" class="theater-tab" id="tab-brain" aria-selected="false" tabindex="-1" data-scenario="brain">一句话改大脑</button>
              <button type="button" role="tab" class="theater-tab" id="tab-sidecar" aria-selected="false" tabindex="-1" data-scenario="sidecar">440px 贴边伴侣</button>
            </div>

            <div class="theater-theme-switch" role="group" aria-label="切换演练窗口明暗外观">
              <button type="button" class="theme-chip" data-theater-mode="light" aria-pressed="true">浅色</button>
              <button type="button" class="theme-chip" data-theater-mode="dark" aria-pressed="false">深色</button>
            </div>
          </div>

          <div class="hardware-stage">
            <div id="panel-pulse" class="theater-panel" role="tabpanel" aria-labelledby="tab-pulse">
              <div class="theater-split">
                <div class="theater-pane theater-pane-recessed">
                  <div class="pane-head">
                    <span class="pane-title">桌面微信 · 30 个工作群</span>
                    <span class="badge">386 条未读杂音</span>
                  </div>
                  <ul class="chaos-list">
                    <li class="chaos-row chaos-muted">
                      <span class="chaos-name">华东供应链交流大群</span>
                      <span class="chaos-msg">水群闲聊与广告转发 142 条（已自动静音）</span>
                    </li>
                    <li class="chaos-row chaos-muted">
                      <span class="chaos-name">顺丰与物流通知群</span>
                      <span class="chaos-msg">常规揽收推送 68 条（已折叠不打扰）</span>
                    </li>
                    <li class="chaos-row chaos-hot">
                      <span class="chaos-name">宁波外贸大客户跟单群</span>
                      <span class="chaos-msg">张总发来 48 秒语音 + 新报价图：要求 24.5 万含税、账期 45 天</span>
                    </li>
                    <li class="chaos-row chaos-hot">
                      <span class="chaos-name">华东研发交付项目群</span>
                      <span class="chaos-msg">周总甩来 12 条合并转发 + 合同 v3，问明天能否签字</span>
                    </li>
                    <li class="chaos-row">
                      <span class="chaos-name">财税顾问陈会计</span>
                      <span class="chaos-msg">54 秒语音：周三 16:00 前需补齐本月个税清单</span>
                    </li>
                  </ul>
                </div>

                <div class="theater-pane theater-pane-porcelain">
                  <div class="pane-head">
                    <span class="pane-title">
                      <span class="live-dot" aria-hidden="true"></span>
                      <span>今日精选（3）</span>
                    </span>
                    <span class="badge badge-accent">已为你挡掉 383 条杂音</span>
                  </div>

                  <article class="sim-card sim-card-focus">
                    <div class="sim-card-head">
                      <span class="badge badge-warn">报价冲突预警</span>
                      <span class="sim-contact">宁波外贸大客户跟单群</span>
                      <span class="mono sim-time">2 分钟前</span>
                    </div>
                    <p class="sim-verdict">上周二已定底价 26.8 万不打折、账期上限 30 天。客户本次口头压价差额 2.3 万，已为你配好最新阶梯价对照表。</p>
                    <div class="sim-reply">
                      <span class="sim-reply-tag">按你日常口吻拟好（绝不自动代发）</span>
                      <p id="theater-reply-text">张总好，刚听完您语音。26.8 万含模具分摊已是底价确实降不了，账期我帮您按 30 天向财务申请，先发您阶梯价对照表方便同步。</p>
                    </div>
                    <div class="sim-actions">
                      <button type="button" class="btn btn-primary btn-sm" id="theater-copy-btn" data-testid="demo-copy-btn">体验 2 秒装填回复</button>
                      <span class="sim-feedback" id="theater-copy-feedback" role="status" aria-live="polite">切回微信按 ⌘V 粘贴即发</span>
                    </div>
                  </article>

                  <div class="sim-mini-row">
                    <span class="badge badge-accent">合并转发已拆</span>
                    <span>周总合同 v3 第 6.2 条违约上限由 10% 改为 25%，已备好 3 处修订建议</span>
                  </div>
                  <div class="sim-mini-row">
                    <span class="badge">长语音防漏单</span>
                    <span>陈会计 54 秒语音已本机转字：周三 16:00 前补报个税清单</span>
                  </div>
                </div>
              </div>
            </div>

            <div id="panel-brain" class="theater-panel" role="tabpanel" aria-labelledby="tab-brain" hidden>
              <div class="theater-brain-stage">
                <div class="pane-head">
                  <span class="pane-title">统一对话主线 · 说一句人话即改分身大脑</span>
                  <span class="badge badge-accent">零表单配置 · 随时可撤销</span>
                </div>
                <div class="sim-chat-user">
                  <span class="sim-role">你</span>
                  <p>以后顺丰和推广群直接静音，张总那边只要报价有变动第一时间提醒我。</p>
                </div>
                <div class="sim-chat-agent">
                  <span class="sim-role">WeSlack 分身</span>
                  <p>记住了。已把顺丰与推广类群聊设为静默不打扰，并为你建好「张总报价变动」实时盯梢。</p>
                  <div class="sim-diff-card" id="sim-diff-card">
                    <div class="sim-diff-head">
                      <span class="badge badge-accent" id="sim-diff-badge">已更新 · 盯梢与规矩</span>
                      <span class="mono sim-time">刚刚生效</span>
                    </div>
                    <p class="sim-diff-body" id="sim-diff-body">新增静音规则「顺丰 / 推广通知群」；新增重点盯梢「张总 · 报价 / 折扣 / 账期变动立即提醒」。</p>
                    <div class="sim-actions">
                      <button type="button" class="btn btn-secondary btn-sm" id="sim-diff-undo-btn" data-testid="theater-undo-btn">撤销这次改动</button>
                      <span class="sim-feedback" id="sim-diff-status" role="status" aria-live="polite">明文存于本机大脑，随时可改可撤</span>
                    </div>
                  </div>
                </div>
              </div>
            </div>

            <div id="panel-sidecar" class="theater-panel" role="tabpanel" aria-labelledby="tab-sidecar" hidden>
              <div class="theater-sidecar-stage">
                <div class="theater-pane theater-pane-recessed">
                  <div class="pane-head">
                    <span class="pane-title">桌面微信窗口（左侧）</span>
                    <span class="badge">原生微信 0 改动</span>
                  </div>
                  <div class="wechat-mock-bubble">
                    <span class="sim-contact">张总 · 宁波外贸客户</span>
                    <p>语音 48″：小陈啊，这批五金件如果能做到 24.5 万含税、账期 45 天，我们下周直接下首单。</p>
                  </div>
                  <div class="wechat-mock-input">
                    <span>按 ⌘V 直接粘贴分身拟好的回复，你确认后回车发出…</span>
                  </div>
                </div>

                <div class="theater-pane theater-pane-porcelain sidecar-narrow-mock">
                  <div class="pane-head">
                    <span class="pane-title">
                      <span class="live-dot" aria-hidden="true"></span>
                      <span>WeSlack 440px 贴边</span>
                    </span>
                    <span class="mono sim-time">⌘\\ 贴边</span>
                  </div>
                  <article class="sim-card sim-card-focus">
                    <div class="sim-card-head">
                      <span class="badge badge-warn">报价压价</span>
                      <span class="sim-contact">张总</span>
                    </div>
                    <p class="sim-verdict">语音已离线转字：低于上周定版 26.8 万底价 2.3 万。</p>
                    <p class="sim-citation">原话出处：宁波外贸大客户跟单群 · 语音转字 48″</p>
                    <div class="sim-actions">
                      <button type="button" class="btn btn-primary btn-sm" id="sidecar-copy-btn">复制并切回微信</button>
                    </div>
                  </article>
                  <div class="sim-single-bar">
                    <span>问聊天里的事、立规矩，或说「帮我盯住…」</span>
                    <span class="badge badge-accent">发给分身</span>
                  </div>
                </div>
              </div>
            </div>
          </div>
        </div>

        <div class="pain-header-grid">
          <div class="section-intro">
            <p class="eyebrow">为什么必须长在微信旁边</p>
            <h2 class="section-title">客户、老板和供应链都在微信里，谁会为了用 AI 换一套聊天软件？</h2>
            <p class="section-desc">另起炉灶的新 AI 聊天工具永远过不了迁移这道坎；网页 AI 又是个失忆局外人。WeSlack 选择零侵入贴在桌面微信身旁，不劝任何人换软件，当天下载当天替你防漏单、保毛利。</p>
          </div>
          <ol class="pain-grid">
            <li class="pain-card">
              <span class="pain-num mono tabular">01</span>
              <h3>长语音 + 多层合并转发，埋掉真商机</h3>
              <p>开会听不了 50 秒语音，报价截图搜不到，合并转发里藏着截止期——等想起早已错过客户成交窗口。</p>
            </li>
            <li class="pain-card">
              <span class="pain-num mono tabular">02</span>
              <h3>同一客户散在四个群，前后报价自相矛盾</h3>
              <p>对客群、内部小群、私聊各说各话，定版底价被刷屏淹没，同事随口报出旧价直接丢掉订单毛利。</p>
            </li>
            <li class="pain-card">
              <span class="pain-num mono tabular">03</span>
              <h3>200 条待办看板只是焦虑放大器</h3>
              <p>传统提醒工具只会堆红点，核查 AI 猜测比自己翻群还累。真分身只交付 3–5 件已办好的成品等你拍板。</p>
            </li>
            <li class="pain-card">
              <span class="pain-num mono tabular">04</span>
              <h3>外挂封号与云端泄密，主力号赌不起</h3>
              <p>注入微信进程或把私聊全量上传陌生云端，一旦封号十年客户与人脉清零。WeSlack 全程只读留驻本机。</p>
            </li>
          </ol>
        </div>

        <figure class="workbench-frame">
          <img
            src="/assets/weslack-desktop.png"
            alt="WeSlack 桌面端真实工作台界面：沉浸式今日分身精选流、活体对话与侧边贴靠体验"
            width="1440"
            height="900"
            fetchpriority="high"
            class="workbench-img"
          >
          <figcaption class="workbench-caption">
            <span>真实 macOS 桌面客户端：支持 440px 微信贴边窄栏与 1180px 宽屏工作台一键切换</span>
            <a href="${GITHUB_RELEASES_URL}" target="_blank" rel="noopener noreferrer">查看 ${RELEASE_VERSION} 更新日志</a>
          </figcaption>
        </figure>
      </div>
    </section>

    <section id="features" class="section">
      <div class="container">
        <div class="section-head section-head-center">
          <p class="eyebrow">八大核心能力</p>
          <h2 class="section-title">安静替你把微信里的 95% 苦力活干完</h2>
          <p class="section-desc">每一项能力都长在桌面微信的真实业务闭环里：只读感知、透明记忆、自然语言调教、2 秒回传成交。</p>
        </div>

        <div class="feature-matrix">
${renderMicroSculpturesHtml()}
        </div>
      </div>
    </section>

    <section id="advantages" class="section section-alt">
      <div class="container">
        <div class="section-head">
          <p class="eyebrow">硬核对比</p>
          <h2 class="section-title">为什么敢在主力微信号旁 24 小时安心常驻？</h2>
          <p class="section-desc">既不用劝客户换新聊天软件，也不用拿主力账号安全与私密聊天去赌效率。</p>
        </div>

        <div class="table-scroll" role="region" aria-label="方案对比表" tabindex="0">
          <table class="compare-table">
            <thead>
              <tr>
                <th scope="col">关键维度</th>
                <th scope="col" class="col-weslack">WeSlack 本地微信分身</th>
                <th scope="col">另起炉灶的新 AI 聊天软件</th>
                <th scope="col">网页 AI 手工复制粘贴</th>
                <th scope="col">注入式微信外挂</th>
              </tr>
            </thead>
            <tbody>
              <tr>
                <th scope="row">客户迁移成本</th>
                <td class="col-weslack"><strong>0 迁移</strong>：客户继续用微信，今天装好就能接单</td>
                <td>极高：要说服客户与合作伙伴全员换软件</td>
                <td>无迁移，但每天当手工复制粘贴工</td>
                <td>无迁移，但封号代价无法承受</td>
              </tr>
              <tr>
                <th scope="row">账号安全与风控</th>
                <td class="col-weslack"><strong>只读不写</strong>：不改微信、不注入内存、由你确认发出</td>
                <td>独立账号体系，无法直连微信客群</td>
                <td>安全，但高频切换极其耗神</td>
                <td>极高风险：拦截内存或秒回极易永久封号</td>
              </tr>
              <tr>
                <th scope="row">聊天隐私边界</th>
                <td class="col-weslack"><strong>100% 留在本机</strong>：家人群物理锁死，明文大脑随时可删</td>
                <td>全量消息托管在第三方云端服务器</td>
                <td>手工粘贴原文直接暴露给外部网页</td>
                <td>多数全量上传未知云端服务器</td>
              </tr>
              <tr>
                <th scope="row">商机与防漏单</th>
                <td class="col-weslack"><strong>每日 ≤5 张成品卡</strong>：跨群追踪报价冲突、约定与长语音</td>
                <td>仅限该软件内少数好友，看不到微信主战场</td>
                <td>每次新开对话就失忆，查不出报价矛盾</td>
                <td>机械关键词群发，容易说错话丢客户</td>
              </tr>
              <tr>
                <th scope="row">现在能否用上</th>
                <td class="col-weslack"><strong>今天就下载（MIT 开源）</strong>：macOS 通用安装包即刻运行</td>
                <td>多数仍在排队预约或仅限演示</td>
                <td>可用但无记忆、无主动盯梢</td>
                <td>闭源灰产，随时失效</td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>
    </section>

    <section id="value" class="section">
      <div class="container">
        <div class="section-head">
          <p class="eyebrow">商业价值与透明方案</p>
          <h2 class="section-title">把每天被微信切碎的 90 分钟，还给真正成交的决策</h2>
          <p class="section-desc">单机个人分身核心永久 MIT 开源免费；需要免配置托管、跨端晨报或团队商机协同看板时，再按需升级。</p>
        </div>

        <div class="value-strip">
          <div class="value-metric">
            <span class="metric-num mono tabular">3–5 件</span>
            <span class="metric-label">每天只交付最关键的客户询盘与拍板成品，告别红点焦虑</span>
          </div>
          <div class="value-metric">
            <span class="metric-num mono tabular">2 秒</span>
            <span class="metric-label">拟好真人短句回复一键装填剪贴板，切回微信粘贴发出</span>
          </div>
          <div class="value-metric">
            <span class="metric-num mono tabular">¥0</span>
            <span class="metric-label">开源单机核心永久免费，核心功能不阉割、源码可审计</span>
          </div>
        </div>

        <div class="plans-grid">
${renderPlansHtml(catalog)}
        </div>

        <p class="compliance-note">${esc(toBuyerText(catalog.compliance_pledge))}</p>
      </div>
    </section>
  </main>

  <footer class="signature-footer">
    <div class="container footer-top">
      <div class="footer-hero">
        <p class="footer-eyebrow">今天就把微信分身请上桌面</p>
        <h2 class="footer-headline">不换软件，不丢客户，聊天 100% 留给自己。</h2>
        <div class="footer-cta-row">
          <a class="footer-keycap-primary" href="/download/macos" data-testid="footer-download-btn">
            <span>下载 macOS 通用安装包（${RELEASE_VERSION}）</span>
          </a>
          <a class="footer-keycap-ghost" href="${GITHUB_REPO_URL}" target="_blank" rel="noopener noreferrer" data-testid="footer-github-btn">
            <span>GitHub 开源仓库</span>
          </a>
        </div>
        <div class="footer-clone-bar">
          <span class="mono" id="repo-url-text">${GITHUB_REPO_URL}</span>
          <button type="button" class="footer-copy-btn" id="copy-repo-btn" data-testid="copy-repo-btn">复制开源地址</button>
        </div>
      </div>

      <div class="footer-cols">
        <div class="footer-col">
          <h3>下载与使用</h3>
          <a href="/download/macos">macOS 通用版下载</a>
          <a href="#pain">微信实景演练</a>
          <a href="#features">八大核心能力</a>
          <a href="#value">开源与商业方案</a>
        </div>
        <div class="footer-col">
          <h3>开源与隐私</h3>
          <a href="${GITHUB_REPO_URL}" target="_blank" rel="noopener noreferrer">GitHub 源码仓库</a>
          <a href="${GITHUB_RELEASES_URL}" target="_blank" rel="noopener noreferrer">版本更新日志</a>
          <a href="${GITHUB_REPO_URL}/issues" target="_blank" rel="noopener noreferrer">反馈业务场景</a>
          <a href="${GITHUB_REPO_URL}/blob/main/LICENSE" target="_blank" rel="noopener noreferrer">MIT 开源协议</a>
        </div>
        <div class="footer-col">
          <h3>合规声明</h3>
          <span class="footer-meta">由 ${esc(catalog.brand)} 开源维护</span>
          <span class="footer-meta">零侵入只读 · 原始记录不出电脑</span>
          <a href="https://beian.miit.gov.cn/" target="_blank" rel="noopener noreferrer">京ICP备2026022436号</a>
        </div>
      </div>
    </div>

    <div class="footer-wordmark-wrap" aria-hidden="true">
      <svg class="footer-wordmark-svg" viewBox="0 0 1200 220" preserveAspectRatio="xMidYMid meet">
        <text x="600" y="182" text-anchor="middle" class="footer-wordmark-text">WESLACK</text>
      </svg>
    </div>
  </footer>

  <script src="/app.js" defer></script>
</body>
</html>
`;
}

function buildStylesCss() {
  return `/* WeSlack Flagship Landing Page — 100% token-pure consuming /tokens.css (zero raw hex, zero gradients) */
*,
*::before,
*::after {
  box-sizing: border-box;
}

:root {
  color-scheme: light dark;
}

:root:has(> head > meta[name="color-scheme"][content="dark"]) {
  color-scheme: dark;
}

:root:has(> head > meta[name="color-scheme"][content="light"]) {
  color-scheme: light;
}

html {
  scroll-behavior: smooth;
}

body {
  margin: 0;
  min-block-size: 100dvh;
  background-color: var(--color-bg);
  color: var(--color-text);
  font-family: var(--font-sans);
  font-size: var(--font-size-md);
  line-height: var(--line-height-body);
  -webkit-font-smoothing: antialiased;
  overflow-wrap: break-word;
}

img {
  display: block;
  max-inline-size: 100%;
  block-size: auto;
}

a {
  color: inherit;
  text-decoration: none;
}

.mono {
  font-family: var(--font-mono);
}

.tabular {
  font-variant-numeric: tabular-nums;
}

.skip-link {
  position: absolute;
  inset-block-start: -100%;
  inset-inline-start: var(--space-4);
  z-index: 100;
  display: inline-flex;
  align-items: center;
  min-block-size: 2.75rem;
  padding: var(--space-2) var(--space-4);
  border-radius: var(--radius-sm);
  background-color: var(--color-accent);
  color: var(--color-accent-contrast);
}

.skip-link:focus {
  inset-block-start: var(--space-2);
}

.container {
  inline-size: min(100% - var(--space-8), var(--layout-workspace-max));
  margin-inline: auto;
}

/* 1. Floating Translucent Centered Pill Nav (720px golden ratio pill) */
.floating-nav-wrap {
  position: sticky;
  inset-block-start: var(--space-3);
  z-index: 50;
  padding-inline: var(--space-4);
  pointer-events: none;
}

.floating-nav {
  pointer-events: auto;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-3);
  max-inline-size: 45rem;
  min-block-size: 3.125rem;
  margin-inline: auto;
  padding: var(--space-1-5) var(--space-2) var(--space-1-5) var(--space-3);
  border-radius: var(--radius-lg);
  border: var(--border-hairline) solid var(--color-border-hairline);
  background-color: var(--color-glass-nav);
  backdrop-filter: blur(var(--backdrop-blur-nav));
  -webkit-backdrop-filter: blur(var(--backdrop-blur-nav));
  box-shadow: var(--shadow-bevel-nav);
}

.brand {
  display: inline-flex;
  align-items: center;
  gap: var(--space-2);
  min-block-size: 2.25rem;
  font-weight: var(--font-weight-semibold);
  letter-spacing: var(--letter-spacing-display);
}

.brand-mark {
  border-radius: var(--radius-sm);
}

.brand-name {
  font-size: var(--font-size-md);
}

.version-tag {
  padding: var(--space-0-5) var(--space-1-5);
  border-radius: var(--radius-sm);
  border: var(--border-hairline) solid var(--color-border-hairline);
  background-color: var(--color-surface);
  color: var(--color-text-tertiary);
  font-size: var(--font-size-xs);
}

.header-nav {
  display: flex;
  align-items: center;
  gap: var(--space-5);
  font-size: var(--font-size-sm);
  color: var(--color-text-secondary);
}

.header-nav a {
  display: inline-flex;
  align-items: center;
  min-block-size: 2.25rem;
  transition: color var(--motion-duration) var(--motion-ease);
}

.header-actions {
  display: flex;
  align-items: center;
  gap: var(--space-1-5);
}

.icon-toggle-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  inline-size: 2.25rem;
  block-size: 2.25rem;
  border-radius: var(--radius-md);
  border: var(--border-hairline) solid var(--color-border-hairline);
  background-color: var(--color-surface);
  color: var(--color-text-secondary);
  cursor: pointer;
  box-shadow: var(--shadow-sm);
  transition: background-color var(--motion-duration) var(--motion-ease),
    color var(--motion-duration) var(--motion-ease);
}

.theme-icon-sun {
  display: none;
}

.theme-icon-moon {
  display: inline-flex;
}

@media (prefers-color-scheme: dark) {
  :root:not([data-theme="light"]) .theme-icon-sun {
    display: inline-flex;
  }
  :root:not([data-theme="light"]) .theme-icon-moon {
    display: none;
  }
}

html[data-theme="dark"] .theme-icon-sun {
  display: inline-flex;
}

html[data-theme="dark"] .theme-icon-moon {
  display: none;
}

.nav-cta {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  min-block-size: 2.25rem;
  padding: var(--space-1-5) var(--space-3);
  border-radius: var(--radius-md);
  background-color: var(--color-accent);
  color: var(--color-accent-contrast);
  font-size: var(--font-size-sm);
  font-weight: var(--font-weight-medium);
  box-shadow: var(--shadow-keycap-accent);
  transition: background-color var(--motion-duration) var(--motion-ease-spring),
    transform var(--motion-duration) var(--motion-ease-spring);
}

/* Focus rings */
.nav-cta:focus-visible,
.icon-toggle-btn:focus-visible,
.header-nav a:focus-visible,
.keycap:focus-visible,
.theater-tab:focus-visible,
.theme-chip:focus-visible,
.btn:focus-visible,
.footer-keycap-primary:focus-visible,
.footer-keycap-ghost:focus-visible,
.footer-copy-btn:focus-visible,
.footer-col a:focus-visible,
.workbench-caption a:focus-visible {
  outline: var(--focus-ring-width) solid var(--color-accent);
  outline-offset: var(--focus-ring-offset);
}

/* Living Presence Dot */
@keyframes calm-breath {
  0%, 100% {
    opacity: 1;
    transform: scale(1);
  }
  50% {
    opacity: 0.45;
    transform: scale(0.86);
  }
}

.live-dot {
  display: inline-block;
  inline-size: var(--space-2);
  block-size: var(--space-2);
  border-radius: var(--radius-sm);
  background-color: var(--color-brand-mark);
  animation: calm-breath var(--motion-duration-breath) var(--motion-ease) infinite;
}

/* 2. Editorial Centered Hero */
.hero-section {
  padding-block: clamp(2.5rem, 1.8rem + 2.5vw, 4rem) clamp(1.75rem, 1.25rem + 1.5vw, 2.75rem);
}

.hero-center {
  display: flex;
  flex-direction: column;
  align-items: center;
  text-align: center;
}

.hero-pill {
  display: inline-flex;
  align-items: center;
  gap: var(--space-2);
  margin: 0 0 var(--space-5);
  padding: var(--space-1-5) var(--space-3);
  border-radius: var(--radius-lg);
  border: var(--border-hairline) solid var(--color-border-hairline);
  background-color: var(--color-surface);
  color: var(--color-text-secondary);
  font-size: var(--font-size-xs);
  font-weight: var(--font-weight-medium);
  box-shadow: var(--shadow-sm);
}

.hero-title {
  margin: 0 0 var(--space-4);
  max-inline-size: 18ch;
  font-size: clamp(2.35rem, 1.35rem + 3.6vw, 4.35rem);
  font-weight: var(--font-weight-semibold);
  line-height: 1.14;
  letter-spacing: var(--letter-spacing-display);
  color: var(--color-text);
  text-wrap: balance;
}

.hero-title:lang(zh) {
  font-weight: var(--font-weight-medium);
  letter-spacing: 0;
}

.hero-lead {
  margin: 0 0 var(--space-6);
  max-inline-size: 46ch;
  color: var(--color-text-tertiary);
  font-size: clamp(1rem, 0.92rem + 0.45vw, 1.25rem);
  line-height: 1.62;
  text-wrap: pretty;
}

/* Tactile Physical Keycaps */
.keycap-row {
  display: flex;
  flex-wrap: wrap;
  justify-content: center;
  gap: var(--space-3);
  margin-block-end: var(--space-5);
}

.keycap {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: var(--space-1);
  min-inline-size: 16rem;
  padding: var(--space-3) var(--space-5);
  border-radius: var(--radius-md);
  border: var(--border-hairline) solid var(--color-border-hairline);
  text-align: start;
  transition: transform var(--motion-duration) var(--motion-ease-spring),
    box-shadow var(--motion-duration) var(--motion-ease-spring),
    background-color var(--motion-duration) var(--motion-ease-spring);
}

.keycap:active {
  transform: scale(0.985);
}

.keycap-primary {
  background-color: var(--color-accent);
  border-color: var(--color-accent);
  color: var(--color-accent-contrast);
  box-shadow: var(--shadow-keycap-accent);
}

.keycap-secondary {
  background-color: var(--color-surface);
  color: var(--color-text);
  box-shadow: var(--shadow-keycap);
}

.keycap-top {
  display: inline-flex;
  align-items: center;
  gap: var(--space-2);
}

.keycap-title {
  font-size: var(--font-size-md);
  font-weight: var(--font-weight-semibold);
}

.keycap-sub {
  font-size: var(--font-size-xs);
  opacity: 0.84;
}

.trust-facts {
  display: flex;
  flex-wrap: wrap;
  justify-content: center;
  gap: var(--space-2) var(--space-5);
  margin: 0;
  padding: 0;
  list-style: none;
  color: var(--color-text-tertiary);
  font-size: var(--font-size-xs);
}

/* Shared Buttons & Badges */
.btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: var(--space-1-5);
  min-block-size: 2.375rem;
  padding: var(--space-2) var(--space-4);
  border-radius: var(--radius-sm);
  border: var(--border-hairline) solid var(--color-border-strong);
  font-family: inherit;
  font-size: var(--font-size-sm);
  font-weight: var(--font-weight-medium);
  cursor: pointer;
  transition: background-color var(--motion-duration) var(--motion-ease-spring),
    transform var(--motion-duration) var(--motion-ease-spring),
    box-shadow var(--motion-duration) var(--motion-ease-spring);
}

.btn-sm {
  min-block-size: 2.125rem;
  padding: var(--space-1-5) var(--space-3);
  font-size: var(--font-size-xs);
}

.btn-primary {
  background-color: var(--color-accent);
  border-color: var(--color-accent);
  color: var(--color-accent-contrast);
  box-shadow: var(--shadow-keycap-accent);
}

.btn-secondary {
  background-color: var(--color-surface);
  color: var(--color-text);
  box-shadow: var(--shadow-sm);
}

.badge {
  display: inline-flex;
  align-items: center;
  padding: var(--space-0-5) var(--space-2);
  border-radius: var(--radius-sm);
  border: var(--border-hairline) solid var(--color-border-hairline);
  background-color: var(--color-surface-subtle);
  color: var(--color-text-secondary);
  font-size: var(--font-size-xs);
  font-weight: var(--font-weight-medium);
}

.badge-accent {
  background-color: var(--color-accent-soft);
  border-color: var(--color-accent-soft);
  color: var(--color-accent);
}

.badge-warn {
  background-color: var(--color-warning-soft);
  border-color: var(--color-warning-soft);
  color: var(--color-warning);
}

/* 3. Brushed-Aluminum Interactive Hardware Showcase */
.showcase-section {
  padding-block: var(--space-2) clamp(3rem, 2rem + 3vw, 5rem);
}

.hardware-shell {
  padding: var(--space-2-5);
  border-radius: var(--radius-lg);
  border: var(--border-hairline) solid var(--color-border-strong);
  background-color: var(--color-hardware-frame);
  color: var(--color-text);
  accent-color: var(--color-accent);
  box-shadow: var(--shadow-lg);
}

/* Component-specific light/dark theme override (independent of page theme) */
.hardware-shell[data-theater-theme="light"] {
  color-scheme: light;
  --color-bg: var(--color-bg-light);
  --color-surface: var(--color-surface-light);
  --color-surface-subtle: var(--color-surface-subtle-light);
  --color-surface-hover: var(--color-surface-hover-light);
  --color-hardware-frame: var(--color-hardware-frame-light);
  --color-text: var(--color-text-light);
  --color-text-secondary: var(--color-text-secondary-light);
  --color-text-tertiary: var(--color-text-tertiary-light);
  --color-border-hairline: var(--color-border-hairline-light);
  --color-border: var(--color-border-light);
  --color-border-strong: var(--color-border-strong-light);
  --color-brand-mark: var(--color-brand-mark-light);
  --color-accent: var(--color-accent-light);
  --color-accent-hover: var(--color-accent-hover-light);
  --color-accent-contrast: var(--color-accent-contrast-light);
  --color-accent-soft: var(--color-accent-soft-light);
  --color-warning: var(--color-warning-light);
  --color-warning-soft: var(--color-warning-soft-light);
  background-color: var(--color-hardware-frame-light);
  color: var(--color-text-light);
  accent-color: var(--color-accent-light);
}

.hardware-shell[data-theater-theme="dark"] {
  color-scheme: dark;
  --color-bg: var(--color-bg-dark);
  --color-surface: var(--color-surface-dark);
  --color-surface-subtle: var(--color-surface-subtle-dark);
  --color-surface-hover: var(--color-surface-hover-dark);
  --color-hardware-frame: var(--color-hardware-frame-dark);
  --color-text: var(--color-text-dark);
  --color-text-secondary: var(--color-text-secondary-dark);
  --color-text-tertiary: var(--color-text-tertiary-dark);
  --color-border-hairline: var(--color-border-hairline-dark);
  --color-border: var(--color-border-dark);
  --color-border-strong: var(--color-border-strong-dark);
  --color-brand-mark: var(--color-brand-mark-dark);
  --color-accent: var(--color-accent-dark);
  --color-accent-hover: var(--color-accent-hover-dark);
  --color-accent-contrast: var(--color-accent-contrast-dark);
  --color-accent-soft: var(--color-accent-soft-dark);
  --color-warning: var(--color-warning-dark);
  --color-warning-soft: var(--color-warning-soft-dark);
  background-color: var(--color-hardware-frame-dark);
  color: var(--color-text-dark);
  accent-color: var(--color-accent-dark);
}

.hardware-topbar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-3);
  padding: var(--space-1-5) var(--space-2) var(--space-2-5);
}

.hardware-dots {
  display: inline-flex;
  align-items: center;
  gap: var(--space-1-5);
}

.hw-dot {
  inline-size: var(--space-2-5);
  block-size: var(--space-2-5);
  border-radius: var(--radius-sm);
  background-color: var(--color-border-strong);
}

.hw-dot-emerald {
  background-color: var(--color-brand-mark);
}

.hw-window-title {
  margin-inline-start: var(--space-2);
  font-size: var(--font-size-xs);
  font-weight: var(--font-weight-semibold);
  color: var(--color-text-secondary);
}

/* Single-row accessible tabs with non-color ::after border indicator */
.theater-tabs {
  display: flex;
  flex-wrap: nowrap;
  overflow-x: auto;
  gap: var(--space-1);
  padding: var(--space-1);
  border-radius: var(--radius-md);
  background-color: var(--color-surface-subtle);
  border: var(--border-hairline) solid var(--color-border-hairline);
}

.theater-tab {
  position: relative;
  flex: none;
  min-block-size: 2rem;
  padding: var(--space-1) var(--space-3);
  border: none;
  border-radius: var(--radius-sm);
  background-color: transparent;
  color: var(--color-text-secondary);
  font-family: inherit;
  font-size: var(--font-size-xs);
  font-weight: var(--font-weight-medium);
  cursor: pointer;
}

.theater-tab[aria-selected="true"] {
  background-color: var(--color-surface);
  color: var(--color-text);
  box-shadow: var(--shadow-sm);
}

.theater-tab[aria-selected="true"]::after {
  content: "";
  position: absolute;
  inset-inline: var(--space-3);
  inset-block-end: var(--space-0);
  border-block-end: var(--size-tab-indicator) solid var(--color-accent);
}

.theater-theme-switch {
  display: inline-flex;
  gap: var(--space-1);
  padding: var(--space-0-5);
  border-radius: var(--radius-sm);
  background-color: var(--color-surface-subtle);
  border: var(--border-hairline) solid var(--color-border-hairline);
}

.theme-chip {
  min-block-size: 1.75rem;
  padding: var(--space-0-5) var(--space-2);
  border: none;
  border-radius: var(--radius-sm);
  background-color: transparent;
  color: var(--color-text-tertiary);
  font-family: inherit;
  font-size: var(--font-size-xs);
  cursor: pointer;
}

.theme-chip[aria-pressed="true"] {
  background-color: var(--color-surface);
  color: var(--color-text);
  box-shadow: var(--shadow-sm);
}

.hardware-stage {
  border-radius: var(--radius-md);
  background-color: var(--color-bg);
  padding: var(--space-3);
}

.theater-split {
  display: grid;
  grid-template-columns: minmax(0, 0.92fr) minmax(0, 1.08fr);
  gap: var(--space-3);
}

.theater-sidecar-stage {
  display: grid;
  grid-template-columns: minmax(0, 1.18fr) minmax(0, 0.82fr);
  gap: var(--space-3);
}

.theater-pane {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
  padding: var(--space-4);
  border-radius: var(--radius-md);
  border: var(--border-hairline) solid var(--color-border-hairline);
  min-inline-size: 0;
}

.theater-pane-recessed {
  background-color: var(--color-surface-subtle);
}

.theater-pane-porcelain {
  background-color: var(--color-surface);
  box-shadow: var(--shadow-card);
}

.pane-head {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-2);
}

.pane-title {
  display: inline-flex;
  align-items: center;
  gap: var(--space-2);
  font-size: var(--font-size-sm);
  font-weight: var(--font-weight-semibold);
  color: var(--color-text);
}

.chaos-list {
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
  margin: 0;
  padding: 0;
  list-style: none;
}

.chaos-row {
  display: flex;
  flex-direction: column;
  gap: var(--space-0-5);
  padding: var(--space-2-5) var(--space-3);
  border-radius: var(--radius-sm);
  border: var(--border-hairline) solid var(--color-border-hairline);
  background-color: var(--color-surface);
}

.chaos-muted {
  opacity: 0.62;
}

.chaos-hot {
  border-color: var(--color-border-strong);
}

.chaos-name {
  font-size: var(--font-size-xs);
  font-weight: var(--font-weight-semibold);
  color: var(--color-text);
}

.chaos-msg {
  font-size: var(--font-size-xs);
  color: var(--color-text-secondary);
}

.sim-card {
  display: flex;
  flex-direction: column;
  gap: var(--space-2-5);
  padding: var(--space-3);
  border-radius: var(--radius-md);
  border: var(--border-hairline) solid var(--color-border);
  background-color: var(--color-surface-subtle);
}

.sim-card-focus {
  background-color: var(--color-surface);
  box-shadow: var(--shadow-sm);
}

.sim-card-head {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-2);
}

.sim-contact {
  font-size: var(--font-size-xs);
  font-weight: var(--font-weight-semibold);
  color: var(--color-text);
}

.sim-time {
  margin-inline-start: auto;
  font-size: var(--font-size-xs);
  color: var(--color-text-tertiary);
}

.sim-verdict {
  margin: 0;
  font-size: var(--font-size-sm);
  color: var(--color-text);
}

.sim-citation {
  margin: 0;
  font-size: var(--font-size-xs);
  color: var(--color-accent);
}

.sim-reply {
  padding: var(--space-2-5) var(--space-3);
  border-radius: var(--radius-sm);
  background-color: var(--color-accent-soft);
}

.sim-reply-tag {
  display: block;
  margin-block-end: var(--space-1);
  font-size: var(--font-size-xs);
  font-weight: var(--font-weight-semibold);
  color: var(--color-accent);
}

.sim-reply p {
  margin: 0;
  font-size: var(--font-size-sm);
  color: var(--color-text);
}

.sim-actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-2-5);
}

.sim-feedback {
  font-size: var(--font-size-xs);
  color: var(--color-text-tertiary);
}

.sim-mini-row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-2);
  padding: var(--space-2) var(--space-2-5);
  border-radius: var(--radius-sm);
  background-color: var(--color-surface-subtle);
  font-size: var(--font-size-xs);
  color: var(--color-text-secondary);
}

.theater-brain-stage {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
  max-inline-size: 46rem;
  margin-inline: auto;
  padding: var(--space-4);
  border-radius: var(--radius-md);
  background-color: var(--color-surface);
  box-shadow: var(--shadow-card);
}

.sim-chat-user,
.sim-chat-agent {
  display: flex;
  flex-direction: column;
  gap: var(--space-1-5);
  padding: var(--space-3);
  border-radius: var(--radius-md);
  border: var(--border-hairline) solid var(--color-border-hairline);
}

.sim-chat-user {
  background-color: var(--color-surface-subtle);
}

.sim-chat-agent {
  background-color: var(--color-surface);
}

.sim-role {
  font-size: var(--font-size-xs);
  font-weight: var(--font-weight-semibold);
  color: var(--color-text-tertiary);
}

.sim-chat-user p,
.sim-chat-agent p {
  margin: 0;
  font-size: var(--font-size-sm);
  color: var(--color-text);
}

.sim-diff-card {
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
  margin-block-start: var(--space-1);
  padding: var(--space-3);
  border-radius: var(--radius-md);
  border: var(--border-hairline) solid var(--color-accent);
  background-color: var(--color-accent-soft);
}

.sim-diff-card.is-undone {
  border-color: var(--color-border);
  background-color: var(--color-surface-subtle);
}

.sim-diff-head {
  display: flex;
  align-items: center;
  gap: var(--space-2);
}

.sim-diff-body {
  font-size: var(--font-size-xs);
  color: var(--color-text-secondary);
}

.wechat-mock-bubble {
  display: flex;
  flex-direction: column;
  gap: var(--space-1);
  padding: var(--space-3);
  border-radius: var(--radius-md);
  background-color: var(--color-surface);
  border: var(--border-hairline) solid var(--color-border-hairline);
}

.wechat-mock-bubble p {
  margin: 0;
  font-size: var(--font-size-sm);
  color: var(--color-text);
}

.wechat-mock-input {
  margin-block-start: auto;
  padding: var(--space-3);
  border-radius: var(--radius-sm);
  border: var(--border-hairline) solid var(--color-border);
  background-color: var(--color-surface);
  font-size: var(--font-size-xs);
  color: var(--color-text-tertiary);
}

.sim-single-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-2);
  margin-block-start: auto;
  padding: var(--space-2) var(--space-2-5);
  border-radius: var(--radius-md);
  border: var(--border-hairline) solid var(--color-border-strong);
  background-color: var(--color-surface);
  font-size: var(--font-size-xs);
  color: var(--color-text-tertiary);
}

/* Pain Narrative Grid & Real Workbench Screenshot */
.pain-header-grid {
  display: grid;
  grid-template-columns: minmax(0, 0.78fr) minmax(0, 1.22fr);
  gap: clamp(1.75rem, 1rem + 2.5vw, 3.5rem);
  align-items: start;
  margin-block-start: clamp(3rem, 2rem + 3vw, 4.75rem);
}

.pain-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: var(--space-4);
  margin: 0;
  padding: 0;
  list-style: none;
}

.pain-card {
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
  padding: var(--space-5);
  border-radius: var(--radius-lg);
  border: var(--border-hairline) solid var(--color-border-hairline);
  background-color: var(--color-surface);
  box-shadow: var(--shadow-card);
}

.pain-num {
  color: var(--color-accent);
  font-size: var(--font-size-xs);
  font-weight: var(--font-weight-semibold);
}

.pain-card h3 {
  margin: 0;
  font-size: var(--font-size-md);
  font-weight: var(--font-weight-semibold);
  line-height: 1.35;
}

.pain-card p {
  margin: 0;
  color: var(--color-text-secondary);
  font-size: var(--font-size-sm);
}

.workbench-frame {
  margin: clamp(2.5rem, 2rem + 2vw, 4rem) 0 0;
  border-radius: var(--radius-lg);
  border: var(--border-hairline) solid var(--color-border-strong);
  background-color: var(--color-surface);
  box-shadow: var(--shadow-card);
  overflow: hidden;
}

.workbench-img {
  inline-size: 100%;
  aspect-ratio: 16 / 10;
  object-fit: cover;
  object-position: top center;
}

.workbench-caption {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-2);
  padding: var(--space-2-5) var(--space-4);
  border-block-start: var(--border-hairline) solid var(--color-border-hairline);
  background-color: var(--color-surface-subtle);
  color: var(--color-text-secondary);
  font-size: var(--font-size-xs);
}

.workbench-caption a {
  display: inline-flex;
  align-items: center;
  min-block-size: 2rem;
  color: var(--color-accent);
  font-weight: var(--font-weight-medium);
}

/* Sections */
.section {
  padding-block: clamp(3.5rem, 2.25rem + 3vw, 5.5rem);
  border-block-start: var(--border-hairline) solid var(--color-border-hairline);
}

.section-alt {
  background-color: var(--color-surface-subtle);
}

.eyebrow {
  margin: 0 0 var(--space-2-5);
  color: var(--color-accent);
  font-size: var(--font-size-xs);
  font-weight: var(--font-weight-semibold);
  letter-spacing: var(--letter-spacing-caps);
}

.section-head {
  max-inline-size: 56ch;
  margin-block-end: var(--space-8);
}

.section-head-center {
  margin-inline: auto;
  text-align: center;
}

.section-title {
  margin: 0 0 var(--space-3);
  font-size: clamp(1.5rem, 1.15rem + 1.5vw, 2.5rem);
  font-weight: var(--font-weight-semibold);
  line-height: 1.18;
  letter-spacing: var(--letter-spacing-display);
  text-wrap: balance;
}

.section-title:lang(zh) {
  font-weight: var(--font-weight-medium);
  letter-spacing: 0;
}

.section-desc {
  margin: 0;
  color: var(--color-text-tertiary);
  font-size: var(--font-size-md);
  text-wrap: pretty;
}

/* 4. 4x2 Tactile 1:1 Feature Micro-Sculpture Grid */
.feature-matrix {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  gap: var(--space-5);
}

.feature-tile {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
}

.tile-stage {
  display: flex;
  align-items: center;
  justify-content: center;
  aspect-ratio: 1 / 1;
  padding: var(--space-4);
  border-radius: var(--radius-lg);
  border: var(--border-hairline) solid var(--color-border-hairline);
  background-color: var(--color-surface);
  box-shadow: var(--shadow-card);
  transition: transform var(--motion-duration) var(--motion-ease-spring),
    box-shadow var(--motion-duration) var(--motion-ease-spring);
}

.tile-copy h3 {
  margin: 0 0 var(--space-1);
  font-size: var(--font-size-md);
  font-weight: var(--font-weight-semibold);
  line-height: 1.3;
}

.tile-copy p {
  margin: 0;
  font-size: var(--font-size-xs);
  color: var(--color-text-tertiary);
}

.tile-art {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--space-2);
  inline-size: 100%;
}

.art-card {
  inline-size: 86%;
  block-size: 1.15rem;
  border-radius: var(--radius-sm);
  border: var(--border-hairline) solid var(--color-border);
  background-color: var(--color-surface-subtle);
}

.art-card-ghost {
  inline-size: 70%;
  opacity: 0.45;
}

.art-card-mid {
  inline-size: 80%;
  opacity: 0.72;
}

.art-card-front {
  display: flex;
  align-items: center;
  gap: var(--space-2);
  block-size: 2.4rem;
  padding-inline: var(--space-2-5);
  background-color: var(--color-surface);
  box-shadow: var(--shadow-sm);
}

.art-dot {
  inline-size: var(--space-2);
  block-size: var(--space-2);
  border-radius: var(--radius-sm);
  background-color: var(--color-brand-mark);
  flex-shrink: 0;
}

.art-bar {
  flex: 1 1 auto;
  block-size: var(--space-1-5);
  border-radius: var(--radius-sm);
  background-color: var(--color-border-strong);
}

.art-pill-accent {
  padding: var(--space-0-5) var(--space-1-5);
  border-radius: var(--radius-sm);
  background-color: var(--color-accent-soft);
  color: var(--color-accent);
  font-size: var(--font-size-xs);
  font-weight: var(--font-weight-semibold);
}

.art-bubble {
  padding: var(--space-1-5) var(--space-2-5);
  border-radius: var(--radius-md);
  background-color: var(--color-surface-subtle);
  color: var(--color-text-secondary);
  font-size: var(--font-size-xs);
}

.art-diff-chip {
  display: inline-flex;
  align-items: center;
  gap: var(--space-1-5);
  padding: var(--space-1-5) var(--space-2-5);
  border-radius: var(--radius-sm);
  border: var(--border-hairline) solid var(--color-accent);
  background-color: var(--color-accent-soft);
  color: var(--color-accent);
  font-size: var(--font-size-xs);
  font-weight: var(--font-weight-medium);
}

.art-undo-tag {
  padding: var(--space-0-5) var(--space-1-5);
  border-radius: var(--radius-sm);
  background-color: var(--color-surface);
  color: var(--color-text);
}

.art-wave {
  display: inline-flex;
  align-items: center;
  gap: var(--space-1);
  padding: var(--space-2) var(--space-3);
  border-radius: var(--radius-md);
  background-color: var(--color-surface-subtle);
}

.wave-bar {
  display: inline-block;
  inline-size: 3px;
  border-radius: var(--radius-sm);
  background-color: var(--color-accent);
}

.w-1 { block-size: 0.65rem; }
.w-2 { block-size: 1.25rem; }
.w-3 { block-size: 0.9rem; }
.w-4 { block-size: 1.55rem; }

.art-sec {
  margin-inline-start: var(--space-1-5);
  font-size: var(--font-size-xs);
  color: var(--color-text-secondary);
}

.art-transcript {
  padding: var(--space-1-5) var(--space-2-5);
  border-radius: var(--radius-sm);
  border: var(--border-hairline) solid var(--color-border-hairline);
  background-color: var(--color-surface-subtle);
  font-size: var(--font-size-xs);
  color: var(--color-text);
  text-align: center;
}

.art-layer {
  inline-size: 92%;
  padding: var(--space-1-5) var(--space-2-5);
  border-radius: var(--radius-sm);
  border: var(--border-hairline) solid var(--color-border-hairline);
  font-size: var(--font-size-xs);
  text-align: center;
}

.art-layer-1 {
  background-color: var(--color-surface-subtle);
  color: var(--color-text-tertiary);
}

.art-layer-2 {
  background-color: var(--color-warning-soft);
  color: var(--color-warning);
}

.art-layer-3 {
  background-color: var(--color-accent-soft);
  color: var(--color-accent);
}

.art-price-row {
  display: inline-flex;
  align-items: center;
  gap: var(--space-2);
  font-size: var(--font-size-sm);
  font-weight: var(--font-weight-semibold);
}

.art-price-old {
  color: var(--color-text-tertiary);
  text-decoration: line-through;
}

.art-arrow {
  color: var(--color-text-whisper);
}

.art-price-new {
  color: var(--color-warning);
}

.art-warn-chip {
  padding: var(--space-1-5) var(--space-2-5);
  border-radius: var(--radius-sm);
  background-color: var(--color-warning-soft);
  color: var(--color-warning);
  font-size: var(--font-size-xs);
  font-weight: var(--font-weight-medium);
}

.art-lock-badge {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  inline-size: 3.25rem;
  block-size: 3.25rem;
  border-radius: var(--radius-md);
  border: var(--border-hairline) solid var(--color-border);
  background-color: var(--color-surface-subtle);
  color: var(--color-accent);
  box-shadow: var(--shadow-sm);
}

.art-lock-caption {
  font-size: var(--font-size-xs);
  color: var(--color-text-secondary);
}

.art-key-group {
  display: inline-flex;
  gap: var(--space-2);
}

.art-mini-key {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  inline-size: 2.75rem;
  block-size: 2.75rem;
  border-radius: var(--radius-md);
  border: var(--border-hairline) solid var(--color-border);
  background-color: var(--color-surface);
  color: var(--color-text);
  font-size: var(--font-size-md);
  font-weight: var(--font-weight-semibold);
  box-shadow: var(--shadow-keycap);
}

.art-mini-key-accent {
  background-color: var(--color-accent);
  border-color: var(--color-accent);
  color: var(--color-accent-contrast);
  box-shadow: var(--shadow-keycap-accent);
}

.art-local-frame {
  display: inline-flex;
  align-items: center;
  gap: var(--space-2);
  padding: var(--space-2-5) var(--space-3);
  border-radius: var(--radius-md);
  border: var(--border-hairline) solid var(--color-border-strong);
  background-color: var(--color-surface-subtle);
  box-shadow: var(--shadow-sm);
}

.art-local-code {
  font-size: var(--font-size-xs);
  font-weight: var(--font-weight-semibold);
  color: var(--color-text);
}

/* 5. Comparison Table */
.table-scroll {
  overflow-x: auto;
  border-radius: var(--radius-lg);
  border: var(--border-hairline) solid var(--color-border);
  background-color: var(--color-surface);
  box-shadow: var(--shadow-card);
}

.compare-table {
  inline-size: 100%;
  min-inline-size: 46rem;
  border-collapse: collapse;
  font-size: var(--font-size-sm);
  text-align: start;
}

.compare-table th,
.compare-table td {
  padding: var(--space-3) var(--space-4);
  border-block-end: var(--border-hairline) solid var(--color-border-hairline);
  vertical-align: top;
}

.compare-table thead th {
  background-color: var(--color-surface-subtle);
  font-weight: var(--font-weight-semibold);
  color: var(--color-text);
}

.compare-table tbody th {
  font-weight: var(--font-weight-semibold);
  color: var(--color-text);
  white-space: nowrap;
}

.compare-table td {
  color: var(--color-text-secondary);
}

.compare-table .col-weslack {
  background-color: var(--color-accent-soft);
  color: var(--color-text);
}

.compare-table tbody tr:last-child th,
.compare-table tbody tr:last-child td {
  border-block-end: none;
}

/* 6. Value Strip & Plans */
.value-strip {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: var(--space-4);
  margin-block-end: var(--space-8);
}

.value-metric {
  display: flex;
  flex-direction: column;
  gap: var(--space-1-5);
  padding: var(--space-5);
  border-radius: var(--radius-lg);
  border: var(--border-hairline) solid var(--color-border-hairline);
  background-color: var(--color-surface);
  box-shadow: var(--shadow-card);
}

.metric-num {
  color: var(--color-accent);
  font-size: clamp(1.35rem, 1.1rem + 0.8vw, 1.85rem);
  font-weight: var(--font-weight-semibold);
  line-height: 1.2;
}

.metric-label {
  color: var(--color-text-secondary);
  font-size: var(--font-size-sm);
}

.plans-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: var(--space-5);
}

.plan-card {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
  padding: var(--space-6);
  border-radius: var(--radius-lg);
  border: var(--border-hairline) solid var(--color-border-hairline);
  background-color: var(--color-surface);
  box-shadow: var(--shadow-card);
}

.plan-card-featured {
  border-color: var(--color-accent);
}

.plan-head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: var(--space-3);
}

.plan-name {
  margin: var(--space-1-5) 0 0;
  font-size: var(--font-size-lg);
  font-weight: var(--font-weight-semibold);
  line-height: 1.25;
}

.plan-price {
  display: flex;
  flex-direction: column;
  align-items: flex-end;
  flex-shrink: 0;
}

.price-figure {
  font-size: var(--font-size-lg);
  font-weight: var(--font-weight-semibold);
  color: var(--color-text);
}

.price-unit {
  color: var(--color-text-tertiary);
  font-size: var(--font-size-xs);
}

.plan-audience,
.plan-meta {
  margin: 0;
  color: var(--color-text-secondary);
  font-size: var(--font-size-sm);
}

.plan-meta {
  font-size: var(--font-size-xs);
  color: var(--color-text-tertiary);
}

.plan-list {
  margin: 0;
  padding-inline-start: var(--space-4);
  display: flex;
  flex-direction: column;
  gap: var(--space-1-5);
  color: var(--color-text-secondary);
  font-size: var(--font-size-sm);
  flex: 1 1 auto;
}

.plan-cta {
  margin-block-start: var(--space-2);
}

.compliance-note {
  margin: var(--space-6) 0 0;
  color: var(--color-text-tertiary);
  font-size: var(--font-size-xs);
  max-inline-size: 76ch;
}

/* 7. Full-Bleed Signature Deep Emerald Footer */
.signature-footer {
  padding-block: clamp(4rem, 3rem + 3vw, 6rem) var(--space-6);
  background-color: var(--color-brand-footer);
  color: var(--color-brand-footer-ink);
  overflow: hidden;
}

.footer-top {
  display: grid;
  grid-template-columns: minmax(0, 1.15fr) minmax(0, 0.85fr);
  gap: clamp(2rem, 1.5rem + 2.5vw, 4rem);
  align-items: start;
}

.footer-eyebrow {
  margin: 0 0 var(--space-2-5);
  color: var(--color-brand-footer-muted);
  font-size: var(--font-size-xs);
  font-weight: var(--font-weight-semibold);
  letter-spacing: var(--letter-spacing-caps);
}

.footer-headline {
  margin: 0 0 var(--space-5);
  max-inline-size: 20ch;
  font-size: clamp(1.75rem, 1.25rem + 1.8vw, 2.75rem);
  font-weight: var(--font-weight-medium);
  line-height: 1.18;
  text-wrap: balance;
}

.footer-cta-row {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-3);
  margin-block-end: var(--space-5);
}

.footer-keycap-primary {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  min-block-size: 2.75rem;
  padding: var(--space-2-5) var(--space-5);
  border-radius: var(--radius-md);
  background-color: var(--color-brand-footer-ink);
  color: var(--color-brand-footer);
  font-size: var(--font-size-sm);
  font-weight: var(--font-weight-semibold);
  box-shadow: var(--shadow-keycap);
  transition: transform var(--motion-duration) var(--motion-ease-spring);
}

.footer-keycap-ghost {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  min-block-size: 2.75rem;
  padding: var(--space-2-5) var(--space-5);
  border-radius: var(--radius-md);
  border: var(--border-thin) solid var(--color-brand-footer-stroke);
  color: var(--color-brand-footer-ink);
  font-size: var(--font-size-sm);
  font-weight: var(--font-weight-medium);
}

.footer-clone-bar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-3);
  max-inline-size: 32rem;
  padding: var(--space-2) var(--space-3);
  border-radius: var(--radius-md);
  border: var(--border-thin) solid var(--color-brand-footer-stroke);
  font-size: var(--font-size-xs);
  color: var(--color-brand-footer-muted);
}

.footer-clone-bar span {
  overflow-wrap: anywhere;
}

.footer-copy-btn {
  min-block-size: 2rem;
  padding: var(--space-1) var(--space-2-5);
  border-radius: var(--radius-sm);
  border: var(--border-thin) solid var(--color-brand-footer-stroke);
  background-color: transparent;
  color: var(--color-brand-footer-ink);
  font-family: inherit;
  font-size: var(--font-size-xs);
  cursor: pointer;
}

.footer-cols {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: var(--space-5);
}

.footer-col {
  display: flex;
  flex-direction: column;
  gap: var(--space-2);
}

.footer-col h3 {
  margin: 0 0 var(--space-1);
  font-size: var(--font-size-xs);
  font-weight: var(--font-weight-semibold);
  color: var(--color-brand-footer-muted);
}

.footer-col a,
.footer-meta {
  display: inline-flex;
  align-items: center;
  min-block-size: 1.75rem;
  font-size: var(--font-size-xs);
  color: var(--color-brand-footer-ink);
}

.footer-meta {
  color: var(--color-brand-footer-muted);
}

.footer-wordmark-wrap {
  inline-size: min(100% - var(--space-6), var(--layout-workspace-max));
  margin: clamp(2.5rem, 2rem + 2vw, 4rem) auto 0;
}

.footer-wordmark-svg {
  display: block;
  inline-size: 100%;
  block-size: auto;
}

.footer-wordmark-text {
  fill: none;
  stroke: var(--color-brand-footer-stroke);
  stroke-width: 1.3;
  font-family: var(--font-sans);
  font-size: 184px;
  font-weight: var(--font-weight-semibold);
  letter-spacing: 0.08em;
}

/* Progressive Squircle Curvature */
@supports (corner-shape: squircle) {
  .floating-nav,
  .hardware-shell,
  .tile-stage,
  .keycap,
  .plan-card,
  .pain-card {
    corner-shape: squircle;
  }
}

/* Tactile Hover Lift (fine pointers only) */
@media (hover: hover) and (pointer: fine) {
  .nav-cta:hover,
  .keycap-primary:hover,
  .btn-primary:hover {
    background-color: var(--color-accent-hover);
    border-color: var(--color-accent-hover);
    transform: translateY(var(--lift-hover));
  }
  .keycap-secondary:hover,
  .btn-secondary:hover,
  .icon-toggle-btn:hover {
    background-color: var(--color-surface-hover);
    transform: translateY(var(--lift-hover));
  }
  .tile-stage:hover {
    box-shadow: var(--shadow-card-hover);
    transform: translateY(var(--lift-hover));
  }
  .header-nav a:hover {
    color: var(--color-text);
  }
  .footer-keycap-primary:hover {
    transform: translateY(var(--lift-hover));
  }
}

/* Responsive Breakpoints */
@media (max-width: 1024px) {
  .feature-matrix {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
  .pain-header-grid,
  .footer-top {
    grid-template-columns: minmax(0, 1fr);
  }
}

@media (max-width: 860px) {
  .theater-split,
  .theater-sidecar-stage,
  .plans-grid {
    grid-template-columns: minmax(0, 1fr);
  }
  .header-nav {
    display: none;
  }
}

@media (max-width: 640px) {
  .container {
    inline-size: min(100% - var(--space-6), var(--layout-workspace-max));
  }
  .floating-nav-wrap {
    padding-inline: var(--space-2);
  }
  .version-tag {
    display: none;
  }
  .keycap {
    inline-size: 100%;
  }
  .pain-grid,
  .value-strip,
  .footer-cols {
    grid-template-columns: minmax(0, 1fr);
  }
  .btn,
  .theater-tab,
  .footer-col a,
  .workbench-caption a {
    min-block-size: 2.75rem;
  }
}

@media (prefers-reduced-motion: reduce) {
  html {
    scroll-behavior: auto;
  }
  .live-dot {
    animation: none;
  }
  .btn,
  .keycap,
  .nav-cta,
  .tile-stage,
  .footer-keycap-primary {
    transition: none;
  }
}
`;
}

function buildAppJs() {
  return `/* WeSlack Flagship Landing Interactions — zero external deps */
(function initThemeToggle() {
  const STORAGE_KEY = "weslack-color-scheme";
  const toggleBtn = document.getElementById("page-theme-toggle");
  const metaScheme = document.querySelector('meta[name="color-scheme"]');
  if (!toggleBtn || !metaScheme) return;

  const getSystemDark = () => window.matchMedia("(prefers-color-scheme: dark)").matches;

  const applyScheme = (scheme) => {
    if (scheme === "light" || scheme === "dark") {
      metaScheme.setAttribute("content", scheme);
      document.documentElement.dataset.theme = scheme;
    } else {
      metaScheme.setAttribute("content", "light dark");
      delete document.documentElement.dataset.theme;
    }
  };

  toggleBtn.addEventListener("click", () => {
    let stored = null;
    try {
      stored = window.localStorage.getItem(STORAGE_KEY);
    } catch (err) {
      console.warn("[WeSlack] theme read skipped:", err);
    }
    const currentIsDark = stored ? stored === "dark" : getSystemDark();
    const target = currentIsDark ? "light" : "dark";
    const matchesSystem = target === (getSystemDark() ? "dark" : "light");
    try {
      if (matchesSystem) {
        window.localStorage.removeItem(STORAGE_KEY);
      } else {
        window.localStorage.setItem(STORAGE_KEY, target);
      }
    } catch (err) {
      console.warn("[WeSlack] theme persist skipped:", err);
    }
    applyScheme(matchesSystem ? null : target);
  });

  window.addEventListener("storage", (ev) => {
    if (ev.key !== STORAGE_KEY) return;
    applyScheme(ev.newValue === "light" || ev.newValue === "dark" ? ev.newValue : null);
  });
})();

(function initTheater() {
  const theater = document.getElementById("live-theater");
  const tabs = [...document.querySelectorAll(".theater-tab")];
  const panels = [...document.querySelectorAll(".theater-panel")];
  const themeChips = [...document.querySelectorAll(".theme-chip")];

  const activateTab = (targetTab, shouldFocus = false) => {
    const key = targetTab.getAttribute("data-scenario");
    for (const tab of tabs) {
      const active = tab === targetTab;
      tab.setAttribute("aria-selected", active ? "true" : "false");
      tab.tabIndex = active ? 0 : -1;
    }
    for (const panel of panels) {
      panel.hidden = panel.id !== "panel-" + key;
    }
    if (shouldFocus) targetTab.focus();
  };

  for (const tab of tabs) {
    tab.addEventListener("click", () => activateTab(tab, false));
    tab.addEventListener("keydown", (ev) => {
      const idx = tabs.indexOf(tab);
      if (idx < 0) return;
      if (ev.key === "ArrowRight") {
        ev.preventDefault();
        activateTab(tabs[(idx + 1) % tabs.length], true);
      } else if (ev.key === "ArrowLeft") {
        ev.preventDefault();
        activateTab(tabs[(idx - 1 + tabs.length) % tabs.length], true);
      } else if (ev.key === "Home") {
        ev.preventDefault();
        activateTab(tabs[0], true);
      } else if (ev.key === "End") {
        ev.preventDefault();
        activateTab(tabs[tabs.length - 1], true);
      }
    });
  }

  for (const chip of themeChips) {
    chip.addEventListener("click", () => {
      const mode = chip.getAttribute("data-theater-mode");
      if (!theater || (mode !== "light" && mode !== "dark")) return;
      theater.setAttribute("data-theater-theme", mode);
      for (const c of themeChips) {
        c.setAttribute("aria-pressed", c === chip ? "true" : "false");
      }
    });
  }

  const copyText = async (text, feedbackEl, okMsg) => {
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      if (feedbackEl) feedbackEl.textContent = okMsg;
    } catch (err) {
      console.warn("[WeSlack landing] clipboard fallback:", err);
      if (feedbackEl) feedbackEl.textContent = "已选中建议回复，直接按 ⌘C 复制即可";
    }
  };

  const replyEl = document.getElementById("theater-reply-text");
  const feedbackEl = document.getElementById("theater-copy-feedback");
  document.getElementById("theater-copy-btn")?.addEventListener("click", () => {
    void copyText(
      replyEl?.textContent?.trim() ?? "",
      feedbackEl,
      "已装填进剪贴板：切回微信按 ⌘V 回车即发",
    );
  });

  const sidecarBtn = document.getElementById("sidecar-copy-btn");
  sidecarBtn?.addEventListener("click", async () => {
    await copyText(
      replyEl?.textContent?.trim() ?? "",
      null,
      "",
    );
    sidecarBtn.textContent = "已复制 · 切回微信按 ⌘V";
    window.setTimeout(() => {
      sidecarBtn.textContent = "复制并切回微信";
    }, 2000);
  });

  let undone = false;
  const diffCard = document.getElementById("sim-diff-card");
  const diffBadge = document.getElementById("sim-diff-badge");
  const diffStatus = document.getElementById("sim-diff-status");
  const undoBtn = document.getElementById("sim-diff-undo-btn");
  undoBtn?.addEventListener("click", () => {
    undone = !undone;
    diffCard?.classList.toggle("is-undone", undone);
    if (diffBadge) diffBadge.textContent = undone ? "已撤销 · 盯梢与规矩" : "已更新 · 盯梢与规矩";
    if (diffStatus) {
      diffStatus.textContent = undone
        ? "已秒级恢复改动前的大脑规则"
        : "明文存于本机大脑，随时可改可撤";
    }
    undoBtn.textContent = undone ? "重新应用这条规矩" : "撤销这次改动";
  });

  const repoBtn = document.getElementById("copy-repo-btn");
  const repoUrlEl = document.getElementById("repo-url-text");
  repoBtn?.addEventListener("click", async () => {
    const url = repoUrlEl?.textContent?.trim() ?? "";
    if (!url) return;
    try {
      await navigator.clipboard.writeText(url);
      repoBtn.textContent = "已复制地址";
      window.setTimeout(() => {
        repoBtn.textContent = "复制开源地址";
      }, 1800);
    } catch (err) {
      console.warn("[WeSlack landing] repo copy fallback:", err);
    }
  });
})();
`;
}

function buildLlmsTxt(catalog) {
  const planLines = catalog.plans
    .map(
      (p) =>
        `- ${p.name} (${p.price_label} ${p.billing_unit}): ${toBuyerText(p.target_audience)}. ${toBuyerText(p.annual_note)}; ${toBuyerText(p.quota_note)}.`,
    )
    .join("\n");
  return `# WeSlack

> Local-first Personal Agent for desktop WeChat: read-only multi-modal ingestion, transparent living Markdown brain with 1-click undo, calm <=5 daily pulse cards, local offline models, and 2-second clipboard handoff without process injection or automated message sending.

WeSlack runs beside desktop WeChat on macOS (13.0+ Universal Apple Silicon & Intel) with zero chat migration and keeps raw chat databases, offline voice transcripts, living brain files, and family conversations strictly on the user's machine. Every external action stops at explicit human approval and two-second clipboard handoff so primary WeChat accounts stay completely safe from account bans, unauthorized replies, or accidental cloud leaks.

Built with a Rust core (SQLite WAL, jieba Chinese full-text search, hybrid vector retrieval, living brain memory files, silent heartbeat watchers, and owner-gated MCP tooling) paired with a Tauri 2.0 React desktop shell, WeSlack turns hundreds of noisy multi-group threads, nested forwarded chats, and long voice notes into 3 to 5 ready-to-approve daily cards and human-tone replies.

## Core Pages & Distribution
- [WeSlack Official Website](${SITE_ORIGIN}/): Complete product overview, live interactive WeChat Personal Agent theater, safety comparison table, and transparent commercial plan tiers.
- [Download macOS Universal DMG (${RELEASE_VERSION})](${SITE_ORIGIN}/download/macos): Direct download redirect for the signed Universal macOS installer supporting both Apple Silicon and Intel Mac desktop environments.
- [Service Health & Release Metadata](${SITE_ORIGIN}/api/health): Machine-readable JSON status endpoint exposing the active release version tag, artifact filename, and canonical download paths.
- [Crawler & AI Retrieval Policy](${SITE_ORIGIN}/robots.txt): Explicit allowlist for real-time AI search bots including OAI-SearchBot, PerplexityBot, ClaudeBot, and Claude-SearchBot alongside the sitemap index.
- [XML Sitemap](${SITE_ORIGIN}/sitemap.xml): Canonical site URL index enabling deterministic discovery for search engines, answer engines, and autonomous buyer assistants.

## Source Code, Architecture & Documentation
- [GitHub Repository](${GITHUB_REPO_URL}): Complete open-source repository for weslack-core, weslack-cli, the Tauri 2.0 desktop workbench, and executable safety invariant gates.
- [Release Notes (${RELEASE_VERSION})](${GITHUB_RELEASES_URL}): Version changelog, macOS Universal DMG binary release asset, installation steps, and release verification checksums.
- [Project README & Quick Start](${GITHUB_REPO_URL}/blob/main/README.md): Calm Personal Agent desktop architecture, three absolute safety red lines, local build instructions, and MCP setup.
- [ADR-006 Personal Agent Blueprint](${GITHUB_REPO_URL}/blob/main/docs/ADR/ADR-006-personal-agent.md): Technical architecture decision record detailing the Perceive, Remember, Act, and Two-Second Handoff execution stages.
- [ADR-001 to ADR-005 Foundations](${GITHUB_REPO_URL}/blob/main/docs/ADR/ADR-001-to-005.md): Foundational architecture decisions covering read-only WeChat snapshots, SQLite WAL indexing, and local-first storage isolation.
- [Chinese User Handbook](${GITHUB_REPO_URL}/blob/main/docs/help/zh/README.md): Simplified Chinese user guide covering privacy boundaries, outbound model routing disclosure, and self-healing error code remediation.
- [English User Handbook](${GITHUB_REPO_URL}/blob/main/docs/help/en/README.md): English end-user manual explaining local-first installation, whitelisted chat indexing, and operational troubleshooting steps.
- [Plans Single Source of Truth](${GITHUB_REPO_URL}/blob/main/src/catalog/plans.json): Canonical JSON catalog defining commercial pricing, monthly quotas, and compliance pledges shared by desktop UI and landing site.

## Security, Privacy & Verification
- [Untrusted Context Boundary](${GITHUB_REPO_URL}/blob/main/crates/weslack-core/src/untrusted_context.rs): Rust prompt-injection isolation envelope that scrubs nested delimiters and blocks forged trusted source labels.
- [Four-Scope Memory Isolation](${GITHUB_REPO_URL}/blob/main/crates/weslack-core/src/memory.rs): Rust audience-scope engine enforcing strict physical separation for FamilyPrivate and PersonalOneToOne memory profiles.
- [Living Brain & Watchers](${GITHUB_REPO_URL}/blob/main/crates/weslack-core/src/living_brain.rs): Plain-Markdown local brain with immutable trust charter, 1-click revision undo, silent heartbeat watchers, and idle sleep-time consolidation.
- [Owner-Gated MCP Bridge](${GITHUB_REPO_URL}/blob/main/crates/weslack-core/src/mcp_bridge.rs): Standard read-only MCP server with strictly owner-gated self-management write tools while blocking family records and WeChat writes.
- [Two-Second Clipboard Handoff](${GITHUB_REPO_URL}/blob/main/crates/weslack-core/src/handoff.rs): Native clipboard handoff module staging suggested human replies and POSIX file paths without injecting into WeChat memory.
- [Rust PBT & 500-Seed DST Suite](${GITHUB_REPO_URL}/blob/main/crates/weslack-core/tests/pbt_and_dst.rs): Executable Rust property-based tests, delta-debugging shrinker proofs, and 500-seed deterministic simulation verification.
- [Golden Evals Dataset](${GITHUB_REPO_URL}/blob/main/evals/golden_cases.json): Thirty-six offline golden evaluation cases grading IPI neutralization, filehelper routing, memory isolation, and approval summaries.

## Core Capabilities
- Zero-migration read-only local ingestion for explicitly whitelisted WeChat work chats covering text, nested forwarded threads, offline voice transcription, local Apple Vision image text recognition, and workspace attachment staging.
- Calm Daily Pulse (strictly 3 to 5 ready-to-approve cards) paired with natural-language self-configuration and a transparent, editable local Markdown brain with 1-click undo.
- Four-scope long-term memory isolation preventing family and 1-on-1 private notes from leaking into external group prompts or cloud exports.
- Local-first reasoning via installed local CLI agents, Apple Silicon local offline weights, or user-supplied API keys with local PII redaction and transparent destination disclosure.
- Two-second clipboard handoff (suggested reply plus POSIX file reference) back to WeChat with zero process memory injection and zero simulated keyboard/mouse automation.

## Plans
${planLines}

## Optional
- [Design System Tokens & Spec](${GITHUB_REPO_URL}/blob/main/design/DESIGN.md): Design language specification and semantic token rules shared across the Tauri desktop workbench and static landing site.
- [GitHub Issues & Waitlist](${GITHUB_REPO_URL}/issues): Public issue tracker for bug reports, feature requests, and Cloud Managed beta waitlist onboarding.
- [License Terms](${GITHUB_REPO_URL}/blob/main/LICENSE): Open-source licensing terms governing redistribution and local deployment of the WeSlack repository.
`;
}

function buildRobotsTxt() {
  return `# WeSlack GEO v2 Robots Policy — explicit real-time AI search allowlist
User-agent: OAI-SearchBot
Allow: /

User-agent: PerplexityBot
Allow: /

User-agent: ClaudeBot
Allow: /

User-agent: Claude-SearchBot
Allow: /

User-agent: Google-Extended
Allow: /

User-agent: GPTBot
Allow: /
Disallow: /api/

User-agent: CCBot
Allow: /

User-agent: *
Allow: /
Disallow: /api/

Sitemap: ${SITE_ORIGIN}/sitemap.xml
`;
}

export function buildLandingSite() {
  const catalog = JSON.parse(readFileSync(join(REPO_ROOT, "src/catalog/plans.json"), "utf8"));
  mkdirSync(ASSETS_DIR, { recursive: true });

  copyFileSync(join(REPO_ROOT, "design/tokens.css"), join(PUBLIC_DIR, "tokens.css"));
  copyFileSync(join(REPO_ROOT, "design/brand/weslack-app-icon.svg"), join(ASSETS_DIR, "weslack-icon.svg"));

  const flagshipShot = join(REPO_ROOT, "docs/evidence/screenshots/weslack-desktop.png");
  const fallbackShot = join(REPO_ROOT, "docs/evidence/screenshots/success-1440.png");
  const chosenShot = existsSync(flagshipShot) ? flagshipShot : fallbackShot;
  copyFileSync(chosenShot, join(ASSETS_DIR, "weslack-desktop.png"));
  copyFileSync(chosenShot, join(ASSETS_DIR, "workbench-1440.png"));

  writeFileSync(join(PUBLIC_DIR, "index.html"), buildIndexHtml(catalog), "utf8");
  writeFileSync(join(PUBLIC_DIR, "styles.css"), buildStylesCss(), "utf8");
  writeFileSync(join(PUBLIC_DIR, "app.js"), buildAppJs(), "utf8");
  writeFileSync(join(PUBLIC_DIR, "llms.txt"), buildLlmsTxt(catalog), "utf8");
  writeFileSync(join(PUBLIC_DIR, "robots.txt"), buildRobotsTxt(), "utf8");
  writeFileSync(
    join(PUBLIC_DIR, "sitemap.xml"),
    `<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n  <url>\n    <loc>${SITE_ORIGIN}/</loc>\n    <changefreq>weekly</changefreq>\n    <priority>1.0</priority>\n  </url>\n</urlset>\n`,
    "utf8",
  );

  return {
    outputDir: PUBLIC_DIR,
    releaseVersion: RELEASE_VERSION,
    planCount: catalog.plans.length,
  };
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const res = buildLandingSite();
  console.log(`[build-landing-site] OK: built ${res.outputDir} (${res.releaseVersion}, ${res.planCount} plans)`);
}
