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
    intro: "本侧边栏严格遵守只读零打扰与群聊白名单隔离原则，未勾选白名单的会话绝不读取正文。",
    quickSteps: [
      "点击顶栏「导入本地会话」可同步最近群聊列表，在设置中勾选白名单后即可按需读取消息。",
      "在「粘贴深析」标签页直接粘贴微信报价群、语音转文字或手机备忘录，一键提取定版事实、拍板依据、阻塞根因与冲突风险，并保存至本机检索。",
      "在「设置」中按需切换本机离线处理、自有 API Key 或 WeSlack Cloud 托管网关，顶栏会实时标明数据是否离开本机以及具体发往的主机名。",
      "切换到「行动待办」可勾选、编辑或删除自动检出的报价与时间节点事项，并一键推送到飞书多维表格或 Notion。"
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
    intro: "WeSlack enforces strict read-only access and opt-in group whitelisting. Unauthorized chats are never indexed.",
    quickSteps: [
      "Click Import Local Chats in the top bar to list recent groups, then authorize target work groups in Settings.",
      "Open Paste & Deep Ledger to paste any chat log, voice transcript, or memo and extract concrete facts, quote versions, decisions, blockers, risks, and copy-only reply drafts.",
      "Switch between Local offline processing, Bring Your Own API Key, or WeSlack Cloud in Settings; the top bar always states whether text stays local or goes to a named host.",
      "Switch to Action Items to check off, edit, or push extracted quotes and deadlines to Feishu Bitable or Notion."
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
