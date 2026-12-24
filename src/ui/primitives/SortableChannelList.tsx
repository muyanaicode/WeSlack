import { useEffect, useLayoutEffect, useRef, useState, type ReactElement, type ReactNode } from "react";
import {
  closestCenter,
  DndContext,
  KeyboardSensor,
  PointerSensor,
  useSensor,
  useSensors,
  type DragEndEvent,
} from "@dnd-kit/core";
import {
  arrayMove,
  SortableContext,
  sortableKeyboardCoordinates,
  useSortable,
  verticalListSortingStrategy,
} from "@dnd-kit/sortable";
import { CSS } from "@dnd-kit/utilities";

export interface SortableItemDescriptor {
  id: string;
  label: string;
}

function SortableRow({
  id,
  index,
  total,
  label,
  onMoveByOffset,
  children,
}: {
  id: string;
  index: number;
  total: number;
  label: string;
  onMoveByOffset: (id: string, delta: -1 | 1) => void;
  children: ReactNode;
}): ReactElement {
  const {
    attributes,
    listeners,
    setNodeRef,
    setActivatorNodeRef,
    transform,
    transition,
    isDragging,
  } = useSortable({ id });
  const nodeRef = useRef<HTMLDivElement | null>(null);

  useLayoutEffect(() => {
    const el = nodeRef.current;
    if (!el) return;
    const reduced =
      typeof window !== "undefined" &&
      window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    el.style.transform = CSS.Transform.toString(transform) ?? "";
    el.style.transition = reduced ? "none" : (transition ?? "");
  }, [transform, transition]);

  return (
    <div
      ref={(node) => {
        nodeRef.current = node;
        setNodeRef(node);
      }}
      className={`ws-sortable-row ${isDragging ? "is-dragging" : ""}`}
      data-testid={`sortable-item-${id}`}
    >
      <button
        ref={setActivatorNodeRef}
        type="button"
        className="ws-drag-handle"
        aria-label={`拖动排序 ${label}（当前第 ${index + 1} 位，共 ${total} 项）`}
        title="按住拖动，或聚焦后按空格与方向键调整顺序"
        {...attributes}
        {...listeners}
      >
        <svg
          width={14}
          height={14}
          viewBox="0 0 16 16"
          fill="currentColor"
          aria-hidden="true"
        >
          <circle cx="5" cy="4" r="1.3" />
          <circle cx="11" cy="4" r="1.3" />
          <circle cx="5" cy="8" r="1.3" />
          <circle cx="11" cy="8" r="1.3" />
          <circle cx="5" cy="12" r="1.3" />
          <circle cx="11" cy="12" r="1.3" />
        </svg>
      </button>
      <div className="ws-sortable-content">{children}</div>
      {total > 1 && (
        <div className="ws-sortable-kb-btns">
          <button
            type="button"
            className="ws-sort-step-btn"
            aria-label={`上移 ${label}`}
            disabled={index === 0}
            onClick={() => onMoveByOffset(id, -1)}
          >
            ↑
          </button>
          <button
            type="button"
            className="ws-sort-step-btn"
            aria-label={`下移 ${label}`}
            disabled={index === total - 1}
            onClick={() => onMoveByOffset(id, 1)}
          >
            ↓
          </button>
        </div>
      )}
    </div>
  );
}

export function SortableChannelList<T extends SortableItemDescriptor>({
  items,
  ariaLabel,
  onReorder,
  renderItem,
}: {
  items: T[];
  ariaLabel: string;
  onReorder: (nextIds: string[]) => void;
  renderItem: (item: T, index: number) => ReactNode;
}): ReactElement {
  const [announcement, setAnnouncement] = useState("");
  const sensors = useSensors(
    useSensor(PointerSensor, { activationConstraint: { distance: 6 } }),
    useSensor(KeyboardSensor, { coordinateGetter: sortableKeyboardCoordinates }),
  );

  useEffect(() => {
    if (!announcement) return;
    const timer = window.setTimeout(() => setAnnouncement(""), 2000);
    return () => window.clearTimeout(timer);
  }, [announcement]);

  const applyMove = (activeId: string, oldIndex: number, newIndex: number) => {
    if (oldIndex < 0 || newIndex < 0 || oldIndex === newIndex) return;
    const moved = arrayMove(items, oldIndex, newIndex);
    onReorder(moved.map((item) => item.id));
    const target = items.find((i) => i.id === activeId);
    if (target) {
      setAnnouncement(`已将「${target.label}」调整到第 ${newIndex + 1} 位`);
    }
  };

  const handleDragEnd = (event: DragEndEvent) => {
    const { active, over } = event;
    if (!over || active.id === over.id) return;
    const oldIndex = items.findIndex((item) => item.id === String(active.id));
    const newIndex = items.findIndex((item) => item.id === String(over.id));
    applyMove(String(active.id), oldIndex, newIndex);
  };

  const handleMoveByOffset = (id: string, delta: -1 | 1) => {
    const oldIndex = items.findIndex((item) => item.id === id);
    applyMove(id, oldIndex, oldIndex + delta);
  };

  return (
    <div className="ws-sortable-list" role="list" aria-label={ariaLabel} data-testid="sortable-channel-list">
      <div className="visually-hidden" role="status" aria-live="polite" aria-atomic="true">
        {announcement}
      </div>
      <DndContext
        sensors={sensors}
        collisionDetection={closestCenter}
        onDragEnd={handleDragEnd}
        onDragCancel={() => setAnnouncement("已取消排序，恢复原顺序")}
      >
        <SortableContext items={items.map((item) => item.id)} strategy={verticalListSortingStrategy}>
          {items.map((item, idx) => (
            <SortableRow
              key={item.id}
              id={item.id}
              index={idx}
              total={items.length}
              label={item.label}
              onMoveByOffset={handleMoveByOffset}
            >
              {renderItem(item, idx)}
            </SortableRow>
          ))}
        </SortableContext>
      </DndContext>
    </div>
  );
}
