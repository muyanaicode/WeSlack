import { memo, useMemo, type ReactElement } from "react";
import type { UnifiedDecisionItem } from "../lib/decisionStream";
import { formatDateTimeShort } from "../lib/formatters";
import { StructuredLedgerTable, type LedgerColumnSpec } from "../ui/primitives/index";

interface DecisionLedgerRow {
  id: string;
  title: string;
  sessionTitle: string;
  badgeText: string;
  circleBadge: string;
  timestamp: number;
  disabled?: boolean;
  source: UnifiedDecisionItem;
}

export const DecisionLedgerTable = memo(function DecisionLedgerTable({
  items,
  onSelectItem,
  onRefresh,
}: {
  items: UnifiedDecisionItem[];
  onSelectItem: (idx: number) => void;
  onRefresh: () => void;
}): ReactElement {
  const rows = useMemo<DecisionLedgerRow[]>(
    () =>
      items.map((item) => ({
        id: item.id,
        title: item.title,
        sessionTitle: item.sessionTitle,
        badgeText: item.badgeText,
        circleBadge: item.circleBadge,
        timestamp: item.timestamp,
        disabled: item.task?.status === "running",
        source: item,
      })),
    [items],
  );

  const columns = useMemo<LedgerColumnSpec<DecisionLedgerRow>[]>(
    () => [
      {
        id: "title",
        header: "事项标题",
        accessor: (row) => row.title,
        cell: (row) => <span className="field-label">{row.title}</span>,
      },
      {
        id: "sessionTitle",
        header: "会话对象",
        accessor: (row) => row.sessionTitle,
      },
      {
        id: "badgeText",
        header: "状态",
        accessor: (row) => row.badgeText,
        cell: (row) => <span className="tag-badge">{row.badgeText}</span>,
      },
      {
        id: "circleBadge",
        header: "范围",
        accessor: (row) => row.circleBadge,
      },
      {
        id: "timestamp",
        header: "时间",
        numeric: true,
        accessor: (row) => row.timestamp,
        cell: (row) => formatDateTimeShort(row.timestamp),
      },
    ],
    [],
  );

  return (
    <StructuredLedgerTable
      data={rows}
      columns={columns}
      caption="待拍板事项与简报台账"
      searchPlaceholder="搜索事项、会话或状态…"
      emptyTitle="当前没有待拍板条目"
      emptyHint="守护进程会自动感知新消息，也可点下方立即巡检。"
      emptyActionLabel="立即巡检"
      onEmptyAction={onRefresh}
      onRowActivate={(row) => {
        const idx = items.findIndex((i) => i.id === row.id);
        if (idx >= 0) onSelectItem(idx);
      }}
    />
  );
});
