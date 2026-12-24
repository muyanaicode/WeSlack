import { useEffect, useRef, type ReactElement } from "react";
import { Command } from "cmdk";
import { IconClose, IconHash, IconSearch } from "../../components/Icons";

export interface CommandMenuEntry {
  id: string;
  group: string;
  title: string;
  subtitle: string;
  keywords?: string;
  badge?: string;
  warning?: boolean;
  onRun: () => void;
}

export function CommandMenu({
  open,
  query,
  onQueryChange,
  entries,
  searching,
  onClose,
}: {
  open: boolean;
  query: string;
  onQueryChange: (val: string) => void;
  entries: CommandMenuEntry[];
  searching: boolean;
  onClose: () => void;
}): ReactElement {
  const inputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    if (!open) return;
    const frame = window.requestAnimationFrame(() => {
      inputRef.current?.focus();
    });
    return () => window.cancelAnimationFrame(frame);
  }, [open]);

  const groups: Array<{ label: string; items: CommandMenuEntry[] }> = [];
  for (const item of entries) {
    const existing = groups.find((g) => g.label === item.group);
    if (existing) existing.items.push(item);
    else groups.push({ label: item.group, items: [item] });
  }

  return (
    <Command
      className="ws-cmdk-root"
      data-slot="cmdk"
      label="全局快捷指令与跨群检索"
      shouldFilter={false}
      loop
    >
      <div className="cmd-palette-head">
        <IconSearch size={16} />
        <label htmlFor="cmd-palette-input" className="visually-hidden">
          全局快捷指令与微信原话检索
        </label>
        <Command.Input
          ref={inputRef}
          id="cmd-palette-input"
          className="cmd-palette-input"
          placeholder="搜联系人、跳 #频道、查记忆简报，或输入快捷指令…"
          value={query}
          onValueChange={onQueryChange}
        />
        <button
          type="button"
          className="btn btn-compact"
          aria-label="关闭指令盘"
          onClick={onClose}
        >
          <IconClose size={16} />
        </button>
      </div>

      <Command.List className="cmd-palette-body" aria-label="快捷结果列表">
        {searching && (
          <Command.Loading label="正在检索本机白名单原话">
            <p className="muted-copy cmd-palette-status">正在检索本机白名单原话…</p>
          </Command.Loading>
        )}
        <Command.Empty className="muted-copy cmd-palette-status">
          未找到匹配指令或记录，请尝试输入联系人简称、频道名或快捷指令。
        </Command.Empty>
        {groups.map((group) => (
          <Command.Group
            key={group.label}
            heading={group.label}
            className="ws-cmdk-group"
          >
            {group.items.map((item) => (
              <Command.Item
                key={item.id}
                value={`${item.id} ${item.title} ${item.subtitle} ${item.keywords ?? ""}`}
                className="cmd-palette-item ws-cmdk-item"
                onSelect={item.onRun}
              >
                <span className="cmd-palette-item-main">
                  <span className="cmd-palette-item-title">
                    {item.group === "#频道直达" && <IconHash size={16} />}
                    <span>{item.title}</span>
                  </span>
                  <span className="muted-copy cmd-palette-item-sub">{item.subtitle}</span>
                </span>
                {item.badge && (
                  <span className={`tag-badge ${item.warning ? "tag-warning" : ""}`}>
                    {item.badge}
                  </span>
                )}
              </Command.Item>
            ))}
          </Command.Group>
        ))}
      </Command.List>

      <div className="cmd-palette-foot">
        <span className="muted-copy">↑/↓ 选择 · ⏎ 执行 · Esc 返回原位（不丢失当前上下文）</span>
      </div>
    </Command>
  );
}
