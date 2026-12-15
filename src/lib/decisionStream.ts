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
}): UnifiedDecisionItem[] {
  const { agentTasks, todayEvents, proactiveItems, filter, executors } = input;
  const items: UnifiedDecisionItem[] = [];
  const seenProactiveIds = new Set<string>();
  const seenTaskKeys = new Set<string>();

  const executorName = (id?: string): string | undefined => {
    if (!id) return undefined;
    return executors.find((e) => e.id === id)?.label ?? id;
  };

  // 1. Agent tasks (highest actionable signal: needs_confirmation, proposed, running)
  for (const task of agentTasks) {
    if (task.status === "dismissed" || task.status === "done") continue;
    const reply = extractSuggestedReply(task.result);
    const tier: DecisionTier =
      task.status === "needs_confirmation"
        ? "ready"
        : task.status === "running"
          ? "running"
          : "urgent";
    const rank =
      task.status === "needs_confirmation"
        ? 100
        : task.status === "proposed"
          ? 85
          : task.status === "running"
            ? 70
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
    const tier: DecisionTier = isFamily
      ? "family"
      : item.suggested_reply && isUrgent
        ? "ready"
        : isUrgent
          ? "urgent"
          : "followup";
    const rank = isFamily
      ? 96
      : item.session_id === "filehelper"
        ? 98
        : tier === "ready"
          ? 95
          : isUrgent
            ? 86
            : item.kind === "fact_conflict"
              ? 88
              : item.kind === "scheduled_reminder"
                ? 82
                : item.circle === "network_nurture" && item.kind !== "friend_nurture"
                  ? 78
                  : 50;
    const badgeText = isFamily
      ? "家人私密"
      : item.session_id === "filehelper"
        ? "随身指令"
        : item.kind === "fact_conflict"
          ? "口径冲突"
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
          : (CIRCLE_META[item.circle]?.badge ?? "重点跟进"),
      circle: item.circle,
      sessionId: item.session_id,
      sessionTitle: item.session_title || "微信会话",
      timestamp: item.remind_at_ts ?? item.created_at_ts,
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
    if (entry.sessionId && !isDistinctReminder && entry.sessionId !== "filehelper") {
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
      badge: "口径冲突预警",
      sessionTitle: conflictMem.title,
      title: `${conflictMem.title} 存在多版本信息冲突`,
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
