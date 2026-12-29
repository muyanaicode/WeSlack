import {
  memo,
  useDeferredValue,
  useEffect,
  useMemo,
  useState,
  type ReactElement,
  type RefObject,
} from "react";
import { callBackendRpc } from "../lib/bridge";
import type { ActiveTab, ShellMode } from "../lib/formatters";
import { attachDialogEnhancements } from "../lib/modernWebEnhancements";
import { CommandMenu, type CommandMenuEntry } from "../ui/primitives/index";
import type {
  ChatSession,
  HybridSearchHit,
  HybridSearchResponse,
  MemoryProfile,
  VirtualChannel,
} from "../types";

export const CommandPaletteDialog = memo(function CommandPaletteDialog({
  dialogRef,
  open: controlledOpen,
  shellMode,
  channels,
  sessions = [],
  memoryProfiles,
  onToggleShellMode,
  onGenerateBrief,
  onPatrol,
  onOpenSettings,
  onOpenPairing,
  onNavigateTab,
  onSelectChannel,
  onSelectSession,
  onSelectMemory,
  onCopyQuote,
}: {
  dialogRef: RefObject<HTMLDialogElement | null>;
  open?: boolean;
  shellMode: ShellMode;
  channels: VirtualChannel[];
  sessions?: ChatSession[];
  memoryProfiles: MemoryProfile[];
  onToggleShellMode: () => void;
  onGenerateBrief: () => void;
  onPatrol: () => void;
  onOpenSettings: (scrollToProviders?: boolean) => void;
  onOpenPairing?: () => void;
  onNavigateTab: (tab: ActiveTab) => void;
  onSelectChannel: (channelId: string) => void;
  onSelectSession?: (sessionId: string) => void;
  onSelectMemory: (query: string) => void;
  onCopyQuote: (text: string) => void;
}): ReactElement {
  const [query, setQuery] = useState("");
  const deferredQuery = useDeferredValue(query);
  const [internalOpen, setInternalOpen] = useState(false);
  const open = controlledOpen ?? internalOpen;
  const [hits, setHits] = useState<HybridSearchHit[]>([]);
  const [searching, setSearching] = useState(false);

  useEffect(() => {
    const dialog = dialogRef.current;
    const cleanup = attachDialogEnhancements(dialog);
    if (!dialog) return cleanup;
    const observer = new MutationObserver(() => {
      setInternalOpen(dialog.open);
    });
    observer.observe(dialog, { attributes: true, attributeFilter: ["open"] });
    const onClose = () => {
      setInternalOpen(false);
      setQuery("");
      setHits([]);
    };
    dialog.addEventListener("close", onClose);
    return () => {
      observer.disconnect();
      dialog.removeEventListener("close", onClose);
      cleanup();
    };
  }, [dialogRef]);

  useEffect(() => {
    if (!open) return;
    const trimmed = query.trim();
    if (trimmed.length < 2) {
      setHits([]);
      setSearching(false);
      return;
    }
    setSearching(true);
    const timer = window.setTimeout(() => {
      void (async () => {
        const res = await callBackendRpc<HybridSearchResponse>("hybrid_search", {
          query: trimmed,
          top_k: 5,
        });
        setSearching(false);
        if (res.ok) setHits(res.data.hits);
      })();
    }, 180);
    return () => window.clearTimeout(timer);
  }, [open, query]);

  const closePalette = () => dialogRef.current?.close();

  const entries = useMemo<CommandMenuEntry[]>(() => {
    if (!open) return [];
    const q = deferredQuery.trim().toLowerCase();
    const out: CommandMenuEntry[] = [];

    const quickCommands: CommandMenuEntry[] = [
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
        subtitle: "汇总优先承诺、待拍板事项与前后说法差异（跳过家人私密）",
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
        title: "立即检查微信新消息与提醒",
        subtitle: "查看已选微信聊天的最新动静并刷新待拍板流",
        badge: "巡检",
        onRun: () => {
          closePalette();
          onPatrol();
        },
      },
      ...(onOpenPairing
        ? [
            {
              id: "cmd-pairing-otp",
              group: "快捷指令",
              title: "输入 6 位设备配对码",
              subtitle: "本地核验手机伴侣或外设配对口令",
              badge: "配对",
              onRun: () => {
                closePalette();
                onOpenPairing();
              },
            },
          ]
        : []),
      {
        id: "cmd-settings-model",
        group: "快捷指令",
        title: "切换 AI 助手与企业微信/钉钉/飞书同步",
        subtitle: "DeepSeek / 通义千问 / Kimi / 豆包 / 本机离线预设",
        badge: "设置",
        onRun: () => {
          closePalette();
          onOpenSettings(true);
        },
      },
      {
        id: "cmd-tab-channels",
        group: "快捷指令",
        title: "前往微信对话与行动待办",
        subtitle: "快捷键 ⌘2",
        badge: "对话",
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

    const matchedContacts = sessions
      .filter((sess) => sess.whitelisted && !sess.blacklisted && sess.circle !== "family_inner")
      .filter((sess) => {
        if (!q) return false;
        return `${sess.title} ${sess.last_message_preview}`.toLowerCase().includes(q);
      })
      .slice(0, 4);
    for (const sess of matchedContacts) {
      out.push({
        id: `sess-${sess.session_id}`,
        group: "微信联系人与会话",
        title: sess.title,
        subtitle: sess.last_message_preview || `共 ${sess.message_count} 条记录`,
        badge: sess.is_group ? "群聊" : "联系人",
        onRun: () => {
          closePalette();
          if (onSelectSession) onSelectSession(sess.session_id);
          else onNavigateTab("channels");
        },
      });
    }

    const matchedChannels = channels
      .filter((ch) => {
        if (!q) return true;
        return `${ch.display_name} ${ch.primary_domain ?? ""} ${ch.anchors
          .map((a) => a.anchor_value)
          .join(" ")}`
          .toLowerCase()
          .includes(q);
      })
      .slice(0, 5);
    for (const ch of matchedChannels) {
      out.push({
        id: `ch-${ch.channel_id}`,
        group: "#频道直达",
        title: `#${ch.display_name}`,
        subtitle: ch.primary_domain
          ? `${ch.primary_domain} · ${ch.span_count} 段对话`
          : `${ch.span_count} 段对话`,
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
        return `${m.title} ${m.subtitle} ${m.summary} ${m.manual_notes}`
          .toLowerCase()
          .includes(q);
      })
      .slice(0, 4);
    for (const mem of matchedMemories) {
      const hasConflict = (mem.conflict_alerts?.length ?? 0) > 0;
      out.push({
        id: `mem-${mem.memory_id}`,
        group: "人物与事项记忆",
        title: mem.title,
        subtitle: hasConflict
          ? (mem.conflict_alerts?.[0] ?? mem.summary)
          : mem.summary || mem.subtitle || "已沉淀长期记忆",
        badge: hasConflict ? "说法有出入" : mem.kind === "person" ? "人物" : "事项",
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
    open,
    deferredQuery,
    shellMode,
    channels,
    sessions,
    memoryProfiles,
    hits,
    onToggleShellMode,
    onGenerateBrief,
    onPatrol,
    onOpenSettings,
    onOpenPairing,
    onNavigateTab,
    onSelectChannel,
    onSelectSession,
    onSelectMemory,
    onCopyQuote,
  ]);

  return (
    <dialog
      ref={dialogRef}
      className="modal-sheet cmd-palette-sheet"
      closedby="any"
      aria-label="全局快捷查找与指令"
      data-testid="command-palette-dialog"
    >
      <h2 className="visually-hidden">全局快捷查找与指令</h2>
      {open && (
        <CommandMenu
          open={open}
          query={query}
          onQueryChange={setQuery}
          entries={entries}
          searching={searching}
          onClose={closePalette}
        />
      )}
    </dialog>
  );
});
