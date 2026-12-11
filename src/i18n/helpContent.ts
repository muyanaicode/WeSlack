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
      "在「分身（⌘1）」查看待你拍板的自主执行成果、今日关键动态与直接对话；智能体干完活后可一键复制建议回复或装填产出文件到剪贴板，切回微信直接粘贴发送。",
      "在「#频道（⌘2）」按客户与事项自动拆清跨群对话脉络，支持合并转发深层展开、微信语音本机离线转写、行动待办推送飞书或 Notion 与 24 小时话题折叠。",
      "在「记忆与资料（⌘3）」维护人物与事项长期记忆档案（家人至亲默认启用本机隐私锁）、随手资料弹药库、粘贴深析台账，或在任意页面按 ⌘K 发起全局混合检索。",
      "在「设置」中按需切换本机离线处理、自有 API Key 或 WeSlack Cloud 托管网关，顶栏会实时标明数据是否离开本机以及具体发往的主机名。"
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
        fix: "打开「设置」核对飞书或 Notion 的 HTTPS Webhook 地址，保存后重试推送。"
      }
    ]
  },
  en: {
    heading: "Self-Service Guide & Recovery",
    intro: "WeSlack is a local-first Personal Agent built alongside WeChat. It enforces strict read-only access and opt-in whitelisting; unauthorized chats are never indexed.",
    quickSteps: [
      "Open Agent (⌘1) to review completed deliverables awaiting confirmation, today's urgent events, and live local agent chats, then copy replies or stage output files to your clipboard for instant paste in WeChat.",
      "Open #Channels (⌘2) to inspect cross-group threads with deep-unpacked merged forwards, local offline voice transcription, action items synced to Feishu or Notion, and 24-hour topic clusters.",
      "Open Memory & Vault (⌘3) to manage persistent Person & Matter memory profiles (with local privacy lock for family), quick-send materials, paste deep ledgers, or press ⌘K anywhere for hybrid search.",
      "Switch between Local offline processing, Bring Your Own API Key, or WeSlack Cloud in Settings; the top bar always states whether text stays local or goes to a named host."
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
        fix: "Verify your Feishu or Notion HTTPS Webhook URL in Settings and retry pushing the item."
      }
    ]
  }
};
