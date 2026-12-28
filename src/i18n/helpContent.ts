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
    heading: "自助使用与故障恢复手册",
    intro: "WeSlack 是长在微信旁边的本地优先个人智能体分身，严格遵守不写微信、不劫持进程与白名单隔离原则，未授权会话绝不读取正文。",
    quickSteps: [
      "在「分身（⌘1）」设定主理人语气与边界红线、一键生成今日分身简报，审批待拍板任务或直接对话本机多执行器；完成后可一键组合回传文字回复与产出文件，切回微信粘贴发送。",
      "在「#频道（⌘2）」按客户与事项拆清跨群脉络，支持小程序/公众号/视频号/转账/位置/名片富卡片解析、合并转发深层展开、离线语音转写、端侧提取图中文字，以及行动待办推送飞书、企微、钉钉、Notion 或导出本地 .ics 日历。",
      "在「记忆与资料（⌘3）」维护人物与事项长期记忆档案（自动预警多版本金额口径变动，支持非家人联系人朋友圈动态刷新与家人隐私硬锁）、一键导入微信收藏夹、粘贴深析台账，或按 ⌘K 发起全局混合检索。",
      "在「设置」中一键选用 DeepSeek、通义千问、Kimi、豆包、智谱 GLM、硅基流动或 LM Studio / llama.cpp / MLX-Serve 本机回环预设，顶栏实时披露数据是否离开本机以及具体主机名。"
    ],
    errorsHeading: "结构化错误码自愈速查",
    articles: [
      {
        code: "ERR_SESSION_NOT_WHITELISTED",
        title: "会话尚未授权监听",
        fix: "点击提示框中的「授权加入监听白名单」，或打开「设置」勾选对应群聊后保存。"
      },
      {
        code: "ERR_VAULT_UNAVAILABLE",
        title: "本地历史消息源未就绪",
        fix: "请在「设置」核对本地数据源命令路径是否可用，或切换为「屏幕视觉 OCR 零侵入模式」。"
      },
      {
        code: "ERR_UIPI_PRIVILEGE_MISMATCH",
        title: "桌面窗口权限层级不一致",
        fix: "请以标准用户身份重新启动聊天客户端，或保持侧边栏独立置顶继续使用。"
      },
      {
        code: "ERR_EMBEDDING_DIM_MISMATCH",
        title: "检索向量维度不一致",
        fix: "打开「设置」找到「本地检索库向量维度」，点击「按该维度重建向量索引」即可恢复。"
      },
      {
        code: "ERR_WEBHOOK_DELIVERY_FAILED",
        title: "外部连接器推送未送达",
        fix: "打开「设置」核对飞书、企业微信、钉钉或 Notion 的消息推送地址，保存后重试推送。"
      }
    ]
  },
  en: {
    heading: "Self-Service Guide & Recovery",
    intro: "WeSlack is a local-first Personal Agent built alongside WeChat. It enforces strict read-only access and opt-in whitelisting; unauthorized chats are never indexed.",
    quickSteps: [
      "Open Agent (⌘1) to configure your Owner Persona & reply style, generate a Daily Personal Brief, review deliverables awaiting confirmation, and chat with 7 local executors, then bundle-handoff replies and output files to WeChat in two seconds.",
      "Open #Channels (⌘2) to inspect cross-group threads with parsed Mini-Program, Official Account, Video Channel, Transfer, Location, and Contact cards, deep-unpacked merged forwards, offline voice ASR, on-device image OCR, and todos synced to Feishu, WeCom, DingTalk, Notion, or .ics calendar.",
      "Open Memory & Vault (⌘3) to manage persistent Person & Matter profiles (with conflict alerts, opt-in non-family Moments signals, and hard Family privacy lock), import WeChat Favorites in one click, paste deep ledgers, or press ⌘K for hybrid search.",
      "Pick one-click presets for DeepSeek, Qwen, Kimi, Doubao, GLM, SiliconFlow, or local loopback endpoints (LM Studio / llama.cpp / Magpie / MLX-Serve) in Settings; the top bar always discloses whether text stays local or goes to a named host."
    ],
    errorsHeading: "Self-Healing Error Reference",
    articles: [
      {
        code: "ERR_SESSION_NOT_WHITELISTED",
        title: "Session excluded by whitelist",
        fix: "Click Authorize Session directly on the alert banner, or enable the group inside Settings."
      },
      {
        code: "ERR_VAULT_UNAVAILABLE",
        title: "Local message source unavailable",
        fix: "Check the local data source command in Settings, or switch to Visual OCR fallback mode."
      },
      {
        code: "ERR_UIPI_PRIVILEGE_MISMATCH",
        title: "Desktop window privilege mismatch",
        fix: "Restart the desktop chat client under standard user privileges, or keep standalone top-most mode active."
      },
      {
        code: "ERR_EMBEDDING_DIM_MISMATCH",
        title: "Vector dimension mismatch",
        fix: "Open Settings, check Local Vector Dimension, and click Rebuild Vector Index to re-align stored chunks."
      },
      {
        code: "ERR_WEBHOOK_DELIVERY_FAILED",
        title: "External connector delivery failed",
        fix: "Verify your Feishu, WeCom, DingTalk, or Notion message push address in Settings and retry pushing the item."
      }
    ]
  }
};
