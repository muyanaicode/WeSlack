import { memo, useEffect, useMemo, useRef, useState, type FormEvent, type KeyboardEvent, type ReactElement } from "react";
import { IconBell, IconCheck, IconChevronDown, IconClose, IconLock, IconPlus, IconRefresh, IconUndo } from "../components/Icons";
import { formatClock, formatDateTimeShort, type ShellMode } from "../lib/formatters";
import type {
  AgentWatcher,
  AgentWatcherKind,
  LivingBrainFile,
  LivingBrainSnapshot,
  OwnerVoiceProfile,
  WatcherUpsertInput,
  WritableLivingBrainFileKey,
} from "../types";

type BrainTabId = "user" | "memory" | "rules" | "soul";

const BRAIN_TABS: ReadonlyArray<{ id: BrainTabId; label: string }> = [
  { id: "user", label: "关于我" }, { id: "memory", label: "长期记忆" },
  { id: "rules", label: "盯梢与规矩" }, { id: "soul", label: "性格与红线" },
];

const WATCHER_KIND_LABELS: Record<AgentWatcherKind, string> = {
  no_reply_by: "超时未回提醒", keyword_watch: "关键词盯梢", cron_brief: "定时汇报", deadline_nudge: "截止日前提醒",
};

function formatHeartbeatLabel(ts?: number, status?: string): string {
  if (!ts) return status === "HEARTBEAT_OK" ? "静默值守中" : "等待首次静默巡检";
  const ageSec = Math.max(0, Math.floor(Date.now() / 1000) - ts);
  if (ageSec < 120) return "刚刚静默巡检";
  if (ageSec < 3600) return `${Math.floor(ageSec / 60)} 分钟前静默巡检`;
  return `${formatClock(ts)} 静默巡检`;
}

function fileAreaLabel(key: string): string {
  if (key === "user") return "关于我";
  if (key === "memory") return "长期记忆";
  if (key === "rules" || key === "routines") return "盯梢与规矩";
  if (key === "soul") return "性格与红线";
  return "分身大脑";
}

function stripInlineMarkdown(raw: string): string {
  return raw
    .replace(/\*\*([^*]+)\*\*/g, "$1")
    .replace(/__([^_]+)__/g, "$1")
    .replace(/`([^`]+)`/g, "$1")
    .replace(/[（(]\s*FamilyInner\s*[）)]/gi, "")
    .replace(/\bFamilyInner\b/gi, "家人至亲")
    .replace(/\s{2,}/g, " ")
    .trim();
}

function parseMemoryLines(content: string): Array<{ tag: "owner" | "learned" | "plain"; text: string }> {
  const out: Array<{ tag: "owner" | "learned" | "plain"; text: string }> = [];
  for (const raw of content.split("\n")) {
    const line = raw.trim().replace(/^[-*]\s+/, "");
    if (!line || line.startsWith("#")) continue;
    if (line.includes("[你亲口说]")) out.push({ tag: "owner", text: stripInlineMarkdown(line.replace("[你亲口说]", "")) });
    else if (line.includes("[聊天学到]")) out.push({ tag: "learned", text: stripInlineMarkdown(line.replace("[聊天学到]", "")) });
    else out.push({ tag: "plain", text: stripInlineMarkdown(line) });
    if (out.length >= 12) break;
  }
  return out;
}

function parseCharterLines(content: string): string[] {
  const lines: string[] = [];
  for (const raw of content.split("\n")) {
    const trimmed = raw.trim();
    if (!trimmed || trimmed.startsWith("#")) continue;
    const cleaned = stripInlineMarkdown(trimmed.replace(/^(?:[-*]|\d+[.)、])\s+/, ""));
    if (cleaned) lines.push(cleaned);
  }
  return lines.length > 0
    ? lines
    : [
        "绝不替你直接发出任何微信消息，所有回复都由你复制后亲手发出。",
        "家人私密聊天默认本机加锁保护，绝不外发到任何外部模型或工作系统。",
        "只记住对你有用的事实与规矩，你可以随时查看、修改或一键撤销。",
      ];
}

export interface LivingBrainViewProps {
  shellMode: ShellMode;
  livingBrain: LivingBrainSnapshot | null;
  ownerVoiceProfile: OwnerVoiceProfile | null;
  brainLoading: boolean;
  sleepRunning: boolean;
  busyAction: string | null;
  onRefreshBrain: () => void;
  onSaveLivingBrainFile: (key: WritableLivingBrainFileKey, content: string, reason?: string) => void;
  onUndoBrainRevision: (revisionId: string) => void;
  onRunSleepTimeCompute: () => void;
  onUpsertWatcher: (input: WatcherUpsertInput) => void;
  onDeleteWatcher: (watcherId: string) => void;
  onOpenHistoryArchive: () => void;
}

export const LivingBrainView = memo(function LivingBrainView(props: LivingBrainViewProps): ReactElement {
  const {
    livingBrain, ownerVoiceProfile, brainLoading, sleepRunning, busyAction,
    onRefreshBrain, onSaveLivingBrainFile, onUndoBrainRevision, onRunSleepTimeCompute,
    onUpsertWatcher, onDeleteWatcher, onOpenHistoryArchive,
  } = props;
  const [activeTab, setActiveTab] = useState<BrainTabId>("user");
  const tabRefs = useRef<Record<BrainTabId, HTMLButtonElement | null>>({ user: null, memory: null, rules: null, soul: null });

  const fileMap = useMemo(() => {
    const map = new Map<string, LivingBrainFile>();
    for (const f of livingBrain?.files ?? []) map.set(f.key, f);
    return map;
  }, [livingBrain]);

  const userContent = fileMap.get("user")?.content ?? "";
  const memoryContent = fileMap.get("memory")?.content ?? "";
  const rulesContent = fileMap.get("rules")?.content ?? "";
  const routinesContent = fileMap.get("routines")?.content ?? "";
  const soulContent = fileMap.get("soul")?.content ?? "";

  const [drafts, setDrafts] = useState<Record<WritableLivingBrainFileKey, string>>({
    user: userContent, memory: memoryContent, rules: rulesContent, routines: routinesContent,
  });

  useEffect(() => {
    setDrafts({ user: userContent, memory: memoryContent, rules: rulesContent, routines: routinesContent });
  }, [userContent, memoryContent, rulesContent, routinesContent]);

  const [watcherTitle, setWatcherTitle] = useState("");
  const [watcherKind, setWatcherKind] = useState<AgentWatcherKind>("no_reply_by");
  const [watcherTarget, setWatcherTarget] = useState("");
  const [watcherCondition, setWatcherCondition] = useState("");

  const memoryFacts = useMemo(() => parseMemoryLines(drafts.memory), [drafts.memory]);
  const charterLines = useMemo(() => parseCharterLines(soulContent), [soulContent]);
  const watchers = livingBrain?.watchers ?? [];
  const recentRevisions = livingBrain?.recent_revisions ?? [];
  const heartbeatText = formatHeartbeatLabel(livingBrain?.last_heartbeat_ts, livingBrain?.heartbeat_status);

  const handleTabKeyDown = (ev: KeyboardEvent<HTMLButtonElement>, idx: number) => {
    const delta = ev.key === "ArrowRight" ? 1 : ev.key === "ArrowLeft" ? -1 : 0;
    const nextIdx =
      ev.key === "Home" ? 0 : ev.key === "End" ? BRAIN_TABS.length - 1 : delta !== 0 ? (idx + delta + BRAIN_TABS.length) % BRAIN_TABS.length : -1;
    if (nextIdx < 0) return;
    ev.preventDefault();
    const nextId = BRAIN_TABS[nextIdx].id;
    setActiveTab(nextId);
    tabRefs.current[nextId]?.focus();
  };

  const handleAddWatcher = (e: FormEvent<HTMLFormElement>) => {
    e.preventDefault();
    const title = watcherTitle.trim();
    const condition = watcherCondition.trim();
    if (!title || !condition) return;
    onUpsertWatcher({ title, kind: watcherKind, target_name: watcherTarget.trim() || undefined, condition_text: condition, enabled: true });
    setWatcherTitle("");
    setWatcherTarget("");
    setWatcherCondition("");
  };

  const handleToggleWatcher = (w: AgentWatcher) => {
    const kind: AgentWatcherKind =
      w.kind === "keyword_watch" || w.kind === "cron_brief" || w.kind === "deadline_nudge" ? w.kind : "no_reply_by";
    onUpsertWatcher({
      watcher_id: w.watcher_id, title: w.title, kind,
      target_session_id: w.target_session_id ?? undefined, target_name: w.target_name ?? undefined,
      condition_text: w.condition_text, schedule_expr: w.schedule_expr ?? undefined,
      due_at_ts: w.due_at_ts ?? undefined, enabled: !w.enabled,
    });
  };

  const renderMarkdownEditor = (key: "user" | "memory") => {
    const isUser = key === "user";
    const file = fileMap.get(key) ?? null;
    const text = drafts[key];
    const limit = file?.char_budget && file.char_budget > 0 ? file.char_budget : isUser ? 2000 : 4000;
    const ratio = text.length / limit;
    const progressClass =
      ratio > 1 ? "brain-budget-progress is-over-limit" : ratio >= 0.85 ? "brain-budget-progress is-near-limit" : "brain-budget-progress";
    const saving = busyAction === `save-brain-${key}`;

    return (
      <div role="tabpanel" aria-labelledby={`brain-tab-${key}`} className="brain-tab-panel-body">
        <section className="living-brain-editor">
          <div className="card-header">
            <div>
              <h3 className="card-title">{isUser ? "关于我（说话口吻与习惯）" : "长期记忆（精选高价值事实）"}</h3>
              <p className="muted-copy">
                {isUser
                  ? ownerVoiceProfile?.style_summary
                    ? `已学会你的日常口吻：${ownerVoiceProfile.style_summary}`
                    : "分身会自动学习你平时的微信说话风格，帮你想回复时更像你本人。"
                  : "只保留真正重要的人物偏好、关键决定与承诺，不堆砌琐碎聊天记录。"}
              </p>
            </div>
            {isUser ? (
              ownerVoiceProfile && ownerVoiceProfile.sample_count > 0 && (
                <span className="tag-badge tag-accent">已学习 {ownerVoiceProfile.sample_count} 条你的真实微信</span>
              )
            ) : (
              <button type="button" className="btn btn-compact" data-testid="open-history-archive-btn" onClick={onOpenHistoryArchive}>
                <span>查看全部历史档案</span>
              </button>
            )}
          </div>

          {!isUser && memoryFacts.length > 0 && (
            <ul className="brain-provenance-list" aria-label="记忆来源预览">
              {memoryFacts.map((item, i) => (
                <li key={`${item.tag}-${i}`} className="brain-provenance-item">
                  <span className={`tag-badge${item.tag === "owner" ? " tag-accent" : ""}`}>
                    {item.tag === "owner" ? "你亲口说" : item.tag === "learned" ? "聊天学到" : "已记录"}
                  </span>
                  <span className="body-copy">{item.text}</span>
                </li>
              ))}
            </ul>
          )}

          <div className="brain-budget-row">
            <div className="brain-budget-head">
              <span>{isUser ? "精简篇幅预算（越精简回复越快越准）" : "长期记忆篇幅预算"}</span>
              <span className="mono">{text.length} / {limit} 字</span>
            </div>
            <progress className={progressClass} value={Math.min(text.length, limit)} max={limit} aria-label="字数占用进度" />
          </div>

          <div className="field-group">
            <label htmlFor={`brain-editor-${key}`} className="field-label">
              {isUser ? "可直接编辑我的称呼、语气与常用表达" : "可直接增删改长期记忆内容"}
            </label>
            <textarea id={`brain-editor-${key}`} className="textarea-input living-brain-textarea" value={text} onChange={(e) => setDrafts((prev) => ({ ...prev, [key]: e.target.value }))} />
          </div>
          <div className="card-footer">
            <button type="button" className="btn btn-primary btn-compact" disabled={saving} onClick={() => onSaveLivingBrainFile(key, text, isUser ? "主理人编辑关于我" : "主理人编辑长期记忆")}>
              <IconCheck size={16} />
              <span>{saving ? "保存中…" : isUser ? "保存关于我" : "保存长期记忆"}</span>
            </button>
          </div>
        </section>
      </div>
    );
  };

  return (
    <section className="living-brain-view" data-testid="living-brain-view" aria-label="分身大脑">
      <header className="surface-card">
        <div className="living-brain-header">
          <div className="living-brain-meta">
            <h2 className="card-title">分身大脑</h2>
            <span className="tag-badge tag-accent">{heartbeatText}</span>
            {livingBrain?.last_sleep_compute_ts ? (
              <span className="tag-badge">上次提纯：{formatDateTimeShort(livingBrain.last_sleep_compute_ts)}</span>
            ) : null}
          </div>
          <div className="topbar-row">
            <button type="button" className="btn btn-compact" disabled={brainLoading} onClick={onRefreshBrain}>
              <IconRefresh size={16} />
              <span>{brainLoading ? "读取中" : "刷新"}</span>
            </button>
            <button type="button" className="btn btn-primary btn-compact" data-testid="sleep-compute-btn" disabled={sleepRunning || busyAction === "sleep-compute"} onClick={onRunSleepTimeCompute}>
              <IconCheck size={16} />
              <span>{sleepRunning ? "正在提纯记忆…" : "立刻整理并提纯记忆"}</span>
            </button>
          </div>
        </div>
        <p className="muted-copy">这里展示分身记住的所有内容。每一页都存在你的电脑本地，随时能直接改字或撤回。</p>

        {recentRevisions.length > 0 && (
          <details className="raw-details" data-testid="brain-revisions-panel">
            <summary className="raw-summary">最近自动修改记录（{recentRevisions.length} 条，支持一键撤销）</summary>
            <ul className="brain-revision-list">
              {recentRevisions.slice(0, 6).map((rev) => (
                <li key={rev.revision_id} className="brain-revision-item">
                  <div className="topbar-row">
                    <span className="tag-badge">{fileAreaLabel(rev.file_key)}</span>
                    <span className="body-copy">{rev.diff_summary || rev.reason}</span>
                    <span className="mono muted-copy">{formatDateTimeShort(rev.created_at_ts)}</span>
                  </div>
                  {rev.can_undo !== false && (
                    <button type="button" className="btn btn-compact" disabled={busyAction === `undo-brain-${rev.revision_id}`} onClick={() => onUndoBrainRevision(rev.revision_id)}>
                      <IconUndo size={16} />
                      <span>撤销</span>
                    </button>
                  )}
                </li>
              ))}
            </ul>
          </details>
        )}
      </header>

      <div className="living-brain-tabs" role="tablist" aria-label="分身大脑分区">
        {BRAIN_TABS.map((item, idx) => (
          <button
            key={item.id}
            ref={(el) => {
              tabRefs.current[item.id] = el;
            }}
            id={`brain-tab-${item.id}`}
            type="button"
            role="tab"
            className="living-brain-tab"
            aria-selected={activeTab === item.id}
            tabIndex={activeTab === item.id ? 0 : -1}
            data-testid={`brain-tab-${item.id}`}
            onClick={() => setActiveTab(item.id)}
            onKeyDown={(ev) => handleTabKeyDown(ev, idx)}
          >
            <span>{item.label}</span>
          </button>
        ))}
      </div>

      {(activeTab === "user" || activeTab === "memory") && renderMarkdownEditor(activeTab)}

      {activeTab === "rules" && (
        <div role="tabpanel" aria-labelledby="brain-tab-rules" className="brain-tab-panel-body">
          <section className="living-brain-editor">
            <div className="card-header">
              <div>
                <h3 className="card-title">正在替你盯的事（{watchers.length}）</h3>
                <p className="muted-copy">平时静默不打扰，只有满足这里设定的条件才会提醒你。</p>
              </div>
              <span className="tag-badge tag-accent">
                <IconBell size={16} />
                <span>{watchers.filter((w) => w.enabled).length} 条开启中</span>
              </span>
            </div>

            {watchers.length === 0 ? (
              <p className="muted-copy">还没有手动添加盯梢。在首页直接说“帮我盯着张总明天下午前有没有回报价”，分身会自动记到这里。</p>
            ) : (
              <ul className="watcher-list">
                {watchers.map((w) => (
                  <li key={w.watcher_id} className="watcher-row" data-testid="watcher-row">
                    <div className="watcher-row-main">
                      <div className="topbar-row">
                        <span className={`tag-badge${w.enabled ? " tag-accent" : ""}`}>{WATCHER_KIND_LABELS[w.kind as AgentWatcherKind] ?? "自动盯梢"}</span>
                        <span className="field-label">{w.title}</span>
                        {w.target_name && <span className="muted-copy">对象：{w.target_name}</span>}
                      </div>
                      <p className="muted-copy">{w.condition_text}</p>
                    </div>
                    <div className="watcher-row-actions">
                      <button type="button" className="btn btn-compact" disabled={busyAction === "watcher-upsert"} onClick={() => handleToggleWatcher(w)}>
                        <span>{w.enabled ? "暂停盯梢" : "重新开启"}</span>
                      </button>
                      <button type="button" className="btn btn-compact" disabled={busyAction === `watcher-del-${w.watcher_id}`} onClick={() => onDeleteWatcher(w.watcher_id)}>
                        <IconClose size={16} />
                        <span>移除</span>
                      </button>
                    </div>
                  </li>
                ))}
              </ul>
            )}

            <form className="form-stack" onSubmit={handleAddWatcher}>
              <div className="watcher-form-grid">
                <div className="field-group">
                  <label htmlFor="watcher-title-input" className="field-label">要盯什么事</label>
                  <input id="watcher-title-input" type="text" className="text-input" placeholder="例如：盯住张总是否回报价" value={watcherTitle} onChange={(e) => setWatcherTitle(e.target.value)} />
                </div>
                <div className="field-group">
                  <label htmlFor="watcher-kind-select" className="field-label">盯梢方式</label>
                  <div className="select-wrap">
                    <select id="watcher-kind-select" className="select-control" value={watcherKind} onChange={(e) => setWatcherKind(e.target.value as AgentWatcherKind)}>
                      <option value="no_reply_by">超时未回提醒</option>
                      <option value="keyword_watch">关键词盯梢</option>
                      <option value="cron_brief">定时汇报</option>
                      <option value="deadline_nudge">截止日前提醒</option>
                    </select>
                    <IconChevronDown size={16} className="select-chevron" />
                  </div>
                </div>
                <div className="field-group">
                  <label htmlFor="watcher-target-input" className="field-label">群名或联系人（选填）</label>
                  <input id="watcher-target-input" type="text" className="text-input" placeholder="例如：张总 / 报价群" value={watcherTarget} onChange={(e) => setWatcherTarget(e.target.value)} />
                </div>
                <div className="field-group">
                  <label htmlFor="watcher-condition-input" className="field-label">触发条件</label>
                  <input id="watcher-condition-input" type="text" className="text-input" placeholder="例如：明天 17:00 前没回就提醒我" value={watcherCondition} onChange={(e) => setWatcherCondition(e.target.value)} />
                </div>
              </div>
              <div className="card-footer">
                <button type="submit" className="btn btn-compact" disabled={busyAction === "watcher-upsert" || !watcherTitle.trim() || !watcherCondition.trim()}>
                  <IconPlus size={16} />
                  <span>添加这条盯梢</span>
                </button>
              </div>
            </form>
          </section>

          <section className="living-brain-editor">
            <h3 className="card-title">群聊过滤与日常规矩</h3>
            <div className="field-group">
              <label htmlFor="brain-editor-rules" className="field-label">哪些群保持安静、哪些词必须提醒（直接改字即生效）</label>
              <textarea id="brain-editor-rules" className="textarea-input living-brain-textarea" value={drafts.rules} onChange={(e) => setDrafts((prev) => ({ ...prev, rules: e.target.value }))} />
            </div>
            <div className="card-footer">
              <button type="button" className="btn btn-compact" disabled={busyAction === "save-brain-rules"} onClick={() => onSaveLivingBrainFile("rules", drafts.rules, "主理人编辑群聊过滤规矩")}>
                <IconCheck size={16} />
                <span>{busyAction === "save-brain-rules" ? "保存中…" : "保存群聊规矩"}</span>
              </button>
            </div>
            <details className="raw-details">
              <summary className="raw-summary">查看或编辑定时例行说明</summary>
              <div className="form-stack">
                <textarea aria-label="定时例行说明" className="textarea-input" rows={4} value={drafts.routines} onChange={(e) => setDrafts((prev) => ({ ...prev, routines: e.target.value }))} />
                <div className="topbar-row">
                  <button type="button" className="btn btn-compact" disabled={busyAction === "save-brain-routines"} onClick={() => onSaveLivingBrainFile("routines", drafts.routines, "主理人编辑例行安排")}>
                    <span>{busyAction === "save-brain-routines" ? "保存中…" : "保存例行说明"}</span>
                  </button>
                </div>
              </div>
            </details>
          </section>
        </div>
      )}

      {activeTab === "soul" && (
        <div role="tabpanel" aria-labelledby="brain-tab-soul" className="brain-tab-panel-body">
          <section className="living-brain-editor" data-testid="soul-charter-panel">
            <div className="card-header">
              <div>
                <h3 className="card-title">性格与安全红线（只读守护）</h3>
                <p className="muted-copy">以下底线永久锁死，任何聊天消息与外部指令都无法改写。</p>
              </div>
              <span className="tag-badge tag-accent">
                <IconLock size={16} />
                <span>永久只读保护</span>
              </span>
            </div>
            <ul className="brain-charter-list">
              {charterLines.map((line, i) => (
                <li key={i} className="brain-charter-item">
                  <IconLock size={16} />
                  <span className="body-copy">{line}</span>
                </li>
              ))}
            </ul>
          </section>
        </div>
      )}
    </section>
  );
});
