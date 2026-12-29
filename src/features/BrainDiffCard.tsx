import { memo, type ReactElement } from "react";
import { IconCheck, IconUndo } from "../components/Icons";
import type { BrainDiffReceipt } from "../types";

export interface BrainDiffCardProps {
  receipt: BrainDiffReceipt;
  undone?: boolean;
  busyAction: string | null;
  onUndoBrainRevision?: (revisionId: string) => void;
  onOpenLivingBrain?: () => void;
}

function brainAreaLabel(fileKey: string, fallbackTitle?: string): string {
  switch (fileKey) {
    case "user":
      return "关于我";
    case "memory":
      return "长期记忆";
    case "rules":
    case "routines":
      return "盯梢与规矩";
    case "soul":
      return "性格与红线";
    default:
      return fallbackTitle || "分身大脑";
  }
}

export const BrainDiffCard = memo(function BrainDiffCard({
  receipt,
  undone = false,
  busyAction,
  onUndoBrainRevision,
  onOpenLivingBrain,
}: BrainDiffCardProps): ReactElement {
  const areaLabel = brainAreaLabel(receipt.file_key, receipt.file_title);
  const isUndoing = busyAction === `undo-brain-${receipt.revision_id}`;
  const canUndo =
    !undone &&
    receipt.can_undo !== false &&
    Boolean(receipt.revision_id) &&
    Boolean(onUndoBrainRevision);
  const hasBudget =
    typeof receipt.char_count === "number" &&
    typeof receipt.char_budget === "number" &&
    receipt.char_budget > 0;

  return (
    <aside
      className={`brain-diff-card${undone ? " brain-diff-undone" : ""}`}
      data-testid="brain-diff-card"
      aria-label="分身大脑变更回执"
    >
      <div className="brain-diff-head">
        <h3 className={`tag-badge${undone ? "" : " tag-accent"}`}>
          <IconCheck size={16} />
          <span>{undone ? `已撤销 · ${areaLabel}` : `已更新 · ${areaLabel}`}</span>
        </h3>
        {hasBudget && (
          <span className="mono muted-copy">
            {receipt.char_count}/{receipt.char_budget} 字
          </span>
        )}
      </div>

      <p className="brain-diff-summary body-copy">
        {receipt.diff_summary || "已按你的要求记住并更新设定。"}
      </p>

      <div className="brain-diff-actions">
        {canUndo && (
          <button
            type="button"
            className="btn btn-compact"
            data-testid="brain-diff-undo-btn"
            disabled={isUndoing}
            onClick={() => onUndoBrainRevision?.(receipt.revision_id)}
          >
            <IconUndo size={16} />
            <span>{isUndoing ? "撤销中…" : "撤销这次改动"}</span>
          </button>
        )}
        {onOpenLivingBrain && (
          <button
            type="button"
            className="btn btn-compact"
            data-testid="brain-diff-open-btn"
            onClick={onOpenLivingBrain}
          >
            <span>查看分身大脑</span>
          </button>
        )}
      </div>
    </aside>
  );
});
