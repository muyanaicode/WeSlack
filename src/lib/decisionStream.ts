import type {
  ActionTodo,
  AgentExecutor,
  AgentTask,
  CircleTier,
  MaterialAsset,
  MemoryProfile,
  ProactiveItem,
  VirtualChannel,
} from "../types";
import { CIRCLE_META, extractSuggestedReply, proactiveKindLabel } from "./formatters";

export type DecisionFilter = "all" | "actionable" | CircleTier | "reminders";

export type DecisionTier = "ready" | "urgent" | "running" | "followup" | "family";

export interface UnifiedDecisionItem {
  id: string;
  sourceKind: "agent_task" | "proactive";
  tier: DecisionTier;
  rank: number;
  badgeText: string;
  circleBadge: string;
  circle: CircleTier;
  sessionId: string;
  sessionTitle: string;
  timestamp: number;
  title: string;
  contextLine: string;
  agentSummary: string;
  suggestedReply: string | null;
  matchedMaterials: MaterialAsset[];
  remindAtTs?: number | null;
  task?: AgentTask;
  proactive?: ProactiveItem;
  executorLabel?: string;
}

export interface OnboardingAhaHighlight {
  badge: string;
  sessionTitle: string;
  title: string;
  summary: string;
  suggestedReply: string | null;
}

export const DAILY_FOCUS_CAP = 7;

export interface FocusStreamPartition {
  focusItems: UnifiedDecisionItem[];
  backlogItems: UnifiedDecisionItem[];
}

function normalizeTitleKey(sessionId: string, title: string): string {
  const head = title
    .toLowerCase()
    .replace(/[\s\p{P}\p{S}]+/gu, "")
    .slice(0, 14);
  return `${sessionId}::${head}`;
}

export function partitionFocusStream(
  items: UnifiedDecisionItem[],
  cap = DAILY_FOCUS_CAP,
): FocusStreamPartition {
  if (items.length <= cap) {
    return { focusItems: items, backlogItems: [] };
  }
  return {
    focusItems: items.slice(0, cap),
    backlogItems: items.slice(cap),
  };
}

export function buildUnifiedDecisionStream(input: {
  agentTasks: AgentTask[];
  todayEvents: ProactiveItem[];
  proactiveItems: ProactiveItem[];
  filter: DecisionFilter;
  executors: AgentExecutor[];
  nowSec?: number;
}): UnifiedDecisionItem[] {
  const { agentTasks, todayEvents, proactiveItems, filter, executors } = input;
  const nowSec = input.nowSec ?? Math.floor(Date.now() / 1000);
  const items: UnifiedDecisionItem[] = [];
  const seenProactiveIds = new Set<string>();
  const seenTaskKeys = new Set<string>();

  const executorName = (id?: string): string | undefined => {
    if (!id) return undefined;
    return executors.find((e) => e.id === id)?.label ?? id;
  };

  // 1. Agent tasks (time-decayed so historical tasks never starve live WeChat reminders)
  for (const task of agentTasks) {
    if (task.status === "dismissed" || task.status === "done") continue;
    const reply = extractSuggestedReply(task.result);
    const taskTs = task.updated_ts || task.created_ts || 0;
    const ageSec = Math.max(0, nowSec - taskTs);
    const tier: DecisionTier =
      task.status === "needs_confirmation"
        ? "ready"
        : task.status === "running"
          ? "running"
          : "urgent";
    const rank =
      task.status === "needs_confirmation"
        ? ageSec < 7200
          ? 100
          : ageSec < 28800
            ? 86
            : 70
        : task.status === "proposed"
          ? ageSec < 14400
            ? 84
            : 66
          : task.status === "running"
            ? 78
            : 45;
    const badgeText =
      task.status === "needs_confirmation"
        ? "待你拍板"
        : task.status === "proposed"
          ? "待批准执行"
          : task.status === "running"
            ? "分身执行中"
            : "待重新处理";
    const workspaceHint = task.plan.startsWith("已绑定工作区")
      ? "已挂载专属工作区"
      : "已挂载本机长期记忆";

    seenTaskKeys.add(normalizeTitleKey(task.source_session_id, task.title));
    items.push({
      id: `task:${task.task_id}`,
      sourceKind: "agent_task",
      tier,
      rank,
      badgeText,
      circleBadge: workspaceHint,
      circle: "customer_delivery",
      sessionId: task.source_session_id,
      sessionTitle: task.source_session_title || "本地会话",
      timestamp: task.updated_ts || task.created_ts,
      title: task.title,
      contextLine: task.trigger_text,
      agentSummary: task.result && !reply ? task.result.slice(0, 260) : "",
      suggestedReply: reply,
      matchedMaterials: [],
      task,
      executorLabel: executorName(task.agent_id),
    });
  }

  // 2. Merge proactiveItems + todayEvents with strict deduplication
  const combinedProactive = [...proactiveItems, ...todayEvents];
  for (const item of combinedProactive) {
    if (seenProactiveIds.has(item.item_id)) continue;
    seenProactiveIds.add(item.item_id);

    // 延后且尚未到期的卡不进入决策流（否则未来 remind_at_ts 会把 snoozed 卡顶到首位占住聚焦位）。
    if (item.status === "snoozed" && item.remind_at_ts != null && item.remind_at_ts > nowSec) {
      continue;
    }

    const dedupKey = normalizeTitleKey(item.session_id, item.title);
    if (seenTaskKeys.has(dedupKey)) {
      const existing = items.find(
        (x) =>
          x.sourceKind === "agent_task" &&
          normalizeTitleKey(x.sessionId, x.title) === dedupKey,
      );
      if (existing) {
        if (!existing.suggestedReply && item.suggested_reply) {
          existing.suggestedReply = item.suggested_reply;
        }
        if (existing.matchedMaterials.length === 0 && item.matched_materials.length > 0) {
          existing.matchedMaterials = item.matched_materials;
        }
        continue;
      }
    }

    const isFamily = item.circle === "family_inner";
    const isUrgent = item.priority === "p0_urgent";
    const isCompanyRun = item.dedup_key.startsWith("company-run:");
    const isCloudApproval = item.dedup_key.startsWith("cloud-approval:");
    const isDecisionLedger = item.dedup_key.startsWith("decision-ledger:");
    const isCompanyLike = isCompanyRun || isCloudApproval || isDecisionLedger;
    const isRecentNotified = Boolean(
      item.notified_at_ts && nowSec - item.notified_at_ts <= 10800,
    );
    const isFreshUrgent = isUrgent && nowSec - item.created_at_ts <= 14400;
    const isDueReminder =
      item.kind === "scheduled_reminder" &&
      Boolean(item.remind_at_ts && item.remind_at_ts <= nowSec + 86400);
    const isRecentService =
      item.kind === "order_or_service" && nowSec - item.created_at_ts <= 21600;
    const tier: DecisionTier = isFamily
      ? "family"
      : item.suggested_reply && isUrgent
        ? "ready"
        : isUrgent || isRecentNotified
          ? "urgent"
          : "followup";
    // 公司待批卡固定 97：不抢 fresh urgent/任务(100-103) 与随身指令(101) 的聚焦位（旧逻辑会落到 103 占满 7/7）。
    const rank = isFamily
      ? 106
      : isCompanyLike
        ? 97
        : isRecentNotified || isFreshUrgent
          ? 103
          : item.session_id === "filehelper"
            ? 101
            : tier === "ready"
              ? 95
              : isDueReminder
                ? 93
                : isRecentService
                  ? 89
                  : item.kind === "fact_conflict"
                    ? 88
                    : isUrgent
                      ? 86
                      : item.kind === "scheduled_reminder"
                        ? 82
                        : item.circle === "network_nurture" && item.kind !== "friend_nurture"
                          ? 78
                          : 50;
    const badgeText = isFamily
      ? "家人私密"
      : item.session_id === "filehelper"
        ? "随身指令"
        : isCloudApproval
          ? "云端待拍板"
          : isDecisionLedger
            ? "账本待拍板"
            : isCompanyRun
              ? "公司待拍板"
              : item.kind === "fact_conflict"
            ? "前后说法不一致"
            : isRecentNotified
              ? "微信提醒"
              : isUrgent
                ? "今日必回"
                : proactiveKindLabel(item.kind);

    items.push({
      id: `pro:${item.item_id}`,
      sourceKind: "proactive",
      tier,
      rank,
      badgeText,
      circleBadge:
        item.session_id === "filehelper"
          ? "文件传输助手"
          : isCloudApproval
            ? "云端 AI Native 公司"
            : isDecisionLedger
              ? "公司决策账本"
              : isCompanyRun
                ? "AI Native 公司"
                : (CIRCLE_META[item.circle]?.badge ?? "重点跟进"),
      circle: item.circle,
      sessionId: item.session_id,
      sessionTitle: item.session_title || "微信会话",
      timestamp: item.notified_at_ts ?? item.remind_at_ts ?? item.created_at_ts,
      title: item.title,
      contextLine: item.evidence_excerpt || item.summary,
      agentSummary: item.evidence_excerpt && item.summary !== item.evidence_excerpt ? item.summary : "",
      suggestedReply: item.suggested_reply?.trim() ? item.suggested_reply.trim() : null,
      matchedMaterials: item.matched_materials ?? [],
      remindAtTs: item.remind_at_ts,
      proactive: item,
    });
  }

  // 3. Sort then collapse duplicate routine cards per session so 1 person/group = 1 live focus card
  items.sort((a, b) => b.rank - a.rank || b.timestamp - a.timestamp);
  const consolidated: UnifiedDecisionItem[] = [];
  const seenSessionIndex = new Map<string, number>();
  for (const entry of items) {
    const isDistinctReminder =
      entry.proactive?.kind === "scheduled_reminder" && Boolean(entry.remindAtTs);
    // 公司待批卡共用虚拟 session（company-daemon），每张都是独立运行/独立裁决，不能按会话折叠。
    const isCompanyRun = Boolean(
      entry.proactive?.dedup_key.startsWith("company-run:") ||
        entry.proactive?.dedup_key.startsWith("cloud-approval:") ||
        entry.proactive?.dedup_key.startsWith("decision-ledger:"),
    );
    if (
      entry.sessionId &&
      !isDistinctReminder &&
      !isCompanyRun &&
      entry.sessionId !== "filehelper"
    ) {
      const prevIdx = seenSessionIndex.get(entry.sessionId);
      if (prevIdx !== undefined) {
        const primary = consolidated[prevIdx];
        if (!primary.suggestedReply && entry.suggestedReply) {
          primary.suggestedReply = entry.suggestedReply;
        }
        if (primary.matchedMaterials.length === 0 && entry.matchedMaterials.length > 0) {
          primary.matchedMaterials = entry.matchedMaterials;
        }
        continue;
      }
      seenSessionIndex.set(entry.sessionId, consolidated.length);
    }
    consolidated.push(entry);
  }

  // 4. Apply filter
  const filtered = consolidated.filter((entry) => {
    if (filter === "all") return true;
    if (filter === "actionable") {
      return entry.tier === "ready" || entry.tier === "urgent" || entry.tier === "running";
    }
    if (filter === "reminders") {
      return Boolean(entry.remindAtTs) || entry.proactive?.kind === "scheduled_reminder";
    }
    return entry.circle === filter;
  });

  filtered.sort((a, b) => b.rank - a.rank || b.timestamp - a.timestamp);
  return filtered;
}

export function pickOnboardingAhaCard(input: {
  decisionItems: UnifiedDecisionItem[];
  todos: ActionTodo[];
  memoryProfiles: MemoryProfile[];
  channels: VirtualChannel[];
}): OnboardingAhaHighlight | null {
  const bestDecision =
    input.decisionItems.find((d) => d.circle !== "family_inner" && Boolean(d.suggestedReply)) ??
    input.decisionItems.find((d) => d.circle !== "family_inner");
  if (bestDecision) {
    return {
      badge: bestDecision.badgeText,
      sessionTitle: bestDecision.sessionTitle,
      title: bestDecision.title,
      summary: bestDecision.agentSummary || bestDecision.contextLine,
      suggestedReply: bestDecision.suggestedReply,
    };
  }

  const conflictMem = input.memoryProfiles.find(
    (m) => m.circle !== "family_inner" && (m.conflict_alerts?.length ?? 0) > 0,
  );
  if (conflictMem) {
    return {
      badge: "前后说法不一致",
      sessionTitle: conflictMem.title,
      title: `${conflictMem.title} 前后报价或时间说法有出入`,
      summary: conflictMem.conflict_alerts?.[0] ?? conflictMem.summary,
      suggestedReply: null,
    };
  }

  const bestTodo = input.todos.find((t) => !t.completed);
  if (bestTodo) {
    return {
      badge: bestTodo.amount_hint ? `涉及 ${bestTodo.amount_hint}` : "待兑现承诺",
      sessionTitle: bestTodo.session_title,
      title: bestTodo.title,
      summary: bestTodo.source_excerpt || "分身已从微信群聊自动提取该交付节点，支持一键同步日程或企微/飞书。",
      suggestedReply: null,
    };
  }

  const activeCh = input.channels.find(
    (c) => c.kind !== "family_private" && c.kind !== "triage_inbox" && c.span_count > 0,
  );
  if (activeCh) {
    return {
      badge: "跨群脉络已归位",
      sessionTitle: `#${activeCh.display_name}`,
      title: `已自动串联 ${activeCh.span_count} 段围绕 ${activeCh.display_name} 的跨群对话`,
      summary: activeCh.summary_snapshot || "客户专群与内部私聊已按对客台面和幕后底牌自动拆清。",
      suggestedReply: null,
    };
  }

  return null;
}

export function selectLiveWeChatReminders(
  proactiveItems: ProactiveItem[],
  nowSec = Math.floor(Date.now() / 1000),
  limit = 4,
): ProactiveItem[] {
  const candidates = proactiveItems.filter((item) => {
    if (item.status !== "pending" && item.status !== "notified") return false;
    if (
      item.dedup_key.startsWith("company-run:") ||
      item.dedup_key.startsWith("cloud-approval:") ||
      item.dedup_key.startsWith("decision-ledger:")
    )
      return false;
    const notifiedRecently = Boolean(
      item.notified_at_ts && nowSec - item.notified_at_ts <= 86400,
    );
    if (item.kind === "daily_brief" && !notifiedRecently) return false;
    return (
      notifiedRecently ||
      item.kind === "scheduled_reminder" ||
      item.circle === "family_inner" ||
      item.priority === "p0_urgent"
    );
  });

  candidates.sort((a, b) => {
    const aNotified = a.notified_at_ts && nowSec - a.notified_at_ts <= 86400 ? 1 : 0;
    const bNotified = b.notified_at_ts && nowSec - b.notified_at_ts <= 86400 ? 1 : 0;
    if (bNotified !== aNotified) return bNotified - aNotified;
    const aFamily = a.circle === "family_inner" ? 1 : 0;
    const bFamily = b.circle === "family_inner" ? 1 : 0;
    if (bFamily !== aFamily) return bFamily - aFamily;
    const aUrgent = a.priority === "p0_urgent" ? 1 : 0;
    const bUrgent = b.priority === "p0_urgent" ? 1 : 0;
    if (bUrgent !== aUrgent) return bUrgent - aUrgent;
    const aTs = a.notified_at_ts ?? a.remind_at_ts ?? a.created_at_ts;
    const bTs = b.notified_at_ts ?? b.remind_at_ts ?? b.created_at_ts;
    return bTs - aTs;
  });

  return candidates.slice(0, limit);
}

const VIRTUAL_SESSION_IDS = new Set([
  "company-daemon",
  "cloud-runtime",
  "decision-ledger",
  "filehelper",
  "chat-chief-of-staff",
]);

export function isVirtualSessionId(sessionId?: string | null): boolean {
  const clean = sessionId?.trim() ?? "";
  return clean.length === 0 || VIRTUAL_SESSION_IDS.has(clean);
}

export interface DailyFocusJumpItem {
  id: string;
  sessionId: string;
  sessionTitle: string;
  title: string;
  badgeText: string;
  ageLabel: string;
  stalled: boolean;
  focusIdx: number;
}

export interface DailyFocusSummary {
  greeting: string;
  summaryLine: string;
  items: DailyFocusJumpItem[];
}

export function formatRelativeAgeLabel(timestampSec: number, nowSec: number): string {
  if (!timestampSec || timestampSec <= 0) return "时间待补";
  const diff = Math.max(0, nowSec - timestampSec);
  if (diff < 60) return "刚刚";
  if (diff < 3600) return `${Math.floor(diff / 60)} 分钟前`;
  if (diff < 86400) return `${Math.floor(diff / 3600)} 小时前`;
  return `${Math.floor(diff / 86400)} 天前`;
}

export function buildDailyFocusSummary(input: {
  focusItems: UnifiedDecisionItem[];
  awaitingReplyCount?: number;
  activeCommitmentsCount?: number;
  pausedSessionsCount?: number;
  ownerName?: string;
  nowSec?: number;
  limit?: number;
}): DailyFocusSummary {
  const nowSec = input.nowSec ?? Math.floor(Date.now() / 1000);
  const hour = new Date(nowSec * 1000).getHours();
  const baseGreeting =
    hour >= 5 && hour < 12
      ? "早上好"
      : hour >= 12 && hour < 14
        ? "中午好"
        : hour >= 14 && hour < 18
          ? "下午好"
          : hour >= 18 && hour < 23
            ? "晚上好"
            : "夜深了";
  const owner = input.ownerName?.trim();
  const greeting =
    owner && owner !== "我" && owner !== "主理人"
      ? `${baseGreeting}，${owner}`
      : baseGreeting;

  const parts: string[] = [];
  if (input.focusItems.length > 0) parts.push(`待拍板 ${input.focusItems.length} 项`);
  if ((input.awaitingReplyCount ?? 0) > 0) parts.push(`待回会话 ${input.awaitingReplyCount} 个`);
  if ((input.activeCommitmentsCount ?? 0) > 0) {
    parts.push(`生效约定 ${input.activeCommitmentsCount} 条`);
  }
  if ((input.pausedSessionsCount ?? 0) > 0) {
    parts.push(`已暂停自动跟进 ${input.pausedSessionsCount} 个`);
  }
  const summaryLine =
    parts.length > 0 ? parts.join(" · ") : "眼下暂无急办事项，分身持续静默巡检";

  const cap = Math.max(1, Math.min(4, input.limit ?? 4));
  const items: DailyFocusJumpItem[] = input.focusItems.slice(0, cap).map((item, idx) => {
    const ageSec = item.timestamp > 0 ? Math.max(0, nowSec - item.timestamp) : 0;
    const isUrgentTier = item.tier === "urgent" || item.tier === "ready" || item.tier === "family";
    const stalled = ageSec >= (isUrgentTier ? 4 * 3600 : 24 * 3600);
    return {
      id: item.id,
      sessionId: item.sessionId,
      sessionTitle: item.sessionTitle,
      title: item.title,
      badgeText: item.badgeText,
      ageLabel: formatRelativeAgeLabel(item.timestamp, nowSec),
      stalled,
      focusIdx: idx,
    };
  });

  return { greeting, summaryLine, items };
}
