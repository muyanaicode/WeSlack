export interface HelpArticle {
  code: string;
  title: string;
  fix: string;
}

export interface HelpBundle {
  heading: string;
  intro: string;
  quickSteps: string[];
  errorsHeading: string;
  articles: HelpArticle[];
}

export const HELP_BUNDLES: Record<"zh" | "en", HelpBundle> = {
  zh: {
    heading: "使用指南与常见问题",
    intro: "WeSlack 是贴在桌面微信旁边的本地个人助手。它绝不替你自动发消息、绝不修改微信，未选中的聊天绝不读取。",
    quickSteps: [
      "在「主分身（⌘1）」直接问今天谁找你最急、核对「我答应的 / 等对方回的」承诺、查看今日简报，或微调分身拟好的真人短句后一键复制切回微信粘贴发出。",
      "在「微信对话（⌘2）」按客户与事项自动归类跨群聊天，支持小程序、公众号、视频号、转账、位置、名片卡片阅读，自动展开合并转发、离线听懂长语音、识别截图文字，并把待办一键加入系统日历或同步飞书、企微、钉钉、Notion。",
      "在「人脉与事（⌘3）」沉淀联系人与项目长期记忆（前后报价或日期有出入自动提醒，家人私密聊天默认锁在本机不外流）、一键导入微信收藏、粘贴长记录提炼要点，或按 ⌘K 秒找原话。",
      "在「设置」中先勾选你允许查看的微信聊天，按需切换离线本地运行或 DeepSeek、通义千问、Kimi、豆包、智谱 GLM 等主流模型，顶栏始终如实告知文字留在本机还是发往哪家服务商。"
    ],
    errorsHeading: "常见问题一键排查",
    articles: [
      {
        code: "ERR_SESSION_NOT_WHITELISTED",
        title: "这个聊天还没开启查看权限",
        fix: "点提示条里的「允许查看此聊天」，或打开「设置 → 选择要听的微信聊天」勾选对应群聊后保存。"
      },
      {
        code: "ERR_VAULT_UNAVAILABLE",
        title: "暂时读不到本机微信记录",
        fix: "请确认桌面微信已登录，或打开「设置 → 高级与开发者选项」核对本地记录源路径，也可改用屏幕识别模式。"
      },
      {
        code: "ERR_UIPI_PRIVILEGE_MISMATCH",
        title: "桌面窗口权限不一致，暂时无法贴边跟随",
        fix: "请用普通权限重新打开桌面微信，或者直接把 WeSlack 窗口独立放在微信旁边使用。"
      },
      {
        code: "ERR_EMBEDDING_DIM_MISMATCH",
        title: "本机搜索索引需要重新整理",
        fix: "打开「设置 → 高级与开发者选项」，点击「重建本机搜索索引」即可恢复正常查找。"
      },
      {
        code: "ERR_WEBHOOK_DELIVERY_FAILED",
        title: "外部群消息同步未送达",
        fix: "打开「设置 → 高级与开发者选项」，核对飞书、企业微信、钉钉或 Notion 的接收链接，保存后再点一次同步。"
      }
    ]
  },
  en: {
    heading: "Quick Guide & Troubleshooting",
    intro: "WeSlack is a local-first personal assistant right beside desktop WeChat. It stays strictly read-only, never sends messages for you, and never reads chats you have not selected.",
    quickSteps: [
      "In Chief of Staff (⌘1), see who needs you most today, review two-way commitments (what you promised vs. what you are waiting on), read your Daily Brief, tweak ready replies inline, and copy back to WeChat in one click.",
      "In WeChat Threads (⌘2), follow each client or topic across multiple groups with readable Mini-Program, article, transfer, and location cards, unpacked merged forwards, offline voice transcripts, image text reading, and one-click calendar or Feishu/WeCom/DingTalk/Notion sync.",
      "In People & Notes (⌘3), keep persistent profiles for people and matters (with automatic alerts when prices or dates contradict earlier promises and a hard local lock for Family chats), import WeChat Favorites, analyze pasted notes, or press ⌘K to search original messages.",
      "In Settings, pick which WeChat chats WeSlack may read, and choose between offline local mode or presets like DeepSeek, Qwen, Kimi, Doubao, GLM, and local MLX-Serve. The top bar always discloses whether text stays on your Mac or goes to a named host."
    ],
    errorsHeading: "Common Issues & Quick Fixes",
    articles: [
      {
        code: "ERR_SESSION_NOT_WHITELISTED",
        title: "This chat is not enabled yet",
        fix: "Click Allow This Chat on the banner, or open Settings and check the chat under your selected WeChat chats."
      },
      {
        code: "ERR_VAULT_UNAVAILABLE",
        title: "Local WeChat history is temporarily unavailable",
        fix: "Make sure desktop WeChat is signed in, or open Settings -> Advanced Options to check the local data source or switch to screen reading mode."
      },
      {
        code: "ERR_UIPI_PRIVILEGE_MISMATCH",
        title: "Window permission mismatch prevents sidecar snapping",
        fix: "Restart desktop WeChat under normal user permissions, or keep WeSlack pinned beside WeChat in standalone mode."
      },
      {
        code: "ERR_EMBEDDING_DIM_MISMATCH",
        title: "Local search index needs a quick rebuild",
        fix: "Open Settings -> Advanced Options and click Rebuild Local Search Index to restore search."
      },
      {
        code: "ERR_WEBHOOK_DELIVERY_FAILED",
        title: "External workspace push could not be delivered",
        fix: "Open Settings -> Advanced Options, check your Feishu, WeCom, DingTalk, or Notion push link, save, and retry."
      }
    ]
  }
};
