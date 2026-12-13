import {
  useEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type ReactElement,
  type RefObject,
} from "react";
import { IconClose, IconHash, IconSearch } from "../components/Icons";
import { callBackendRpc } from "../lib/bridge";
import type { ActiveTab, ShellMode } from "../lib/formatters";
import { attachDialogEnhancements } from "../lib/modernWebEnhancements";
import type { HybridSearchHit, HybridSearchResponse, MemoryProfile, VirtualChannel } from "../types";

interface PaletteEntry {
  id: string;
  group: string;
  title: string;
  subtitle: string;
  badge?: string;
  warning?: boolean;
  onRun: () => void;
}

export function CommandPaletteDialog({
  dialogRef,
  shellMode,
  channels,
  memoryProfiles,
  onToggleShellMode,
  onGenerateBrief,
  onPatrol,
  onOpenSettings,
  onNavigateTab,
  onSelectChannel,
  onSelectMemory,
  onCopyQuote,
}: {
  dialogRef: RefObject<HTMLDialogElement | null>;
  shellMode: ShellMode;
  channels: VirtualChannel[];
  memoryProfiles: MemoryProfile[];
  onToggleShellMode: () => void;
  onGenerateBrief: () => void;
  onPatrol: () => void;
  onOpenSettings: (scrollToProviders?: boolean) => void;
  onNavigateTab: (tab: ActiveTab) => void;
  onSelectChannel: (channelId: string) => void;
  onSelectMemory: (query: string) => void;
  onCopyQuote: (text: string) => void;
}): ReactElement {
  const [query, setQuery] = useState("");
  const [selectedIdx, setSelectedIdx] = useState(0);
  const [hits, setHits] = useState<HybridSearchHit[]>([]);
  const [searching, setSearching] = useState(false);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const timerRef = useRef<number | undefined>(undefined);

  useEffect(() => {
    const dialog = dialogRef.current;
    const cleanup = attachDialogEnhancements(dialog);
    if (!dialog) return cleanup;
    const onClose = () => {
      setQuery("");
      setSelectedIdx(0);
      setHits([]);
    };
    dialog.addEventListener("close", onClose);
    return () => {
      dialog.removeEventListener("close", onClose);
      cleanup();
    };
  }, [dialogRef]);

  useEffect(() => {
    const trimmed = query.trim();
    window.clearTimeout(timerRef.current);
    if (trimmed.length < 2) {
      setHits([]);
      setSearching(false);
      return;
    }
    setSearching(true);
    timerRef.current = window.setTimeout(() => {
      void (async () => {
        const res = await callBackendRpc<HybridSearchResponse>("hybrid_search", {
          query: trimmed,
          top_k: 5,
        });
        setSearching(false);
        if (res.ok) {
          setHits(res.data.hits);
        }
      })();
    }, 180);
    return () => window.clearTimeout(timerRef.current);
  }, [query]);

  const closePalette = () => {
    dialogRef.current?.close();
  };

  const entries = useMemo<PaletteEntry[]>(() => {
    const q = query.trim().toLowerCase();
    const out: PaletteEntry[] = [];

    const quickCommands: PaletteEntry[] = [
      {
        id: "cmd-shell-mode",
        group: "快捷指令",
        title: shellMode === "sidecar" ? "切换到宽屏深度工作台" : "切换到微信贴边极简模式",
        subtitle: "快捷键 ⌘\\",
        badge: shellMode === "sidecar" ? "工作台" : "贴边",
        onRun: () => {
          closePalette();
          onToggleShellMode();
        },
      },
      {
        id: "cmd-brief",
        group: "快捷指令",
        title: "生成今日分身简报",
        subtitle: "汇总优先承诺、待拍板任务与口径冲突（自动跳过家人私密）",
        badge: "简报",
        onRun: () => {
          closePalette();
          onNavigateTab("agent");
          onGenerateBrief();
        },
      },
      {
        id: "cmd-patrol",
        group: "快捷指令",
        title: "立即巡检微信新消息与提醒",
        subtitle: "增量拉取已授权白名单会话并更新待拍板流",
        badge: "巡检",
        onRun: () => {
          closePalette();
          onPatrol();
        },
      },
      {
        id: "cmd-settings-model",
        group: "快捷指令",
        title: "切换推理模型与企微/钉钉/飞书连接器",
        subtitle: "DeepSeek / 通义千问 / Kimi / 豆包 / 本机离线一键预设",
        badge: "设置",
        onRun: () => {
          closePalette();
          onOpenSettings(true);
        },
      },
      {
        id: "cmd-tab-channels",
        group: "快捷指令",
        title: "前往 #频道 跨群脉络与待办",
        subtitle: "快捷键 ⌘2",
        badge: "#频道",
        onRun: () => {
          closePalette();
          onNavigateTab("channels");
        },
      },
    ];

    for (const cmd of quickCommands) {
      if (!q || `${cmd.title} ${cmd.subtitle} ${cmd.badge ?? ""}`.toLowerCase().includes(q)) {
        out.push(cmd);
      }
    }

    const matchedChannels = channels
      .filter((ch) => {
        if (!q) return true;
        return `${ch.display_name} ${ch.primary_domain ?? ""} ${ch.anchors.map((a) => a.anchor_value).join(" ")}`
          .toLowerCase()
          .includes(q);
      })
      .slice(0, 5);
    for (const ch of matchedChannels) {
      out.push({
        id: `ch-${ch.channel_id}`,
        group: "#频道直达",
        title: `#${ch.display_name}`,
        subtitle: ch.primary_domain ? `${ch.primary_domain} · ${ch.span_count} 段对话` : `${ch.span_count} 段对话`,
        badge: "频道",
        onRun: () => {
          closePalette();
          onSelectChannel(ch.channel_id);
        },
      });
    }

    const matchedMemories = memoryProfiles
      .filter((m) => {
        if (!q) return true;
        return `${m.title} ${m.subtitle} ${m.summary} ${m.manual_notes}`.toLowerCase().includes(q);
      })
      .slice(0, 4);
    for (const mem of matchedMemories) {
      const hasConflict = (mem.conflict_alerts?.length ?? 0) > 0;
      out.push({
        id: `mem-${mem.memory_id}`,
        group: "人物与事项记忆",
        title: mem.title,
        subtitle: hasConflict
          ? mem.conflict_alerts?.[0] ?? mem.summary
          : mem.summary || mem.subtitle || "已沉淀长期记忆",
        badge: hasConflict ? "口径冲突" : mem.kind === "person" ? "人物" : "事项",
        warning: hasConflict,
        onRun: () => {
          closePalette();
          onSelectMemory(mem.title);
        },
      });
    }

    for (const hit of hits) {
      out.push({
        id: `hit-${hit.message.message_id}`,
        group: "微信原话命中（按回车复制）",
        title: `${hit.message.sender_name} · ${hit.message.session_title}`,
        subtitle: hit.matched_snippet,
        badge: "复制原话",
        onRun: () => {
          closePalette();
          onCopyQuote(hit.message.display_text);
        },
      });
    }

    return out;
  }, [
    query,
    shellMode,
    channels,
    memoryProfiles,
    hits,
    onToggleShellMode,
    onGenerateBrief,
    onPatrol,
    onOpenSettings,
    onNavigateTab,
    onSelectChannel,
    onSelectMemory,
    onCopyQuote,
  ]);

  const safeIdx = entries.length > 0 ? Math.min(selectedIdx, entries.length - 1) : 0;

  const handleKeyDown = (ev: KeyboardEvent<HTMLInputElement>) => {
    if (ev.key === "ArrowDown") {
      ev.preventDefault();
      if (entries.length > 0) setSelectedIdx((prev) => (prev + 1) % entries.length);
    } else if (ev.key === "ArrowUp") {
      ev.preventDefault();
      if (entries.length > 0) setSelectedIdx((prev) => (prev - 1 + entries.length) % entries.length);
    } else if (ev.key === "Enter") {
      ev.preventDefault();
      entries[safeIdx]?.onRun();
    }
  };

  return (
    <dialog
      ref={dialogRef}
      className="modal-sheet cmd-palette-sheet"
      closedby="any"
      aria-label="全局快捷指令与跨群检索"
      data-testid="command-palette-dialog"
    >
      <div className="cmd-palette-head">
        <IconSearch size={16} />
        <label htmlFor="cmd-palette-input" className="visually-hidden">
          全局快捷指令与微信原话检索
        </label>
        <input
          ref={inputRef}
          id="cmd-palette-input"
          type="search"
          className="cmd-palette-input"
          placeholder="搜微信原话、跳 #频道、查人物记忆，或输入快捷指令…"
          value={query}
          onChange={(e) => {
            setQuery(e.target.value);
            setSelectedIdx(0);
          }}
          onKeyDown={handleKeyDown}
          {...({ autofocus: "" } as Record<string, string>)}
        />
        <button
          type="button"
          className="btn btn-compact"
          aria-label="关闭指令盘"
          onClick={closePalette}
        >
          <IconClose size={16} />
        </button>
      </div>

      <div className="cmd-palette-body" role="listbox" aria-label="快捷结果列表">
        {searching && <p className="muted-copy cmd-palette-status">正在检索本机白名单原话…</p>}
        {entries.length === 0 ? (
          <p className="muted-copy cmd-palette-status">
            未找到匹配指令或记录，请尝试输入客户简称、产品关键词或切换模式。
          </p>
        ) : (
          entries.map((item, idx) => {
            const showGroup = idx === 0 || entries[idx - 1].group !== item.group;
            return (
              <div key={item.id}>
                {showGroup && <div className="cmd-palette-group">{item.group}</div>}
                <button
                  type="button"
                  role="option"
                  aria-selected={idx === safeIdx}
                  className={`cmd-palette-item ${idx === safeIdx ? "is-selected" : ""}`}
                  onMouseEnter={() => setSelectedIdx(idx)}
                  onClick={item.onRun}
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
                </button>
              </div>
            );
          })
        )}
      </div>

      <div className="cmd-palette-foot">
        <span className="muted-copy">↑/↓ 选择 · ⏎ 执行 · Esc 返回原位（不丢失当前上下文）</span>
      </div>
    </dialog>
  );
}
