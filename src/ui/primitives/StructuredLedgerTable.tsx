import { useDeferredValue, useEffect, useMemo, useState, type ReactElement, type ReactNode } from "react";
import {
  columnFilteringFeature,
  createFilteredRowModel,
  createSortedRowModel,
  filterFn_includesString,
  globalFilteringFeature,
  rowSortingFeature,
  sortFn_alphanumeric,
  sortFn_text,
  tableFeatures,
  useTable,
  type ColumnDef,
  type SortingState,
} from "@tanstack/react-table";

export type LedgerTableState = "ready" | "loading" | "empty" | "error";

export interface LedgerColumnSpec<T> {
  id: string;
  header: string;
  accessor: (row: T) => string | number;
  cell?: (row: T) => ReactNode;
  sortable?: boolean;
  numeric?: boolean;
}

const ledgerFeatures = tableFeatures({
  columnFilteringFeature,
  globalFilteringFeature,
  rowSortingFeature,
  filteredRowModel: createFilteredRowModel(),
  sortedRowModel: createSortedRowModel(),
  filterFns: { includesString: filterFn_includesString },
  sortFns: { alphanumeric: sortFn_alphanumeric, text: sortFn_text },
});

const DEFAULT_VISIBLE_ROWS = 60;

export function StructuredLedgerTable<T extends { id: string; disabled?: boolean }>({
  data,
  columns,
  caption,
  searchPlaceholder = "筛选台账条目…",
  state = "ready",
  errorMessage,
  emptyTitle = "暂无台账记录",
  emptyHint = "新消息与事项沉淀后会自动出现在此表格中。",
  onRetry,
  onEmptyAction,
  emptyActionLabel = "刷新列表",
  onRowActivate,
}: {
  data: T[];
  columns: LedgerColumnSpec<T>[];
  caption: string;
  searchPlaceholder?: string;
  state?: LedgerTableState;
  errorMessage?: string;
  emptyTitle?: string;
  emptyHint?: string;
  onRetry?: () => void;
  onEmptyAction?: () => void;
  emptyActionLabel?: string;
  onRowActivate?: (row: T) => void;
}): ReactElement {
  const [sorting, setSorting] = useState<SortingState>([]);
  const [globalFilter, setGlobalFilter] = useState("");
  const deferredGlobalFilter = useDeferredValue(globalFilter);
  const [visibleLimit, setVisibleLimit] = useState(DEFAULT_VISIBLE_ROWS);

  useEffect(() => {
    setVisibleLimit(DEFAULT_VISIBLE_ROWS);
  }, [deferredGlobalFilter]);

  const columnDefs = useMemo<ColumnDef<typeof ledgerFeatures, T, unknown>[]>(
    () =>
      columns.map((col) => ({
        id: col.id,
        header: col.header,
        accessorFn: (row) => col.accessor(row),
        enableSorting: col.sortable !== false,
        cell: (ctx) => {
          if (col.cell) return col.cell(ctx.row.original);
          return String(ctx.getValue() ?? "");
        },
        sortFn: col.numeric ? "alphanumeric" : "text",
      })),
    [columns],
  );

  const table = useTable(
    {
      features: ledgerFeatures,
      columns: columnDefs,
      data,
      getRowId: (row) => row.id,
      state: { sorting, globalFilter: deferredGlobalFilter },
      onSortingChange: setSorting,
      onGlobalFilterChange: setGlobalFilter,
      globalFilterFn: "includesString",
    },
    (s) => ({ sorting: s.sorting, globalFilter: s.globalFilter }),
  );

  if (state === "loading") {
    return (
      <div className="ws-ledger-shell" aria-busy="true" data-testid="ledger-table-loading">
        <div className="skeleton-stack" aria-hidden="true">
          <div className="skeleton-bar skeleton-bar-lg" />
          <div className="skeleton-bar" />
          <div className="skeleton-bar" />
          <div className="skeleton-bar skeleton-bar-sm" />
        </div>
      </div>
    );
  }

  if (state === "error") {
    return (
      <div className="ws-ledger-state status-banner status-banner-error" role="alert" data-testid="ledger-table-error">
        <p className="body-copy">{errorMessage || "台账读取失败，请检查本机数据源后重试。"}</p>
        {onRetry && (
          <button type="button" className="btn btn-compact" onClick={onRetry}>
            重新加载
          </button>
        )}
      </div>
    );
  }

  if (data.length === 0) {
    return (
      <div className="ws-ledger-state empty-state" data-testid="ledger-table-empty">
        <p className="field-label">{emptyTitle}</p>
        <p className="muted-copy">{emptyHint}</p>
        {onEmptyAction && (
          <button type="button" className="btn btn-primary btn-compact" onClick={onEmptyAction}>
            {emptyActionLabel}
          </button>
        )}
      </div>
    );
  }

  const rows = table.getRowModel().rows;
  const visibleRows = rows.length > visibleLimit ? rows.slice(0, visibleLimit) : rows;
  const remainingRows = Math.max(0, rows.length - visibleRows.length);

  return (
    <div className="ws-ledger-shell" data-testid="structured-ledger-table">
      <div className="ws-ledger-toolbar">
        <input
          type="search"
          className="text-input ws-ledger-search"
          aria-label={searchPlaceholder}
          placeholder={searchPlaceholder}
          value={globalFilter}
          onChange={(e) => setGlobalFilter(e.target.value)}
        />
        <span className="mono muted-copy ws-ledger-count">
          {rows.length} / {data.length} 条
        </span>
      </div>

      {rows.length === 0 ? (
        <div className="ws-ledger-state empty-state" data-testid="ledger-table-filtered-empty">
          <p className="body-copy">没有符合「{globalFilter}」的台账条目。</p>
          <button
            type="button"
            className="btn btn-compact"
            onClick={() => setGlobalFilter("")}
          >
            清除筛选词
          </button>
        </div>
      ) : (
        <div className="ws-ledger-scroll" tabIndex={0} role="region" aria-label={caption}>
          <table className="ws-ledger-table">
            <caption className="visually-hidden">{caption}</caption>
            <thead>
              {table.getHeaderGroups().map((headerGroup) => (
                <tr key={headerGroup.id}>
                  {headerGroup.headers.map((header) => {
                    const colSpec = columns.find((c) => c.id === header.column.id);
                    const sorted = header.column.getIsSorted();
                    const ariaSort =
                      sorted === "asc"
                        ? "ascending"
                        : sorted === "desc"
                          ? "descending"
                          : "none";
                    return (
                      <th
                        key={header.id}
                        scope="col"
                        aria-sort={header.column.getCanSort() ? ariaSort : undefined}
                        className={colSpec?.numeric ? "is-numeric" : undefined}
                      >
                        {header.column.getCanSort() ? (
                          <button
                            type="button"
                            className="ws-ledger-sort-btn"
                            onClick={header.column.getToggleSortingHandler()}
                          >
                            <span>
                              <table.FlexRender header={header} />
                            </span>
                            <span className="muted-copy ws-ledger-sort-icon" aria-hidden="true">
                              {sorted === "asc" ? (
                                <svg width={12} height={12} viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth={1.5}>
                                  <path d="M3 7.5 6 4.5l3 3" />
                                </svg>
                              ) : sorted === "desc" ? (
                                <svg width={12} height={12} viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth={1.5}>
                                  <path d="M3 4.5 6 7.5l3-3" />
                                </svg>
                              ) : (
                                <svg width={12} height={12} viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth={1.2}>
                                  <path d="M3.5 4.5 6 2l2.5 2.5" />
                                  <path d="M3.5 7.5 6 10l2.5-2.5" />
                                </svg>
                              )}
                            </span>
                          </button>
                        ) : (
                          <table.FlexRender header={header} />
                        )}
                      </th>
                    );
                  })}
                </tr>
              ))}
            </thead>
            <tbody>
              {visibleRows.map((row) => {
                const isDisabled = Boolean(row.original.disabled);
                return (
                  <tr
                    key={row.id}
                    className={`${isDisabled ? "is-disabled" : ""} ${
                      onRowActivate && !isDisabled ? "is-clickable" : ""
                    }`}
                    aria-disabled={isDisabled || undefined}
                    onClick={() => {
                      if (!isDisabled && onRowActivate) {
                        onRowActivate(row.original);
                      }
                    }}
                  >
                    {row.getAllCells().map((cell) => {
                      const colSpec = columns.find((c) => c.id === cell.column.id);
                      return (
                        <td
                          key={cell.id}
                          className={colSpec?.numeric ? "mono is-numeric" : undefined}
                        >
                          <table.FlexRender cell={cell} />
                        </td>
                      );
                    })}
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
      {remainingRows > 0 && (
        <div className="topbar-row">
          <button
            type="button"
            className="btn btn-compact"
            onClick={() => setVisibleLimit((prev) => prev + DEFAULT_VISIBLE_ROWS)}
          >
            显示更多（剩余 {remainingRows} 条）
          </button>
        </div>
      )}
    </div>
  );
}
