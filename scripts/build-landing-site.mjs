#!/usr/bin/env node
/**
 * Builds the static marketing & download site for https://weslack.paibaowork.com
 * Single Sources of Truth:
 *   - design/tokens.css           (exact design tokens, zero raw colors in styles.css)
 *   - src/catalog/plans.json      (exact commercial pricing, quotas, compliance pledge)
 *   - docs/evidence/screenshots/  (real desktop workbench screenshot)
 *   - design/brand/               (official geometric vector mark)
 */
import { copyFileSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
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
 * Translates engineering-heavy highlights from src/catalog/plans.json into
 * buyer-outcome language for the public acquisition landing page (FM-072),
 * while preserving every price, quota, and factual commitment verbatim.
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
      "长在桌面微信旁边的本地优先个人智能体分身。只读吃透工作群语音、截图与合并转发，沉淀客户与事项长期记忆，2 秒剪贴板回传得体回复，原始聊天 100% 留在本机。",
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
  <title>WeSlack — 长在微信旁边的本地个人智能体分身</title>
  <meta name="description" content="微信锁住了你 90% 的生意与承诺。WeSlack 严守不写微信、不劫持进程、原始聊天不出本机，帮你自动听完长语音、拆开合并转发、盯住报价冲突，2 秒装填得体回复回微信。">
  <link rel="canonical" href="${SITE_ORIGIN}/">
  <link rel="icon" href="/assets/weslack-icon.svg" type="image/svg+xml">
  <meta property="og:type" content="website">
  <meta property="og:url" content="${SITE_ORIGIN}/">
  <meta property="og:title" content="WeSlack — 长在微信旁边的本地个人智能体分身">
  <meta property="og:description" content="不改微信、零封号、原始聊天不出电脑。自动听长语音、拆合并转发、防报价串线，2 秒拍板回传微信。MIT 开源免费下载。">
  <meta property="og:image" content="${SITE_ORIGIN}/assets/workbench-1440.png">
  <meta name="twitter:card" content="summary_large_image">
  <link rel="stylesheet" href="/tokens.css">
  <link rel="stylesheet" href="/styles.css">
  <script type="application/ld+json">${JSON.stringify(jsonLd)}</script>
</head>
<body>
  <a class="skip-link" href="#main-content">跳到正文内容</a>

  <header class="site-header">
    <div class="container header-inner">
      <a class="brand" href="#top" aria-label="WeSlack 首页">
        <img src="/assets/weslack-icon.svg" alt="" width="24" height="24" class="brand-mark">
        <span class="brand-name">WeSlack</span>
        <span class="version-tag tabular">${RELEASE_VERSION}</span>
      </a>
      <nav class="header-nav" aria-label="页面导航">
        <a href="#pain">痛点</a>
        <a href="#features">特性</a>
        <a href="#advantages">优势</a>
        <a href="#value">价值与方案</a>
      </nav>
      <div class="header-actions">
        <a class="btn btn-ghost" href="${GITHUB_REPO_URL}" target="_blank" rel="noopener noreferrer" data-testid="nav-github-link">
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M9 19c-5 1.5-5-2.5-7-3m14 6v-3.87a3.37 3.37 0 0 0-.94-2.61c3.14-.35 6.44-1.54 6.44-7A5.44 5.44 0 0 0 20 4.77 5.07 5.07 0 0 0 19.91 1S18.73.65 16 2.48a13.38 13.38 0 0 0-7 0C6.27.65 5.09 1 5.09 1A5.07 5.07 0 0 0 5 4.77a5.44 5.44 0 0 0-1.5 3.78c0 5.42 3.3 6.61 6.44 7A3.37 3.37 0 0 0 9 18.13V22"/></svg>
          <span>GitHub 开源</span>
        </a>
        <a class="btn btn-primary" href="/download/macos" data-testid="nav-download-btn">下载 macOS 版</a>
      </div>
    </div>
  </header>

  <main id="main-content">
    <section id="top" class="hero-section">
      <div class="container hero-grid">
        <div class="hero-copy">
          <p class="eyebrow">本地优先，专为中国桌面微信打造</p>
          <h1 class="hero-title">微信锁住了你 90% 的生意与承诺，却没给你一个能替你记事干活的分身。</h1>
          <p class="hero-lead">WeSlack 常驻在桌面微信身旁：不改微信、不抢鼠标、原始聊天 100% 留在你的电脑里。它替你听完 50 秒长语音、拆开十层合并转发、标出前后报价冲突，把拟好的得体回复与合同文件一键装进剪贴板，你切回微信粘贴即发。</p>
          <div class="hero-cta-row">
            <a class="btn btn-primary btn-lg" href="/download/macos" data-testid="hero-download-btn">
              <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="7 10 12 15 17 10"/><line x1="12" y1="15" x2="12" y2="3"/></svg>
              <span>免费下载 macOS 客户端</span>
            </a>
            <a class="btn btn-secondary btn-lg" href="${GITHUB_REPO_URL}" target="_blank" rel="noopener noreferrer" data-testid="hero-github-btn">
              <span>前往 GitHub 审阅源码</span>
            </a>
          </div>
          <ul class="trust-facts" aria-label="核心安全与安装事实">
            <li>MIT 永久开源免费</li>
            <li>macOS 13+ 原生客户端（${RELEASE_VERSION}）</li>
            <li>零进程注入，零自动发消息，零封号</li>
            <li>免配云端密钥亦可本地运行</li>
          </ul>
        </div>

        <aside class="hero-demo" aria-label="真实微信贴边拍板卡交互演示">
          <div class="demo-chrome">
            <div class="demo-chrome-left">
              <span class="live-dot" aria-hidden="true"></span>
              <span class="demo-title">微信贴边分身，待你拍板</span>
            </div>
            <span class="demo-shortcut mono">⌘\\ 切换贴边</span>
          </div>
          <div class="demo-tabs" role="tablist" aria-label="切换微信高频业务场景">
            <button type="button" role="tab" class="demo-tab" id="tab-quote" aria-selected="true" aria-controls="panel-demo" data-scenario="quote">报价冲突预警</button>
            <button type="button" role="tab" class="demo-tab" id="tab-forward" aria-selected="false" aria-controls="panel-demo" data-scenario="forward">合并转发审合同</button>
            <button type="button" role="tab" class="demo-tab" id="tab-voice" aria-selected="false" aria-controls="panel-demo" data-scenario="voice">长语音与催办</button>
          </div>
          <div id="panel-demo" class="demo-body" role="tabpanel" aria-labelledby="tab-quote" data-testid="hero-demo-panel">
            <div class="demo-source-row">
              <span class="badge badge-warn" id="demo-badge">口径冲突预警</span>
              <span class="demo-session" id="demo-session">宁波外贸大客户跟单群</span>
              <span class="demo-time mono tabular" id="demo-time">2 分钟前</span>
            </div>
            <p class="demo-input" id="demo-input">原始消息：客户刚发来 48 秒语音与新版报价截图，要求按 24.5 万含税走货，并把账期拉长到 45 天。</p>
            <div class="demo-verdict">
              <p class="demo-verdict-label">分身已核对历史记忆</p>
              <p class="demo-verdict-copy" id="demo-verdict">对比上周二定版记录：老板已明确「26.8 万不打折、账期上限 30 天」。本次客户口头压价差额 2.3 万，已为你匹配最新《产品阶梯价说明》。</p>
            </div>
            <div class="demo-reply-box">
              <p class="demo-reply-label">拟好的人话回复（装填后由你亲自发出）</p>
              <p class="demo-reply-copy" id="demo-reply">张总好，刚听完您的语音。26.8 万已经是含模具分摊后的底价，确实没法再降；账期这边我帮您向财务争取按 30 天执行，先发您一份阶梯价对照表方便内部同步。</p>
            </div>
            <div class="demo-actions">
              <button type="button" class="btn btn-primary" id="demo-copy-btn" data-testid="demo-copy-btn">体验 2 秒装填回复</button>
              <span class="demo-feedback" id="demo-feedback" role="status" aria-live="polite">切回微信按 ⌘V 回车即发</span>
            </div>
          </div>
        </aside>
      </div>

      <div class="container showcase-wrap">
        <figure class="workbench-frame">
          <img
            src="/assets/workbench-1440.png"
            alt="WeSlack 桌面端工作台界面：左侧跨微信虚拟频道列表与右侧结构化对话脉络及行动待办"
            width="1440"
            height="900"
            fetchpriority="high"
            class="workbench-img"
          >
          <figcaption class="workbench-caption">
            <span>真实桌面工作台界面：支持微信贴边窄栏与宽屏深度工作台一键切换</span>
            <a href="${GITHUB_RELEASES_URL}" target="_blank" rel="noopener noreferrer">查看 ${RELEASE_VERSION} 完整更新日志</a>
          </figcaption>
        </figure>
      </div>
    </section>

    <section id="pain" class="section section-alt">
      <div class="container split-section">
        <div class="section-intro">
          <p class="eyebrow">真实痛点</p>
          <h2 class="section-title">为什么海外个人助手一到中国微信面前全部失灵？</h2>
          <p class="section-desc">你的客户询盘、报价定版、合同修订、会计催报税、甚至房东通知腾房，全都埋在个人微信里。微信没有对外接口，结果每天都在为「找记录、听语音、怕漏回」付隐形税。</p>
        </div>
        <ol class="pain-list">
          <li class="pain-item">
            <span class="item-index mono tabular">一</span>
            <div>
              <h3>五段 50 秒长语音 + 三层合并转发，找一个数字翻半小时</h3>
              <p>开会时没法外放语音，截图里的报价表根本搜不到，合作方随手甩来的一串合并转发里藏着关键截止期——等想起来早已错过交期。</p>
            </div>
          </li>
          <li class="pain-item">
            <span class="item-index mono tabular">二</span>
            <div>
              <h3>同一客户散在四个群，前后报价自相矛盾丢毛利</h3>
              <p>对客大群、内部报价小群、销售私聊各说各话，老板昨天定下的底价被刷屏淹没，同事随口报出旧价，一单亏掉半年利润。</p>
            </div>
          </li>
          <li class="pain-item">
            <span class="item-index mono tabular">三</span>
            <div>
              <h3>网页 AI 全是「失忆局外人」，每天手工当复制粘贴工</h3>
              <p>每次问 AI 都要手工截几十条记录贴进网页，它既不记得这位老客户去年的习惯，也拿不到你电脑桌面的报价单与合同定稿。</p>
            </div>
          </li>
          <li class="pain-item">
            <span class="item-index mono tabular">四</span>
            <div>
              <h3>市面微信外挂动辄封号泄密，主力号根本赌不起</h3>
              <p>注入微信进程、模拟自动秒回、把私密聊天和家人群全部上传陌生云盘——主力微信号一旦封禁，十年人脉和客户全盘归零。</p>
            </div>
          </li>
        </ol>
      </div>
    </section>

    <section id="features" class="section">
      <div class="container">
        <div class="section-head">
          <p class="eyebrow">核心特性</p>
          <h2 class="section-title">从读懂微信到替你把活干完，四步稳健闭环</h2>
          <p class="section-desc">只看你打勾授权的工作群，把杂乱刷屏收敛成可以直接拍板的成果。</p>
        </div>

        <div class="feature-rows">
          <article class="feature-row">
            <div class="feature-tag">全模态只读感知</div>
            <div class="feature-main">
              <h3>读懂微信长语音、高清截图、多层合并转发与合同附件</h3>
              <p>长语音在你的电脑本地离线转文字，高清报价截图端侧直接识字，多层嵌套的合并转发自动展开还原上下文，客户发来的合同与表格文件自动归位到对应项目目录。</p>
            </div>
          </article>
          <article class="feature-row">
            <div class="feature-tag">跨群长期记忆</div>
            <div class="feature-main">
              <h3>自动按客户与事项拆封频道，前后报价冲突实时预警</h3>
              <p>把散落在多个群聊和私聊里的同一客户对话自动收拢，持续记录历史定版金额、未兑现承诺与沟通偏好。一旦出现前后报价或交期矛盾，立即在「待你拍板」列表高亮预警。</p>
            </div>
          </article>
          <article class="feature-row">
            <div class="feature-tag">免云端本地执行</div>
            <div class="feature-main">
              <h3>直接驱动你电脑里的本地智能体，把 95% 的苦力活干完</h3>
              <p>无需额外购买云端算力或到处填密钥，可直接调用你电脑里已安装的智能体或离线本地模型审合同、配资料、拟人话回复，按你的说话分寸和业务红线准备好成果等你签字。</p>
            </div>
          </article>
          <article class="feature-row">
            <div class="feature-tag">2 秒安全回传</div>
            <div class="feature-main">
              <h3>剪贴板一键装填回微信，并支持桌面实体拍板外设演进</h3>
              <p>按一下快捷键，建议回复与产出文件即装入系统剪贴板并自动唤起微信窗口，由你确认后粘贴发出；同时内置窗口标题端侧视觉防错群核验，支持后续接入桌面实体拍板外设。</p>
            </div>
          </article>
        </div>
      </div>
    </section>

    <section id="advantages" class="section section-alt">
      <div class="container">
        <div class="section-head">
          <p class="eyebrow">对比优势</p>
          <h2 class="section-title">为什么敢在主力微信号旁 24 小时安心常驻？</h2>
          <p class="section-desc">不拿你的账号安全赌效率，也不拿你的隐私换省事。</p>
        </div>

        <div class="table-scroll" role="region" aria-label="方案对比表" tabindex="0">
          <table class="compare-table">
            <thead>
              <tr>
                <th scope="col">关键维度</th>
                <th scope="col" class="col-weslack">WeSlack 本地个人分身</th>
                <th scope="col">网页 AI 手工复制粘贴</th>
                <th scope="col">注入式微信群控外挂</th>
              </tr>
            </thead>
            <tbody>
              <tr>
                <th scope="row">账号封禁风险</th>
                <td class="col-weslack"><strong>零侵入只读</strong>：不改微信、不注入内存、不伪造软件自动发送</td>
                <td>无封号风险，但每天耗费大量手工搬运时间</td>
                <td>极高：拦截内存或模拟秒回极易触发永久封号</td>
              </tr>
              <tr>
                <th scope="row">聊天记录隐私</th>
                <td class="col-weslack"><strong>100% 留在本机</strong>：默认全不监听，仅勾选工作群本地建库</td>
                <td>手工粘贴原文直接暴露给外部网页服务</td>
                <td>通常全量上传第三方云端服务器留存</td>
              </tr>
              <tr>
                <th scope="row">家人群保护</th>
                <td class="col-weslack"><strong>物理级隔离硬锁</strong>：家人私密永不进入商业推理或外部同步</td>
                <td>靠人工小心翼翼避免误贴</td>
                <td>无区分或仅靠脆弱关键词过滤</td>
              </tr>
              <tr>
                <th scope="row">跨群记忆与防报错价</th>
                <td class="col-weslack"><strong>持续记忆 + 冲突预警</strong>：跨群追踪报价版本与未兑现承诺</td>
                <td>每次新开对话就失忆，无法发现前后矛盾</td>
                <td>只做关键词机械自动回复，不懂商业上下文</td>
              </tr>
              <tr>
                <th scope="row">代码透明度</th>
                <td class="col-weslack"><strong>MIT 开源可审计</strong>：GitHub 全量源码公开，数据流向顶栏实时可见</td>
                <td>闭源黑盒</td>
                <td>闭源灰产软件，安全无保障</td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>
    </section>

    <section id="value" class="section">
      <div class="container">
        <div class="section-head">
          <p class="eyebrow">商业价值与方案</p>
          <h2 class="section-title">把每天被微信切碎的 90 分钟，还给真正赚钱的决策</h2>
          <p class="section-desc">单机个人分身核心永久开源免费；需要免配置托管、跨端同步或团队商机看板时，再按需升级。</p>
        </div>

        <div class="value-strip">
          <div class="value-metric">
            <span class="metric-num mono tabular">2 秒</span>
            <span class="metric-label">从待拍板卡片装填回复与合同文件回微信</span>
          </div>
          <div class="value-metric">
            <span class="metric-num mono tabular">100%</span>
            <span class="metric-label">原始聊天、语音与家人私密留驻你的电脑</span>
          </div>
          <div class="value-metric">
            <span class="metric-num mono tabular">¥0</span>
            <span class="metric-label">开源单机核心永久免费，不阉割核心功能</span>
          </div>
        </div>

        <div class="plans-grid">
${renderPlansHtml(catalog)}
        </div>

        <p class="compliance-note">${esc(toBuyerText(catalog.compliance_pledge))}</p>
      </div>
    </section>

    <section class="cta-banner-section">
      <div class="container">
        <div class="cta-banner">
          <div class="cta-banner-copy">
            <h2>现在就给你的桌面微信装上本地分身</h2>
            <p>30 秒完成安装，先只勾选 1 个测试工作群体验「长语音转字 + 报价冲突预警 + 2 秒拍板回传」。欢迎前往 GitHub 点亮 Star、查看源码或提出你的真实业务场景。</p>
          </div>
          <div class="cta-banner-actions">
            <a class="btn btn-primary btn-lg" href="/download/macos" data-testid="footer-download-btn">下载 macOS 安装包（${RELEASE_VERSION}）</a>
            <a class="btn btn-secondary btn-lg" href="${GITHUB_REPO_URL}" target="_blank" rel="noopener noreferrer" data-testid="footer-github-btn">打开 GitHub 仓库（muyanaicode/WeSlack）</a>
          </div>
          <div class="cli-copy-bar">
            <code class="mono" id="clone-cmd">git clone ${GITHUB_REPO_URL}.git</code>
            <button type="button" class="btn btn-ghost" id="copy-clone-btn" data-testid="copy-clone-btn">复制源码克隆命令</button>
          </div>
        </div>
      </div>
    </section>
  </main>

  <footer class="site-footer">
    <div class="container footer-inner">
      <div class="footer-brand">
        <strong>WeSlack</strong>
        <span>由 ${esc(catalog.brand)} 开源维护（MIT License）</span>
      </div>
      <div class="footer-links">
        <a href="/download/macos">macOS 下载</a>
        <a href="${GITHUB_REPO_URL}" target="_blank" rel="noopener noreferrer">GitHub 仓库</a>
        <a href="${GITHUB_RELEASES_URL}" target="_blank" rel="noopener noreferrer">发布日志</a>
        <a href="${GITHUB_REPO_URL}/issues" target="_blank" rel="noopener noreferrer">问题反馈</a>
        <a href="https://beian.miit.gov.cn/" target="_blank" rel="noopener noreferrer">京ICP备2026022436号</a>
      </div>
    </div>
  </footer>

  <script src="/app.js" defer></script>
</body>
</html>
`;
}

function buildStylesCss() {
  return `/* WeSlack Landing Page — 100% token-pure consuming /tokens.css (synced from design/tokens.css) */
*,
*::before,
*::after {
  box-sizing: border-box;
}

html {
  scroll-behavior: smooth;
  color-scheme: light dark;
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
  padding: var(--space-2) var(--space-3);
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

/* Sticky single-row topbar (< 12% viewport height) */
.site-header {
  position: sticky;
  inset-block-start: 0;
  z-index: 40;
  background-color: var(--color-surface);
  border-block-end: var(--border-hairline) solid var(--color-border);
}

.header-inner {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-4);
  min-block-size: 3.75rem;
  padding-block: var(--space-2);
}

.brand {
  display: inline-flex;
  align-items: center;
  gap: var(--space-2);
  min-block-size: 2.75rem;
  font-weight: var(--font-weight-semibold);
  letter-spacing: var(--letter-spacing-display);
}

.brand-mark {
  border-radius: var(--radius-sm);
}

.brand-name {
  font-size: var(--font-size-lg);
}

.version-tag {
  padding: var(--space-0-5) var(--space-1-5);
  border-radius: var(--radius-sm);
  border: var(--border-hairline) solid var(--color-border);
  background-color: var(--color-surface-subtle);
  color: var(--color-text-secondary);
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
  min-block-size: 2rem;
  padding-block: var(--space-1);
}

.header-actions {
  display: flex;
  align-items: center;
  gap: var(--space-2);
}

/* Buttons */
.btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: var(--space-1-5);
  min-block-size: 2.375rem;
  padding: var(--space-2) var(--space-3);
  border-radius: var(--radius-sm);
  border: var(--border-hairline) solid var(--color-border-strong);
  font-family: inherit;
  font-size: var(--font-size-sm);
  font-weight: var(--font-weight-medium);
  line-height: 1.25;
  cursor: pointer;
  transition: background-color var(--motion-duration) var(--motion-ease),
    border-color var(--motion-duration) var(--motion-ease),
    transform var(--motion-duration) var(--motion-ease);
}

.btn:active {
  transform: scale(0.98);
}

.btn:focus-visible,
.header-nav a:focus-visible,
.demo-tab:focus-visible,
.footer-links a:focus-visible,
.workbench-caption a:focus-visible {
  outline: var(--focus-ring-width) solid var(--color-accent);
  outline-offset: var(--focus-ring-offset);
}

.btn-lg {
  min-block-size: 2.75rem;
  padding: var(--space-2-5) var(--space-5);
  font-size: var(--font-size-md);
}

.btn-primary {
  background-color: var(--color-accent);
  border-color: var(--color-accent);
  color: var(--color-accent-contrast);
}

.btn-secondary {
  background-color: var(--color-surface);
  color: var(--color-text);
}

.btn-ghost {
  background-color: transparent;
  border-color: transparent;
  color: var(--color-text-secondary);
}

@media (hover: hover) and (pointer: fine) {
  .btn-primary:hover {
    background-color: var(--color-accent-hover);
    border-color: var(--color-accent-hover);
  }
  .btn-secondary:hover,
  .btn-ghost:hover {
    background-color: var(--color-surface-subtle);
    color: var(--color-text);
  }
  .header-nav a:hover,
  .footer-links a:hover {
    color: var(--color-text);
  }
}

/* Hero */
.hero-section {
  padding-block: clamp(2.25rem, 1.5rem + 3vw, 4.25rem) clamp(2.5rem, 1.75rem + 3vw, 4.5rem);
}

.hero-grid {
  display: grid;
  grid-template-columns: minmax(0, 1.08fr) minmax(0, 0.92fr);
  align-items: start;
  gap: clamp(1.5rem, 1rem + 2.5vw, 3.5rem);
}

.eyebrow {
  margin: 0 0 var(--space-3);
  color: var(--color-accent);
  font-size: var(--font-size-xs);
  font-weight: var(--font-weight-semibold);
  letter-spacing: var(--letter-spacing-caps);
}

.hero-title {
  margin: 0 0 var(--space-4);
  font-size: clamp(1.75rem, 1.25rem + 2vw, 2.75rem);
  font-weight: var(--font-weight-semibold);
  line-height: 1.18;
  letter-spacing: var(--letter-spacing-display);
  text-wrap: balance;
}

.hero-lead {
  margin: 0 0 var(--space-6);
  max-inline-size: 56ch;
  color: var(--color-text-secondary);
  font-size: var(--font-size-md);
  line-height: 1.64;
  text-wrap: pretty;
}

.hero-cta-row {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-3);
  margin-block-end: var(--space-5);
}

.trust-facts {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-2) var(--space-4);
  margin: 0;
  padding: 0;
  list-style: none;
  color: var(--color-text-secondary);
  font-size: var(--font-size-xs);
}

/* Interactive Sidecar Demo */
.hero-demo {
  border-radius: var(--radius-lg);
  border: var(--border-hairline) solid var(--color-border-strong);
  background-color: var(--color-surface);
  box-shadow: var(--shadow-lg);
  overflow: hidden;
}

.demo-chrome {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-2);
  padding: var(--space-3) var(--space-4);
  background-color: var(--color-surface-subtle);
  border-block-end: var(--border-hairline) solid var(--color-border);
}

.demo-chrome-left {
  display: inline-flex;
  align-items: center;
  gap: var(--space-2);
}

.live-dot {
  inline-size: var(--space-2);
  block-size: var(--space-2);
  border-radius: var(--radius-sm);
  background-color: var(--color-brand-mark);
}

.demo-title {
  font-size: var(--font-size-sm);
  font-weight: var(--font-weight-semibold);
}

.demo-shortcut {
  color: var(--color-text-secondary);
  font-size: var(--font-size-xs);
}

.demo-tabs {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: var(--space-1);
  padding: var(--space-2);
  background-color: var(--color-surface-subtle);
  border-block-end: var(--border-hairline) solid var(--color-border);
}

.demo-tab {
  min-block-size: 2.25rem;
  padding: var(--space-1-5) var(--space-2);
  border: var(--border-hairline) solid transparent;
  border-radius: var(--radius-md);
  background-color: transparent;
  color: var(--color-text-secondary);
  font-family: inherit;
  font-size: var(--font-size-xs);
  font-weight: var(--font-weight-medium);
  cursor: pointer;
}

.demo-tab[aria-selected="true"] {
  background-color: var(--color-surface);
  border-color: var(--color-border);
  color: var(--color-text);
  box-shadow: var(--shadow-sm);
}

.demo-body {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
  padding: var(--space-4);
}

.demo-source-row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-2);
  font-size: var(--font-size-xs);
}

.demo-session {
  font-weight: var(--font-weight-semibold);
  color: var(--color-text);
}

.demo-time {
  margin-inline-start: auto;
  color: var(--color-text-secondary);
}

.badge {
  display: inline-flex;
  align-items: center;
  padding: var(--space-0-5) var(--space-2);
  border-radius: var(--radius-sm);
  border: var(--border-hairline) solid var(--color-border);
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

.demo-input {
  margin: 0;
  color: var(--color-text-secondary);
  font-size: var(--font-size-sm);
}

.demo-verdict,
.demo-reply-box {
  padding: var(--space-3);
  border-radius: var(--radius-md);
  border: var(--border-hairline) solid var(--color-border);
  background-color: var(--color-surface-subtle);
}

.demo-reply-box {
  background-color: var(--color-accent-soft);
  border-color: var(--color-border);
}

.demo-verdict-label,
.demo-reply-label {
  margin: 0 0 var(--space-1);
  font-size: var(--font-size-xs);
  font-weight: var(--font-weight-semibold);
  color: var(--color-text-secondary);
}

.demo-verdict-copy,
.demo-reply-copy {
  margin: 0;
  font-size: var(--font-size-sm);
  color: var(--color-text);
}

.demo-actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-3);
}

.demo-feedback {
  color: var(--color-text-secondary);
  font-size: var(--font-size-xs);
}

/* Workbench Real Screenshot */
.showcase-wrap {
  margin-block-start: clamp(2rem, 1.5rem + 2vw, 3.75rem);
}

.workbench-frame {
  margin: 0;
  border-radius: var(--radius-lg);
  border: var(--border-hairline) solid var(--color-border-strong);
  background-color: var(--color-surface);
  box-shadow: var(--shadow-lg);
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
  padding: var(--space-2) var(--space-4);
  border-block-start: var(--border-hairline) solid var(--color-border);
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
  padding-block: clamp(3rem, 2rem + 3vw, 5rem);
  border-block-start: var(--border-hairline) solid var(--color-border);
}

.section-alt {
  background-color: var(--color-surface);
}

.section-head {
  max-inline-size: 58ch;
  margin-block-end: var(--space-6);
}

.section-title {
  margin: 0 0 var(--space-3);
  font-size: var(--font-size-lg);
  font-weight: var(--font-weight-semibold);
  line-height: var(--line-height-heading);
  letter-spacing: var(--letter-spacing-display);
  text-wrap: balance;
}

.section-desc {
  margin: 0;
  color: var(--color-text-secondary);
  text-wrap: pretty;
}

/* Pain Section (Asymmetric Split) */
.split-section {
  display: grid;
  grid-template-columns: minmax(0, 0.85fr) minmax(0, 1.15fr);
  gap: clamp(1.75rem, 1rem + 3vw, 4rem);
  align-items: start;
}

.pain-list {
  margin: 0;
  padding: 0;
  list-style: none;
  border-block-start: var(--border-hairline) solid var(--color-border);
}

.pain-item {
  display: grid;
  grid-template-columns: 2rem minmax(0, 1fr);
  gap: var(--space-4);
  padding-block: var(--space-5);
  border-block-end: var(--border-hairline) solid var(--color-border);
}

.item-index {
  color: var(--color-accent);
  font-size: var(--font-size-sm);
  font-weight: var(--font-weight-semibold);
}

.pain-item h3,
.feature-main h3 {
  margin: 0 0 var(--space-1-5);
  font-size: var(--font-size-md);
  font-weight: var(--font-weight-semibold);
  line-height: 1.35;
}

.pain-item p,
.feature-main p {
  margin: 0;
  color: var(--color-text-secondary);
  font-size: var(--font-size-sm);
  max-inline-size: 62ch;
}

/* Features Rows */
.feature-rows {
  border-block-start: var(--border-hairline) solid var(--color-border);
}

.feature-row {
  display: grid;
  grid-template-columns: minmax(0, 12rem) minmax(0, 1fr);
  gap: var(--space-5);
  padding-block: var(--space-5);
  border-block-end: var(--border-hairline) solid var(--color-border);
}

.feature-tag {
  color: var(--color-accent);
  font-size: var(--font-size-xs);
  font-weight: var(--font-weight-semibold);
  letter-spacing: var(--letter-spacing-caps);
}

/* Advantages Comparison Table */
.table-scroll {
  overflow-x: auto;
  border-radius: var(--radius-lg);
  border: var(--border-hairline) solid var(--color-border);
  background-color: var(--color-bg);
}

.compare-table {
  inline-size: 100%;
  min-inline-size: 40rem;
  border-collapse: collapse;
  font-size: var(--font-size-sm);
  text-align: start;
}

.compare-table th,
.compare-table td {
  padding: var(--space-3) var(--space-4);
  border-block-end: var(--border-hairline) solid var(--color-border);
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

/* Value Strip & Plans */
.value-strip {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: var(--space-4);
  margin-block-end: var(--space-6);
}

.value-metric {
  display: flex;
  flex-direction: column;
  gap: var(--space-1);
  padding: var(--space-4);
  border-radius: var(--radius-md);
  border: var(--border-hairline) solid var(--color-border);
  background-color: var(--color-surface);
}

.metric-num {
  color: var(--color-accent);
  font-size: var(--font-size-lg);
  font-weight: var(--font-weight-semibold);
  line-height: var(--line-height-heading);
}

.metric-label {
  color: var(--color-text-secondary);
  font-size: var(--font-size-sm);
}

.plans-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: var(--space-4);
}

.plan-card {
  display: flex;
  flex-direction: column;
  gap: var(--space-3);
  padding: var(--space-5);
  border-radius: var(--radius-lg);
  border: var(--border-hairline) solid var(--color-border);
  background-color: var(--color-surface);
}

.plan-card-featured {
  border-color: var(--color-accent);
  box-shadow: var(--shadow-sm);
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
  color: var(--color-text-secondary);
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
  margin: var(--space-5) 0 0;
  color: var(--color-text-secondary);
  font-size: var(--font-size-xs);
  max-inline-size: 76ch;
}

/* Bottom Conversion Banner */
.cta-banner-section {
  padding-block: clamp(2.5rem, 2rem + 2vw, 4rem);
  border-block-start: var(--border-hairline) solid var(--color-border);
  background-color: var(--color-surface);
}

.cta-banner {
  display: flex;
  flex-direction: column;
  gap: var(--space-5);
  padding: clamp(1.5rem, 1rem + 2vw, 2.5rem);
  border-radius: var(--radius-lg);
  border: var(--border-hairline) solid var(--color-border-strong);
  background-color: var(--color-bg);
}

.cta-banner-copy h2 {
  margin: 0 0 var(--space-2);
  font-size: var(--font-size-lg);
  line-height: var(--line-height-heading);
}

.cta-banner-copy p {
  margin: 0;
  color: var(--color-text-secondary);
  max-inline-size: 62ch;
}

.cta-banner-actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-3);
}

.cli-copy-bar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-3);
  padding: var(--space-2) var(--space-3);
  border-radius: var(--radius-md);
  border: var(--border-hairline) solid var(--color-border);
  background-color: var(--color-surface);
  font-size: var(--font-size-xs);
  color: var(--color-text-secondary);
}

.cli-copy-bar code {
  overflow-wrap: anywhere;
}

/* Footer */
.site-footer {
  padding-block: var(--space-5);
  border-block-start: var(--border-hairline) solid var(--color-border);
  font-size: var(--font-size-xs);
  color: var(--color-text-secondary);
}

.footer-inner {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-4);
}

.footer-brand {
  display: inline-flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-2);
}

.footer-links {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-4);
}

.footer-links a {
  display: inline-flex;
  align-items: center;
  min-block-size: 2rem;
}

/* Responsive Breakpoints */
@media (max-width: 960px) {
  .hero-grid,
  .split-section,
  .feature-row,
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
  .value-strip {
    grid-template-columns: minmax(0, 1fr);
  }
  .btn,
  .demo-tab,
  .footer-links a,
  .workbench-caption a {
    min-block-size: 2.75rem;
  }
  .header-actions .btn-ghost {
    display: none;
  }
}

@media (prefers-reduced-motion: reduce) {
  html {
    scroll-behavior: auto;
  }
  .btn {
    transition: none;
  }
}
`;
}

function buildAppJs() {
  return `const SCENARIOS = {
  quote: {
    badge: "口径冲突预警",
    badgeClass: "badge badge-warn",
    session: "宁波外贸大客户跟单群",
    time: "2 分钟前",
    input: "原始消息：客户刚发来 48 秒语音与新版报价截图，要求按 24.5 万含税走货，并把账期拉长到 45 天。",
    verdict: "对比上周二定版记录：老板已明确「26.8 万不打折、账期上限 30 天」。本次客户口头压价差额 2.3 万，已为你匹配最新《产品阶梯价说明》。",
    reply: "张总好，刚听完您的语音。26.8 万已经是含模具分摊后的底价，确实没法再降；账期这边我帮您向财务争取按 30 天执行，先发您一份阶梯价对照表方便内部同步。",
  },
  forward: {
    badge: "合并转发已拆封",
    badgeClass: "badge badge-accent",
    session: "华东研发总监寻访交付群",
    time: "6 分钟前",
    input: "原始消息：合作方发来 12 条合并转发记录 + 《框架服务协议 v3.docx》，询问明天上午前能否确认违约金条款。",
    verdict: "已逐层展开合并转发并唤醒本机智能体比对旧版合同：第 6.2 条违约上限由 10% 被改为 25%，已整理出 3 条修改意见与修订稿放在工作目录。",
    reply: "周总好，合并转发里的细节和 v3 协议已核对完。主要关注第 6.2 条违约上限变动较大，我按上次共识标注了三处修订建议，马上把修订稿发群里给您过目。",
  },
  voice: {
    badge: "长语音防漏单",
    badgeClass: "badge badge-accent",
    session: "跨群紧急待办聚合（3 个群）",
    time: "刚刚",
    input: "原始消息：会计私聊 54 秒语音催本周三前补报个税；大客户在群里追问样品快递单号；房东通知下月 10 号续约。",
    verdict: "三条分散消息已在本机离线转文字并收敛进「待你拍板」流，家人私聊已自动隔离在物理隐私锁内，零混入商业提醒。",
    reply: "收到，个税补充表我下午 4 点前发您；样品已寄出，顺丰单号我马上复制发到群里，预计明天中午前签收。",
  },
};

const tabs = [...document.querySelectorAll(".demo-tab")];
const badgeEl = document.getElementById("demo-badge");
const sessionEl = document.getElementById("demo-session");
const timeEl = document.getElementById("demo-time");
const inputEl = document.getElementById("demo-input");
const verdictEl = document.getElementById("demo-verdict");
const replyEl = document.getElementById("demo-reply");
const feedbackEl = document.getElementById("demo-feedback");
const copyBtn = document.getElementById("demo-copy-btn");
const cloneBtn = document.getElementById("copy-clone-btn");
const cloneCmd = document.getElementById("clone-cmd");

for (const tab of tabs) {
  tab.addEventListener("click", () => {
    const key = tab.getAttribute("data-scenario");
    const data = key ? SCENARIOS[key] : null;
    if (!data) return;
    for (const item of tabs) {
      item.setAttribute("aria-selected", item === tab ? "true" : "false");
    }
    if (badgeEl) {
      badgeEl.textContent = data.badge;
      badgeEl.className = data.badgeClass;
    }
    if (sessionEl) sessionEl.textContent = data.session;
    if (timeEl) timeEl.textContent = data.time;
    if (inputEl) inputEl.textContent = data.input;
    if (verdictEl) verdictEl.textContent = data.verdict;
    if (replyEl) replyEl.textContent = data.reply;
    if (feedbackEl) feedbackEl.textContent = "切回微信按 ⌘V 回车即发";
  });
}

copyBtn?.addEventListener("click", async () => {
  const text = replyEl?.textContent?.trim() ?? "";
  if (!text) return;
  try {
    await navigator.clipboard.writeText(text);
    if (feedbackEl) feedbackEl.textContent = "已装入剪贴板：在微信窗口按 ⌘V 回车即发送";
  } catch (err) {
    console.warn("[WeSlack landing] clipboard fallback:", err);
    if (feedbackEl) feedbackEl.textContent = "浏览器限制自动复制，请选中上方建议回复手动复制";
  }
});

cloneBtn?.addEventListener("click", async () => {
  const cmd = cloneCmd?.textContent?.trim() ?? "";
  if (!cmd) return;
  try {
    await navigator.clipboard.writeText(cmd);
    cloneBtn.textContent = "已复制命令";
    window.setTimeout(() => {
      cloneBtn.textContent = "复制源码克隆命令";
    }, 1800);
  } catch (err) {
    console.warn("[WeSlack landing] clone copy fallback:", err);
  }
});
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

> Local-first Personal Agent for desktop WeChat: read-only multi-modal ingestion, long-term person & deal memory with family privacy lock, non-cloud local agent execution, and 2-second clipboard handoff without process injection or automated message sending.

WeSlack runs beside desktop WeChat on macOS (13.0+ Universal Apple Silicon & Intel) and keeps raw chat databases, offline voice transcripts, and family conversations strictly on the user's machine. Every external action stops at explicit human approval and two-second clipboard handoff so primary WeChat accounts stay completely safe from account bans, unauthorized replies, or accidental cloud leaks.

Built with a Rust core (SQLite WAL, jieba Chinese full-text search, hybrid vector retrieval, and read-only MCP tooling) paired with a Tauri 2.0 React desktop shell, WeSlack turns fragmented multi-group quotes, nested forwarded threads, and long voice notes into structured channels, conflict alerts, and ready-to-paste human replies.

## Core Pages & Distribution
- [WeSlack Official Website](${SITE_ORIGIN}/): Complete product overview, interactive WeChat sidecar decision card workflow demo, safety comparison table, and transparent commercial plan tiers.
- [Download macOS Universal DMG (${RELEASE_VERSION})](${SITE_ORIGIN}/download/macos): Direct download redirect for the signed Universal macOS installer supporting both Apple Silicon and Intel Mac desktop environments.
- [Service Health & Release Metadata](${SITE_ORIGIN}/api/health): Machine-readable JSON status endpoint exposing the active release version tag, artifact filename, and canonical download paths.
- [Crawler & AI Retrieval Policy](${SITE_ORIGIN}/robots.txt): Explicit allowlist for real-time AI search bots including OAI-SearchBot, PerplexityBot, ClaudeBot, and Claude-SearchBot alongside the sitemap index.
- [XML Sitemap](${SITE_ORIGIN}/sitemap.xml): Canonical site URL index enabling deterministic discovery for search engines, answer engines, and autonomous buyer assistants.

## Source Code, Architecture & Documentation
- [GitHub Repository](${GITHUB_REPO_URL}): Complete open-source repository for weslack-core, weslack-cli, the Tauri 2.0 desktop workbench, and executable safety invariant gates.
- [Release Notes (${RELEASE_VERSION})](${GITHUB_RELEASES_URL}): Version changelog, macOS Universal DMG binary release asset, installation steps, and release verification checksums.
- [Project README & Quick Start](${GITHUB_REPO_URL}/blob/main/README.md): Three-layer Personal Agent desktop architecture, three absolute safety red lines, local build instructions, and read-only MCP setup.
- [ADR-006 Personal Agent Blueprint](${GITHUB_REPO_URL}/blob/main/docs/ADR/ADR-006-personal-agent.md): Technical architecture decision record detailing the Perceive, Remember, Act, and Two-Second Handoff execution stages.
- [ADR-001 to ADR-005 Foundations](${GITHUB_REPO_URL}/blob/main/docs/ADR/ADR-001-to-005.md): Foundational architecture decisions covering read-only WeChat snapshots, SQLite WAL indexing, and local-first storage isolation.
- [Chinese User Handbook](${GITHUB_REPO_URL}/blob/main/docs/help/zh/README.md): Simplified Chinese user guide covering privacy boundaries, outbound model routing disclosure, and self-healing error code remediation.
- [English User Handbook](${GITHUB_REPO_URL}/blob/main/docs/help/en/README.md): English end-user manual explaining local-first installation, whitelisted chat indexing, and operational troubleshooting steps.
- [Plans Single Source of Truth](${GITHUB_REPO_URL}/blob/main/src/catalog/plans.json): Canonical JSON catalog defining commercial pricing, monthly quotas, and compliance pledges shared by desktop UI and landing site.

## Security, Privacy & Verification
- [Untrusted Context Boundary](${GITHUB_REPO_URL}/blob/main/crates/weslack-core/src/untrusted_context.rs): Rust prompt-injection isolation envelope that scrubs nested delimiters and blocks forged trusted source labels.
- [Four-Scope Memory Isolation](${GITHUB_REPO_URL}/blob/main/crates/weslack-core/src/memory.rs): Rust audience-scope engine enforcing strict physical separation for FamilyPrivate and PersonalOneToOne memory profiles.
- [Read-Only MCP Bridge](${GITHUB_REPO_URL}/blob/main/crates/weslack-core/src/mcp_bridge.rs): Standard six-tool read-only MCP server allowing local coding assistants to query whitelisted memories while blocking family records.
- [Two-Second Clipboard Handoff](${GITHUB_REPO_URL}/blob/main/crates/weslack-core/src/handoff.rs): Native clipboard handoff module staging suggested human replies and POSIX file paths without injecting into WeChat memory.
- [Rust PBT & 500-Seed DST Suite](${GITHUB_REPO_URL}/blob/main/crates/weslack-core/tests/pbt_and_dst.rs): Executable Rust property-based tests, delta-debugging shrinker proofs, and 500-seed deterministic simulation verification.
- [Golden Evals Dataset](${GITHUB_REPO_URL}/blob/main/evals/golden_cases.json): Thirty-six offline golden evaluation cases grading IPI neutralization, filehelper routing, memory isolation, and approval summaries.

## Core Capabilities
- Read-only local ingestion for explicitly whitelisted WeChat work chats covering text, nested forwarded threads, offline voice transcription, local Apple Vision image text recognition, and workspace attachment staging.
- Four-scope long-term memory isolation (FamilyPrivate, PersonalOneToOne, ChannelOrGroup, WorkspaceShared) preventing family and 1-on-1 private notes from leaking into external group prompts or cloud exports.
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
Disallow: /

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
  copyFileSync(join(REPO_ROOT, "docs/evidence/screenshots/success-1440.png"), join(ASSETS_DIR, "workbench-1440.png"));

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
