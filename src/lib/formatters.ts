import type {
  ActionTodo,
  AnchorType,
  ApiProtocolMode,
  ChannelKind,
  CircleTier,
  DegradationKind,
  ProactiveKind,
  ProviderProtocol,
  ProviderSlotId,
  PublicProviderSettings,
  VisibilityLane,
} from "../types";

export const TRIAGE_INBOX_CHANNEL_ID = "ch-inbox-triage";

export type ActiveTab = "agent" | "channels" | "memory";
export type AgentSubView = "inbox" | "chat";
export type ChannelSubView = "stream" | "todos" | "clusters";
export type MemorySubView = "profiles" | "materials" | "deep" | "search";
export type ShellMode = "studio" | "sidecar";

export interface ProviderDraftState {
  active: ProviderSlotId;
  providers: Record<
    ProviderSlotId,
    {
      type: ProviderProtocol;
      base_url: string;
      model: string;
      api_key_env: string;
      api_protocol: ApiProtocolMode;
      vision_enabled: boolean;
      api_key: string;
      clear_key: boolean;
    }
  >;
  crm_connector: {
    endpoint_url: string;
    tenant_id: string;
    auth_env: string;
    auth_credential: string;
    clear_auth: boolean;
  };
}

export const CIRCLE_META: Record<CircleTier, { label: string; badge: string; hint: string }> = {
  family_inner: {
    label: "家人与至亲",
    badge: "家人至亲",
    hint: "高优温情关怀，启用本机隐私锁，严禁外发任何业务系统",
  },
  customer_delivery: {
    label: "接单与客户服务",
    badge: "客户接单",
    hint: "盯防未回提问、资料索要与交付承诺，回复后自动消警",
  },
  prospect_followup: {
    label: "商机推进跟进",
    badge: "商机跟进",
    hint: "识别报价意向、自动配资料并按节律提醒回访",
  },
  network_nurture: {
    label: "好友与人脉维护",
    badge: "好友人脉",
    hint: "记住口头约定，长久未联系时温和提醒保温问候",
  },
  community_radar: {
    label: "行业社群机会雷达",
    badge: "机会雷达",
    hint: "默认静默零打扰，仅命中关注订阅或合作机会时浮出",
  },
};

export const PROVIDER_META: Record<
  ProviderSlotId,
  { title: string; hint: string; urlPlaceholder: string; modelPlaceholder: string }
> = {
  local: {
    title: "仅在本机电脑运行（推荐，聊天不出电脑）",
    hint: "默认使用本机离线规则整理；也可在高级选项里接通本机已装智能体或本地离线模型。",
    urlPlaceholder: "留空即可使用内置离线整理",
    modelPlaceholder: "本机默认引擎",
  },
  byok: {
    title: "使用我自己的模型账号（DeepSeek / 千问 / Kimi 等）",
    hint: "支持 DeepSeek、通义千问、Kimi、豆包、智谱 GLM、硅基流动一键填入；发往服务商前会自动隐藏手机号、银行卡号与密钥。",
    urlPlaceholder: "https://api.deepseek.com/v1",
    modelPlaceholder: "deepseek-chat",
  },
  cloud: {
    title: "WeSlack 托管服务（免折腾配置）",
    hint: "由托管服务直接提供整理能力，发送前先在本地隐藏敏感信息，云端不保存聊天原文。",
    urlPlaceholder: "https://cloud.weslack.example/v1",
    modelPlaceholder: "weslack-cloud-pro",
  },
};

export function proactiveKindLabel(kind: ProactiveKind): string {
  switch (kind) {
    case "family_care":
      return "家人关怀";
    case "order_or_service":
      return "接单与服务";
    case "opportunity_radar":
      return "合作机会";
    case "followup_nudge":
      return "跟进窗口";
    case "friend_nurture":
      return "好友保温";
    case "scheduled_reminder":
      return "定时提醒";
    case "fact_conflict":
      return "前后说法不一致";
    case "daily_brief":
      return "每日简报";
  }
}

export function formatDateTimeShort(unixSeconds: number): string {
  if (!unixSeconds) return "";
  const d = new Date(unixSeconds * 1000);
  return d.toLocaleString("zh-CN", {
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
  });
}

export function formatClock(unixSeconds: number): string {
  if (!unixSeconds) return "";
  const d = new Date(unixSeconds * 1000);
  return d.toLocaleTimeString("zh-CN", {
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
  });
}

export function richCardBadgeLabel(displayText: string): string | null {
  if (displayText.startsWith("[小程序")) return "微信小程序";
  if (displayText.startsWith("[公众号链接") || displayText.startsWith("[链接]")) return "公众号 / 链接";
  if (displayText.startsWith("[视频号")) return "微信视频号";
  if (displayText.startsWith("[微信转账")) return "微信转账";
  if (displayText.startsWith("[位置]")) return "位置信息";
  if (displayText.startsWith("[名片推荐]")) return "名片推荐";
  if (displayText.startsWith("[图片文字]")) return "图片已识字";
  if (displayText.startsWith("[合并转发展开")) return "合并转发已展开";
  if (displayText.startsWith("[语音转文字]")) return "语音已转字";
  return null;
}

export function isTextOnlyModelHint(model: string): boolean {
  const lower = model.trim().toLowerCase();
  if (!lower) return false;
  if (lower.includes("vl") || lower.includes("vision") || lower.includes("omni")) {
    return false;
  }
  const hints = [
    "deepseek-chat",
    "deepseek-reasoner",
    "deepseek-v3",
    "deepseek-r1",
    "deepseek-coder",
    "qwq",
    "qwen-turbo",
    "local-rule",
  ];
  return hints.some((h) => lower.includes(h));
}

export function toProviderDraft(ps: PublicProviderSettings): ProviderDraftState {
  return {
    active: ps.active,
    providers: {
      local: {
        type: ps.providers.local.provider_type ?? "ollama",
        base_url: ps.providers.local.base_url,
        model: ps.providers.local.model,
        api_key_env: ps.providers.local.api_key_env,
        api_protocol: ps.providers.local.api_protocol ?? "chat_completions",
        vision_enabled: Boolean(ps.providers.local.vision_enabled),
        api_key: "",
        clear_key: false,
      },
      byok: {
        type: ps.providers.byok.provider_type ?? "openai",
        base_url: ps.providers.byok.base_url,
        model: ps.providers.byok.model,
        api_key_env: ps.providers.byok.api_key_env,
        api_protocol: ps.providers.byok.api_protocol ?? "chat_completions",
        vision_enabled: Boolean(ps.providers.byok.vision_enabled),
        api_key: "",
        clear_key: false,
      },
      cloud: {
        type: ps.providers.cloud.provider_type ?? "openai",
        base_url: ps.providers.cloud.base_url,
        model: ps.providers.cloud.model,
        api_key_env: ps.providers.cloud.api_key_env,
        api_protocol: ps.providers.cloud.api_protocol ?? "chat_completions",
        vision_enabled: Boolean(ps.providers.cloud.vision_enabled),
        api_key: "",
        clear_key: false,
      },
    },
    crm_connector: {
      endpoint_url: ps.crm_connector?.endpoint_url ?? "",
      tenant_id: ps.crm_connector?.tenant_id ?? "",
      auth_env: ps.crm_connector?.auth_env || "WESLACK_CRM_TOKEN",
      auth_credential: "",
      clear_auth: false,
    },
  };
}

export function describeDataDestination(ps: PublicProviderSettings | null): {
  shortText: string;
  text: string;
  remote: boolean;
} {
  if (!ps || ps.active === "local") {
    const localProto = ps?.providers.local.provider_type;
    const rawModel = ps?.active_model?.trim() ?? "";
    const friendlyModel =
      !rawModel || rawModel === "local-rule-v2" || rawModel === "auto"
        ? "内置离线引擎"
        : rawModel;
    if (localProto === "local_agent") {
      return {
        shortText: "仅在本机运行 · 本机智能体",
        text: `数据流向：先在本地隐藏手机号与密钥，再交给本机已装智能体（${friendlyModel}）整理；微信原始记录不出本机。`,
        remote: false,
      };
    }
    const hasLoopback = Boolean(ps?.providers.local.base_url.trim());
    return {
      shortText: hasLoopback ? "仅在本机运行 · 本地模型" : "仅在本机运行",
      text: hasLoopback
        ? `数据流向：仅在本机离线模型处理（${friendlyModel}），原始聊天记录绝不离开你的电脑。`
        : "数据流向：仅在本机离线整理，所有聊天记录与语音图片均不离开你的电脑。",
      remote: false,
    };
  }
  const slotLabel = ps.active === "cloud" ? "托管服务" : "自有模型";
  const host = ps.destination_host ?? "尚未填写服务地址";
  const modelSuffix = ps.active_model ? `（${ps.active_model}）` : "";
  return {
    shortText: `发往 ${host}`,
    text: `数据流向：整理摘要会隐藏敏感信息后发往${slotLabel} ${host}${modelSuffix}，微信原始记录仍只留在本机。`,
    remote: true,
  };
}

export function extractSuggestedReply(resultText: string): string | null {
  const raw = resultText.trim();
  if (!raw) return null;
  const marker = "【建议群回复】";
  const idx = raw.indexOf(marker);
  if (idx >= 0) {
    let body = raw.slice(idx + marker.length).trim();
    const stopIdx = body.indexOf("NEEDS_CONFIRMATION:");
    if (stopIdx >= 0) {
      body = body.slice(0, stopIdx).trim();
    }
    if (body) return body;
  }
  return null;
}

export function entryKindLabel(kind: string): string {
  switch (kind) {
    case "chat":
      return "群聊/对话";
    case "notes":
      return "备忘/纪要";
    case "article":
      return "文档/复盘";
    default:
      return "业务记录";
  }
}

export function degradationLabel(kind: DegradationKind): string | null {
  switch (kind) {
    case "voice_untranscribed":
      return "语音待转写";
    case "quote_collapsed":
      return "引用已折叠";
    case "forward_summary":
      return "合并转发外层";
    case "image_encrypted":
      return "图片待识图";
    default:
      return null;
  }
}

export function categoryLabel(cat: ActionTodo["category"]): string {
  switch (cat) {
    case "quote":
      return "报价核定";
    case "deadline":
      return "时间节点";
    case "mention_me":
      return "点名待办";
    default:
      return "交付承诺";
  }
}

export function channelKindLabel(kind: ChannelKind): string {
  switch (kind) {
    case "triage_inbox":
      return "待整理的新聊天";
    case "customer_deal":
      return "客户与商机";
    case "partner_ops":
      return "伙伴与协同";
    case "topic_radar":
      return "机会雷达";
    case "family_private":
      return "家人私密锁";
  }
}

export function laneMeta(lane: VisibilityLane): { label: string; cardClass: string; badgeClass: string } {
  switch (lane) {
    case "customer_facing":
      return { label: "对客台面", cardClass: "span-lane-facing", badgeClass: "tag-accent" };
    case "internal_backchannel":
      return { label: "幕后底牌", cardClass: "span-lane-backchannel", badgeClass: "tag-warning" };
    case "radar_signal":
      return { label: "社群信号", cardClass: "", badgeClass: "" };
  }
}

export function anchorTypeLabel(kind: AnchorType): string {
  switch (kind) {
    case "domain":
      return "企业域名";
    case "company_name":
      return "企业简称";
    case "external_person":
      return "外部联系人";
    case "file_prefix":
      return "文件前缀";
    case "keyword_phrase":
      return "业务短语";
  }
}

export function connectorDisplayName(target: string): string {
  switch (target) {
    case "feishu":
      return "飞书";
    case "wecom":
      return "企业微信";
    case "dingtalk":
      return "钉钉";
    case "notion":
      return "Notion";
    default:
      return target;
  }
}

export function humanizeProactiveDisplay(text: string): string {
  if (!text) return "";
  return text
    .replace(/\[Auto-Fork\s+[^\]]+\]/g, "[系统预警]")
    .replace(/\[[A-Z]{2,6}告警\]/g, "[采集提醒]")
    .replace(/探针退化/g, "状态波动")
    .replace(/\bdegraded\s*=\s*True\b/gi, "采集暂缓")
    .replace(/\bdegraded\s*=\s*False\b/gi, "采集正常")
    .replace(/\bweslack_running\s*=\s*True\b/gi, "应用运行中")
    .replace(/\bweslack_running\s*=\s*False\b/gi, "应用未运行")
    .replace(/\b[a-z][a-z0-9]*(?:\.[a-z][a-z0-9_]*){1,}\b(?=\s|\(|$|[,，])/g, (match) =>
      match.includes("_") ? "系统自动检查项" : match,
    )
    .replace(/\(0:[^)]*\)/g, "（响应超时）")
    .replace(/\b[a-z][a-z0-9_]*=(?:True|False|\d+)\b/g, "状态已记录");
}
