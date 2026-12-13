const SCENARIOS = {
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
