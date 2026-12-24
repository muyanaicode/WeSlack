import { useState, type ReactElement } from "react";
import { DayPicker } from "react-day-picker";
import { zhCN } from "react-day-picker/locale/zh-CN";
import { ContextualPopover } from "./ContextualPopover";

export function formatLocalDateKey(date: Date): string {
  const y = date.getFullYear();
  const m = String(date.getMonth() + 1).padStart(2, "0");
  const d = String(date.getDate()).padStart(2, "0");
  return `${y}-${m}-${d}`;
}

export function isTimestampOnDate(unixSec: number, date: Date): boolean {
  if (!unixSec) return false;
  const target = new Date(unixSec * 1000);
  return (
    target.getFullYear() === date.getFullYear() &&
    target.getMonth() === date.getMonth() &&
    target.getDate() === date.getDate()
  );
}

export function TimelineDateFilter({
  selectedDate,
  onSelectDate,
  label = "按日期筛选",
}: {
  selectedDate: Date | undefined;
  onSelectDate: (next: Date | undefined) => void;
  label?: string;
}): ReactElement {
  const [open, setOpen] = useState(false);

  const triggerText = selectedDate
    ? `${selectedDate.getMonth() + 1}月${selectedDate.getDate()}日`
    : label;

  return (
    <div className="ws-date-filter-wrap">
      <ContextualPopover
        ariaLabel="选择筛选日期"
        triggerLabel={selectedDate ? `已选日期 ${triggerText}，点击切换` : label}
        triggerClassName={`btn btn-compact ws-date-trigger ${selectedDate ? "is-active" : ""}`}
        triggerContent={
          <span className="ws-date-trigger-text">
            <span>{triggerText}</span>
          </span>
        }
        placement="bottom-end"
        open={open}
        onOpenChange={setOpen}
      >
        {(close) => (
          <div className="ws-calendar-popover" data-testid="timeline-date-picker">
            <DayPicker
              mode="single"
              locale={zhCN}
              selected={selectedDate}
              onSelect={(date) => {
                onSelectDate(date);
                close();
              }}
              classNames={{
                root: "ws-rdp-root",
                months: "ws-rdp-months",
                month: "ws-rdp-month",
                month_caption: "ws-rdp-caption",
                caption_label: "ws-rdp-caption-label",
                nav: "ws-rdp-nav",
                button_previous: "btn btn-compact ws-rdp-nav-btn",
                button_next: "btn btn-compact ws-rdp-nav-btn",
                month_grid: "ws-rdp-grid",
                weekdays: "ws-rdp-weekdays",
                weekday: "ws-rdp-weekday",
                week: "ws-rdp-week",
                day: "ws-rdp-day",
                day_button: "ws-rdp-day-btn mono",
                selected: "is-selected",
                today: "is-today",
                outside: "is-outside",
                disabled: "is-disabled",
              }}
            />
            <div className="ws-calendar-footer">
              <button
                type="button"
                className="btn btn-compact"
                onClick={() => {
                  onSelectDate(new Date());
                  close();
                }}
              >
                今天
              </button>
              <button
                type="button"
                className="btn btn-compact"
                disabled={!selectedDate}
                onClick={() => {
                  onSelectDate(undefined);
                  close();
                }}
              >
                查看全部日期
              </button>
            </div>
          </div>
        )}
      </ContextualPopover>
    </div>
  );
}
