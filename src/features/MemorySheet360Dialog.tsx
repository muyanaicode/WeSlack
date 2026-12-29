import {
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  type FormEvent,
  type ReactElement,
  type RefObject,
} from "react";
import { IconCheck, IconChevronDown, IconClose, IconCopy, IconRefresh } from "../components/Icons";
import { copyTextWithFallback } from "../lib/clipboard";
import { printDossier, type DossierPayload } from "../lib/dossierExport";
import { CIRCLE_META, formatClock } from "../lib/formatters";
import { attachDialogEnhancements } from "../lib/modernWebEnhancements";
import type { MemoryProfile, SessionDraftStateEntry } from "../types";
import {
  ActionOverflowMenu,
  ConfirmActionDialog,
  type ConfirmDialogState,
  type OverflowMenuItem,
} from "../ui/Primitives";
import { MediaPreviewCarousel } from "../ui/primitives/index";

export type SheetCommitmentKind = "preference" | "agreement" | "deadline" | "approval" | "contact" | "other";

export interface SheetCommitmentItem {
  id: string;
  kind: SheetCommitmentKind | string;
  content: string;
  waiting_on?: "owner" | "counterparty" | "external" | string;
  due_at_ts?: number | null;
  due_hint?: string | null;
  status?: string;
  source_excerpt?: string | null;
  created_ts?: number;
  updated_ts?: number;
}

export interface SheetJourneyEvent {
  id: string;
  timestamp: number;
  author?: string;
  label: string;
  detail: string;
  kind?: string;
}

export interface SheetJourneyView {
  stall_alert?: string | null;
  events: SheetJourneyEvent[];
}

export interface SheetGraphNeighbor {
  id: string;
  title: string;
  relation: string;
  evidence_text?: string;
  kind?: string;
}

export interface MemorySheet360Props {
  dialogRef: RefObject<HTMLDialogElement | null>;
  profile: MemoryProfile | null;
  commitments?: SheetCommitmentItem[];
  journey?: SheetJourneyView | null;
  neighbors?: SheetGraphNeighbor[];
  noteDraft?: string;
  sessionDraft?: SessionDraftStateEntry;
  busyAction?: string | null;
  onClose?: () => void;
  onNoteDraftChange?: (memoryId: string, value: string) => void;
  onSaveNote?: (profile: MemoryProfile, nextPinned?: boolean) => void | Promise<void>;
  onAddCommitment?: (input: {
    memoryId: string;
    kind: SheetCommitmentKind;
    content: string;
    dueHint: string;
    waitingOn?: "owner" | "counterparty" | "external";
  }) => void | Promise<void>;
  onRetireCommitment?: (commitmentId: string, memoryId: string, status?: "fulfilled" | "closed") => void | Promise<void>;
  onGenerateFollowupPreview?: (sessionId: string, sessionTitle?: string) => Promise<{ draft: string; sources: string[] } | null>;
  onSaveSessionDraft?: (sessionId: string, text: string, sourceKind?: string) => void;
  onResolveFactConflict?: (input: { memoryId: string; winningClaim: string }) => Promise<boolean> | void;
  onCopyFollowup?: (profile: MemoryProfile, text: string) => void | Promise<void>;
  onAskChief?: (profile: MemoryProfile) => void;
  onTogglePin?: (profile: MemoryProfile) => void;
  onDeleteProfile?: (memoryId: string) => void;
  onNotify?: (message: string) => void;
}

type SheetTab = "overview" | "timeline" | "actions";

const COMMITMENT_KIND_OPTIONS: Array<{ value: SheetCommitmentKind; label: string }> = [
  { value: "preference", label: "偏好" },
  { value: "agreement", label: "约定" },
  { value: "deadline", label: "交期" },
  { value: "approval", label: "审批" },
  { value: "contact", label: "联络" },
  { value: "other", label: "其他" },
];

const WEEKDAY_LABELS = ["周日", "周一", "周二", "周三", "周四", "周五", "周六"];

function commitmentKindLabel(kind: string): string {
  return COMMITMENT_KIND_OPTIONS.find((item) => item.value === kind)?.label ?? "其他";
}

function formatDayHeading(unixSeconds: number): string {
  if (!unixSeconds) return "时间待补";
  const target = new Date(unixSeconds * 1000);
  const now = new Date();
  const startOf = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const diffDays = Math.round((startOf(now) - startOf(target)) / 86_400_000);
  if (diffDays === 0) return "今天";
  if (diffDays === 1) return "昨天";
  const month = String(target.getMonth() + 1).padStart(2, "0");
  const day = String(target.getDate()).padStart(2, "0");
  return `${target.getFullYear()}-${month}-${day} ${WEEKDAY_LABELS[target.getDay()] ?? ""}`.trim();
}

function formatSourceLabel(raw: string): string {
  const trimmed = raw.trim();
  if (/^commitment:/i.test(trimmed)) return "生效约定";
  if (/^memory:/i.test(trimmed)) return "联系人档案";
  if (/^message:/i.test(trimmed)) return "近期聊天原话";
  if (/^voice:/i.test(trimmed)) return "历史语音口吻";
  if (/^session:/i.test(trimmed)) return "当前聊天上下文";
  if (/^[a-z_]+:[a-z0-9_-]+$/i.test(trimmed)) return "本地聊天脉络";
  return trimmed;
}

function buildFallbackFollowup(profile: MemoryProfile, activeCommitments: string[]): string {
  const focus = activeCommitments[0] || profile.key_facts[0] || "";
  return focus ? `跟进下「${focus.slice(0, 42)}」 目前进展怎么样` : "最近进展还顺利吗 有需要我配合的随时说";
}

function buildDossierPayload(profile: MemoryProfile, commitments: SheetCommitmentItem[], journey?: SheetJourneyView | null): DossierPayload {
  const structuredCommitments = commitments
    .filter((item) => item.status !== "retired" && item.status !== "done" && item.status !== "fulfilled" && item.status !== "closed")
    .map((item) => `[${commitmentKindLabel(item.kind)}] ${item.content}${item.due_hint ? `（${item.due_hint}）` : ""}`);
  const fallbackCommitments = [...profile.commitments, ...profile.preferences.map((pref) => `[偏好] ${pref}`)];
  const generatedAt = new Date().toLocaleString("zh-CN", { year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", hour12: false });
  const timeline = (journey?.events ?? []).slice(0, 40).map((ev) => ({
    when: `${formatDayHeading(ev.timestamp)} ${formatClock(ev.timestamp)}`.trim(),
    label: ev.author ? `${ev.author} · ${ev.label}` : ev.label,
    detail: ev.detail,
  }));
  const sections = [];
  if (profile.manual_notes.trim()) sections.push({ heading: "手动备注", bullets: [profile.manual_notes.trim()] });
  if (profile.recent_files.length > 0) sections.push({ heading: "关联文件", bullets: profile.recent_files.slice(0, 12) });
  return {
    title: profile.title,
    subtitle: profile.subtitle || (profile.kind === "person" ? "联系人档案" : "事项档案"),
    circle: CIRCLE_META[profile.circle]?.label ?? profile.circle,
    generatedAt,
    summary: profile.summary,
    facts: profile.key_facts,
    commitments: structuredCommitments.length > 0 ? structuredCommitments : fallbackCommitments,
    timeline,
    sections,
  };
}

export function MemorySheet360Dialog({
  dialogRef, profile, commitments = [], journey = null, neighbors = [], noteDraft, sessionDraft,
  busyAction = null, onClose, onNoteDraftChange, onSaveNote, onAddCommitment, onRetireCommitment,
  onGenerateFollowupPreview, onSaveSessionDraft, onResolveFactConflict, onCopyFollowup, onAskChief,
  onTogglePin, onDeleteProfile, onNotify,
}: MemorySheet360Props): ReactElement {
  const titleId = useId();
  const panelBaseId = useId();
  const familyConfirmRef = useRef<HTMLDialogElement | null>(null);
  const [activeTab, setActiveTab] = useState<SheetTab>("overview");
  const [localNote, setLocalNote] = useState("");
  const [newKind, setNewKind] = useState<SheetCommitmentKind>("agreement");
  const [newWaitingOn, setNewWaitingOn] = useState<"owner" | "counterparty">("owner");
  const [newContent, setNewContent] = useState("");
  const [newDueHint, setNewDueHint] = useState("");
  const [followupDraftText, setFollowupDraftText] = useState("");
  const [followupSources, setFollowupSources] = useState<string[]>([]);
  const [copiedFollowup, setCopiedFollowup] = useState(false);
  const [confirmState, setConfirmState] = useState<ConfirmDialogState | null>(null);

  useEffect(() => attachDialogEnhancements(dialogRef.current), [dialogRef]);

  useEffect(() => {
    setActiveTab("overview");
    setLocalNote(profile?.manual_notes ?? "");
    setNewContent("");
    setNewDueHint("");
    setNewWaitingOn("owner");
    setCopiedFollowup(false);
  }, [profile?.memory_id, profile?.manual_notes]);

  const activeCommitments = useMemo(
    () => commitments.filter((item) => item.status !== "retired" && item.status !== "closed" && item.status !== "fulfilled"),
    [commitments],
  );
  const primarySessionId = profile?.linked_session_ids[0] ?? "";

  useEffect(() => {
    if (!profile) {
      setFollowupDraftText("");
      setFollowupSources([]);
      return;
    }
    if (sessionDraft?.text) {
      setFollowupDraftText(sessionDraft.text);
      setFollowupSources(sessionDraft.sources ?? []);
      return;
    }
    setFollowupDraftText(buildFallbackFollowup(profile, activeCommitments.length > 0 ? activeCommitments.map((item) => item.content) : profile.commitments));
    setFollowupSources([]);
  }, [profile, sessionDraft?.text, sessionDraft?.updatedAtTs, sessionDraft?.sources, activeCommitments]);

  const groupedTimeline = useMemo(() => {
    const events = (journey?.events ?? []).toSorted((a, b) => b.timestamp - a.timestamp);
    const groups: Array<{ day: string; items: SheetJourneyEvent[] }> = [];
    for (const ev of events) {
      const day = formatDayHeading(ev.timestamp);
      const last = groups[groups.length - 1];
      if (last && last.day === day) last.items.push(ev);
      else groups.push({ day, items: [ev] });
    }
    return groups;
  }, [journey?.events]);

  const currentNote = noteDraft !== undefined ? noteDraft : localNote;
  const conflicts = profile?.conflict_alerts ?? [];
  const followupText = followupDraftText.trim();
  const nowSec = Math.floor(Date.now() / 1000);

  const executePrint = (target: MemoryProfile) => {
    const outcome = printDossier(buildDossierPayload(target, commitments, journey));
    onNotify?.(
      outcome === "blocked"
        ? "浏览器阻止了打印窗口，请允许当前页面弹窗后重试"
        : outcome === "iframe"
          ? "已通过内置打印预览调起系统打印"
          : "已生成离线简档并打开打印窗口",
    );
  };

  const handleRequestPrint = () => {
    if (!profile) return;
    if (profile.circle === "family_inner") {
      const snapshot = profile;
      setConfirmState({
        title: "导出家人私密简档",
        description: "该档案属于家人与至亲范围，确认要导出并调用本机系统打印或保存 PDF 吗？",
        confirmLabel: "确认打印",
        danger: true,
        onConfirm: () => executePrint(snapshot),
      });
      familyConfirmRef.current?.showModal();
      return;
    }
    executePrint(profile);
  };

  const handleAddCommitmentSubmit = async (ev: FormEvent<HTMLFormElement>) => {
    ev.preventDefault();
    if (!profile || !onAddCommitment || !newContent.trim()) return;
    await onAddCommitment({ memoryId: profile.memory_id, kind: newKind, content: newContent.trim(), dueHint: newDueHint.trim(), waitingOn: newWaitingOn });
    setNewContent("");
    setNewDueHint("");
  };

  const handleGenerateRealFollowup = async () => {
    if (!profile || !primarySessionId || !onGenerateFollowupPreview) return;
    const res = await onGenerateFollowupPreview(primarySessionId, profile.title);
    if (res?.draft) {
      setFollowupDraftText(res.draft);
      setFollowupSources(res.sources ?? []);
    }
  };

  const handleCopyFollowup = async () => {
    if (!profile || !followupText) return;
    if (onCopyFollowup) await onCopyFollowup(profile, followupText);
    else {
      const ok = await copyTextWithFallback(followupText);
      onNotify?.(ok ? "回复内容已复制到剪贴板" : "复制失败，请手动选中复制");
    }
    setCopiedFollowup(true);
    window.setTimeout(() => setCopiedFollowup(false), 2000);
  };

  const overflowItems: OverflowMenuItem[] = profile
    ? [
        ...(onTogglePin ? [{ id: "sheet-pin", label: profile.pinned ? "取消置顶" : "置顶档案", onSelect: () => onTogglePin(profile) }] : []),
        { id: "sheet-print", label: "导出简档 / 打印 PDF", onSelect: handleRequestPrint },
        ...(onDeleteProfile && !profile.memory_id.startsWith("transient:")
          ? [{ id: "sheet-delete", label: "删除该记忆", danger: true, onSelect: () => onDeleteProfile(profile.memory_id) }]
          : []),
      ]
    : [];

  return (
    <>
      <dialog ref={dialogRef} closedby="any" className="modal-sheet memory-sheet-dialog" aria-labelledby={titleId} data-testid="memory-sheet-360-dialog" onClose={onClose}>
        <div className="modal-header">
          <div className="sheet-header-meta">
            <h2 id={titleId} className="modal-title">{profile?.title ?? "档案详情"}</h2>
            {profile && (
              <div className="meta-row">
                <span className="tag-badge">{profile.kind === "person" ? "联系人" : "事项"}</span>
                <span className="tag-badge">{CIRCLE_META[profile.circle]?.badge ?? profile.circle}</span>
                {profile.subtitle && <span>{profile.subtitle}</span>}
              </div>
            )}
          </div>
          <button type="button" className="btn btn-compact" aria-label="关闭档案详情" onClick={() => dialogRef.current?.close()}>
            <IconClose size={16} />
          </button>
        </div>

        {profile && (
          <div className="modal-body">
            <div className="segmented-nav" role="tablist" aria-label="档案视图切换">
              {([["overview", "总览"], ["timeline", "往来脉络"], ["actions", "资料与跟进"]] as Array<[SheetTab, string]>).map(([tabId, label]) => (
                <button
                  key={tabId}
                  type="button"
                  role="tab"
                  className="tab-btn"
                  id={`${panelBaseId}-tab-${tabId}`}
                  aria-selected={activeTab === tabId}
                  data-testid={`memory-sheet-tab-${tabId}`}
                  onClick={() => setActiveTab(tabId)}
                >
                  {label}
                </button>
              ))}
            </div>

            {activeTab === "overview" && (
              <div role="tabpanel" aria-labelledby={`${panelBaseId}-tab-overview`} className="form-stack">
                {conflicts.length > 0 && (
                  <div className="status-banner status-banner-error" role="alert">
                    <span className="field-label">前后说法不一致提醒</span>
                    <ul className="decision-box">
                      {conflicts.map((alert, idx) => (
                        <li key={`conflict-${idx}`} className="decision-item">
                          <span className="status-dot" aria-hidden="true" />
                          <span>{alert}</span>
                          {onResolveFactConflict && (
                            <button
                              type="button"
                              className="btn btn-compact"
                              disabled={busyAction === `resolve-conflict-${profile.memory_id}`}
                              onClick={() => void onResolveFactConflict({ memoryId: profile.memory_id, winningClaim: alert })}
                            >
                              以最新说法为准
                            </button>
                          )}
                        </li>
                      ))}
                    </ul>
                  </div>
                )}

                {profile.summary && (
                  <section className="field-group">
                    <span className="field-label">核心概况</span>
                    <p className="body-copy">{profile.summary}</p>
                  </section>
                )}

                {profile.key_facts.length > 0 && (
                  <section className="field-group">
                    <span className="field-label">关键事实</span>
                    <ul className="decision-box">
                      {profile.key_facts.map((fact, idx) => (
                        <li key={`fact-${idx}`} className="decision-item">
                          <span className="status-dot" aria-hidden="true" />
                          <span>{fact}</span>
                        </li>
                      ))}
                    </ul>
                  </section>
                )}

                <section className="field-group">
                  <label htmlFor={`${panelBaseId}-notes`} className="field-label">手动备注</label>
                  <textarea
                    id={`${panelBaseId}-notes`}
                    className="textarea-input"
                    value={currentNote}
                    placeholder="补充称呼、沟通禁忌或私下背景，仅留存本机"
                    onChange={(ev) => {
                      setLocalNote(ev.target.value);
                      onNoteDraftChange?.(profile.memory_id, ev.target.value);
                    }}
                  />
                  {onSaveNote && !profile.memory_id.startsWith("transient:") && (
                    <div>
                      <button type="button" className="btn btn-compact" disabled={busyAction === `mem-save-${profile.memory_id}`} onClick={() => void onSaveNote(profile)}>
                        保存备注
                      </button>
                    </div>
                  )}
                </section>

                <section className="field-group">
                  <span className="field-label">双向约定与偏好</span>
                  {activeCommitments.length > 0 ? (
                    <ul className="sheet-commitment-list">
                      {activeCommitments.map((item) => {
                        const isWaitingCounterparty = item.waiting_on === "counterparty" || item.waiting_on === "external";
                        const isOverdue = Boolean(item.due_at_ts && item.due_at_ts < nowSec);
                        return (
                          <li key={item.id} className="msg-item sheet-commitment-row">
                            <div className="todo-main">
                              <div className="meta-row">
                                <span className={`tag-badge ${isWaitingCounterparty ? "" : "tag-accent"}`}>
                                  {isWaitingCounterparty ? "等对方回" : "我答应的"}
                                </span>
                                <span className="tag-badge">{commitmentKindLabel(item.kind)}</span>
                                {isOverdue && <span className="tag-badge commitment-overdue-badge">已超期</span>}
                                {item.due_hint && <span className="mono">{item.due_hint}</span>}
                              </div>
                              <p className="body-copy">{item.content}</p>
                              {item.source_excerpt && <span className="muted-copy">{item.source_excerpt}</span>}
                            </div>
                            {onRetireCommitment && (
                              <button
                                type="button"
                                className="btn btn-compact"
                                aria-label={`已履约：${item.content.slice(0, 16)}`}
                                onClick={() => void onRetireCommitment(item.id, profile.memory_id, "fulfilled")}
                              >
                                <IconCheck size={16} />
                                <span>已履约</span>
                              </button>
                            )}
                          </li>
                        );
                      })}
                    </ul>
                  ) : profile.commitments.length > 0 || profile.preferences.length > 0 ? (
                    <ul className="decision-box">
                      {profile.commitments.map((item, idx) => (
                        <li key={`raw-c-${idx}`} className="decision-item"><span className="tag-badge">约定</span><span>{item}</span></li>
                      ))}
                      {profile.preferences.map((item, idx) => (
                        <li key={`raw-p-${idx}`} className="decision-item"><span className="tag-badge">偏好</span><span>{item}</span></li>
                      ))}
                    </ul>
                  ) : (
                    <p className="muted-copy">暂无结构化约定与偏好记录。</p>
                  )}

                  {onAddCommitment && (
                    <form className="sheet-commitment-form" onSubmit={(ev) => void handleAddCommitmentSubmit(ev)}>
                      <div className="select-wrap sheet-kind-select">
                        <select aria-label="约定责任方" className="select-control" value={newWaitingOn} onChange={(ev) => setNewWaitingOn(ev.target.value as "owner" | "counterparty")}>
                          <option value="owner">我答应对方</option>
                          <option value="counterparty">等对方回复</option>
                        </select>
                        <IconChevronDown className="select-chevron" size={16} />
                      </div>
                      <div className="select-wrap sheet-kind-select">
                        <select aria-label="条项类型" className="select-control" value={newKind} onChange={(ev) => setNewKind(ev.target.value as SheetCommitmentKind)}>
                          {COMMITMENT_KIND_OPTIONS.map((opt) => (
                            <option key={opt.value} value={opt.value}>{opt.label}</option>
                          ))}
                        </select>
                        <IconChevronDown className="select-chevron" size={16} />
                      </div>
                      <input type="text" className="text-input" placeholder="写一条偏好、约定或交期" aria-label="约定内容" value={newContent} onChange={(ev) => setNewContent(ev.target.value)} />
                      <input type="text" className="text-input sheet-due-input" placeholder="时间提示（选填）" aria-label="时间提示" value={newDueHint} onChange={(ev) => setNewDueHint(ev.target.value)} />
                      <button type="submit" className="btn btn-primary btn-compact" disabled={!newContent.trim() || busyAction === "sheet-commitment-add"}>添加</button>
                    </form>
                  )}
                </section>
              </div>
            )}

            {activeTab === "timeline" && (
              <div role="tabpanel" aria-labelledby={`${panelBaseId}-tab-timeline`} className="form-stack">
                {journey?.stall_alert && (
                  <div className="status-banner sheet-stall-banner" role="status">
                    <span className="field-label">久未跟进提醒</span>
                    <p className="body-copy">{journey.stall_alert}</p>
                  </div>
                )}

                {groupedTimeline.length > 0 ? (
                  <div className="sheet-timeline-groups">
                    {groupedTimeline.map((group) => (
                      <section key={group.day} className="field-group">
                        <span className="field-label mono">{group.day}</span>
                        <ol className="sheet-timeline">
                          {group.items.map((ev) => (
                            <li key={ev.id} className="sheet-timeline-item">
                              <span className="mono muted-copy">{formatClock(ev.timestamp)}</span>
                              <div className="todo-main">
                                <div className="meta-row">
                                  <strong>{ev.label}</strong>
                                  {ev.author && <span className="muted-copy">{ev.author}</span>}
                                </div>
                                {ev.detail && <p className="muted-copy">{ev.detail}</p>}
                              </div>
                            </li>
                          ))}
                        </ol>
                      </section>
                    ))}
                  </div>
                ) : profile.recent_moments && profile.recent_moments.length > 0 ? (
                  <ol className="sheet-timeline">
                    {profile.recent_moments.map((moment, idx) => (
                      <li key={`moment-${idx}`} className="sheet-timeline-item"><span className="status-dot" aria-hidden="true" /><p className="body-copy">{moment}</p></li>
                    ))}
                  </ol>
                ) : (
                  <p className="muted-copy">暂无往来脉络记录。</p>
                )}

                {neighbors.length > 0 && (
                  <section className="field-group">
                    <span className="field-label">关联人物与事项</span>
                    <ul className="sheet-neighbor-list">
                      {neighbors.map((nb) => (
                        <li key={nb.id} className="msg-item">
                          <div className="meta-row">
                            <strong>{nb.title}</strong>
                            <span className="tag-badge">{nb.relation}</span>
                          </div>
                          {nb.evidence_text && <span className="muted-copy">{nb.evidence_text}</span>}
                        </li>
                      ))}
                    </ul>
                  </section>
                )}
              </div>
            )}

            {activeTab === "actions" && (
              <div role="tabpanel" aria-labelledby={`${panelBaseId}-tab-actions`} className="form-stack">
                <section className="field-group">
                  <div className="card-header">
                    <label htmlFor={`${panelBaseId}-followup`} className="field-label">跟进回复（可改字，绝不自动发送）</label>
                    {primarySessionId && onGenerateFollowupPreview && (
                      <button type="button" className="btn btn-compact" disabled={busyAction === `followup-${primarySessionId}`} onClick={() => void handleGenerateRealFollowup()}>
                        <IconRefresh size={16} />
                        <span>{busyAction === `followup-${primarySessionId}` ? "拟复中" : "按我口吻生成一句"}</span>
                      </button>
                    )}
                  </div>
                  <textarea
                    id={`${panelBaseId}-followup`}
                    className="textarea-input reply-editor-textarea"
                    rows={3}
                    value={followupDraftText}
                    onChange={(ev) => {
                      setFollowupDraftText(ev.target.value);
                      if (primarySessionId && onSaveSessionDraft) onSaveSessionDraft(primarySessionId, ev.target.value, "sheet_edit");
                    }}
                  />
                  {followupSources.length > 0 && (
                    <div className="meta-row">
                      <span className="muted-copy">参考依据：</span>
                      {Array.from(new Set(followupSources.map(formatSourceLabel))).slice(0, 4).map((src, idx) => (
                        <span key={`sheet-src-${idx}`} className="tag-badge">{src}</span>
                      ))}
                    </div>
                  )}
                  <div className="meta-row">
                    <button type="button" className="btn btn-primary btn-compact" disabled={!followupText} onClick={() => void handleCopyFollowup()}>
                      {copiedFollowup ? <IconCheck size={16} /> : <IconCopy size={16} />}
                      <span>{copiedFollowup ? "已复制回复" : "复制回复"}</span>
                    </button>
                    <button type="button" className="btn btn-compact" onClick={handleRequestPrint}>导出简档 / 打印 PDF</button>
                  </div>
                </section>

                {onAskChief && (
                  <section className="field-group">
                    <span className="field-label">分身联动</span>
                    <p className="muted-copy">将本档案摘要带入主分身继续分析或预办。</p>
                    <div><button type="button" className="btn" onClick={() => onAskChief(profile)}>带着档案问分身</button></div>
                  </section>
                )}

                {profile.recent_files.length > 0 && (
                  <section className="field-group">
                    <MediaPreviewCarousel
                      ariaLabel="最近关联资料"
                      slides={profile.recent_files.map((file, idx) => ({
                        id: `${profile.memory_id}-file-${idx}`,
                        title: file.split(/[\\/]/).pop() || file,
                        kindLabel: "关联资料",
                        subtitle: file,
                      }))}
                    />
                  </section>
                )}
              </div>
            )}
          </div>
        )}

        <div className="modal-footer">
          {overflowItems.length > 0 && <ActionOverflowMenu label="更多档案操作" items={overflowItems} />}
          {profile && onAskChief && <button type="button" className="btn" onClick={() => onAskChief(profile)}>带着档案问分身</button>}
          <button type="button" className="btn btn-primary" onClick={() => dialogRef.current?.close()}>关闭</button>
        </div>
      </dialog>

      <ConfirmActionDialog dialogRef={familyConfirmRef} state={confirmState} onClear={() => setConfirmState(null)} />
    </>
  );
}
