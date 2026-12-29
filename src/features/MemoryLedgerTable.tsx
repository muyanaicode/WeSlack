import { memo, useMemo, type ReactElement } from "react";
import { CIRCLE_META } from "../lib/formatters";
import type { MemoryProfile } from "../types";
import { StructuredLedgerTable, type LedgerColumnSpec } from "../ui/primitives/index";

interface MemoryLedgerRow {
  id: string;
  title: string;
  kindLabel: string;
  circleLabel: string;
  commitmentsCount: number;
  alertsCount: number;
  summary: string;
  disabled?: boolean;
  profile: MemoryProfile;
}

export const MemoryLedgerTable = memo(function MemoryLedgerTable({
  profiles,
  onOpenSheet,
  onRefresh,
}: {
  profiles: MemoryProfile[];
  onOpenSheet?: (profile: MemoryProfile) => void;
  onRefresh: () => void;
}): ReactElement {
  const rows = useMemo<MemoryLedgerRow[]>(
    () =>
      profiles.map((prof) => ({
        id: prof.memory_id,
        title: prof.title,
        kindLabel: prof.kind === "person" ? "人物" : "事项",
        circleLabel: prof.circle === "family_inner" ? "家人私密锁" : CIRCLE_META[prof.circle].badge,
        commitmentsCount: prof.commitments.length,
        alertsCount: prof.conflict_alerts?.length ?? 0,
        summary: prof.summary || prof.subtitle || "已沉淀长期记忆",
        profile: prof,
      })),
    [profiles],
  );

  const columns = useMemo<LedgerColumnSpec<MemoryLedgerRow>[]>(
    () => [
      {
        id: "title",
        header: "名称",
        accessor: (row) => row.title,
        cell: (row) => <span className="field-label">{row.title}</span>,
      },
      {
        id: "kindLabel",
        header: "类型",
        accessor: (row) => row.kindLabel,
        cell: (row) => <span className="tag-badge">{row.kindLabel}</span>,
      },
      {
        id: "circleLabel",
        header: "范围",
        accessor: (row) => row.circleLabel,
      },
      {
        id: "commitmentsCount",
        header: "约定",
        numeric: true,
        accessor: (row) => row.commitmentsCount,
      },
      {
        id: "alertsCount",
        header: "冲突",
        numeric: true,
        accessor: (row) => row.alertsCount,
        cell: (row) =>
          row.alertsCount > 0 ? (
            <span className="tag-badge tag-warning">{row.alertsCount}</span>
          ) : (
            <span>0</span>
          ),
      },
      {
        id: "summary",
        header: "概况",
        accessor: (row) => row.summary,
      },
    ],
    [],
  );

  return (
    <section aria-label="人物与事项长期记忆列表">
      <h3 className="visually-hidden">人物与事项长期记忆列表</h3>
      <StructuredLedgerTable
        data={rows}
        columns={columns}
        caption="人物与事项长期记忆列表"
        searchPlaceholder="搜索人名、事项、范围或概况…"
        emptyTitle="暂无匹配的记忆档案"
        emptyHint="点击「从微信聊天刷新」自动整理联系人与事项档案。"
        emptyActionLabel="刷新记忆"
        onEmptyAction={onRefresh}
        onRowActivate={(row) => onOpenSheet?.(row.profile)}
      />
    </section>
  );
});
