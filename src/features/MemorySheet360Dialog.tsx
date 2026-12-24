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
import { IconCheck, IconChevronDown, IconClose, IconCopy } from "../components/Icons";
import { copyTextWithFallback } from "../lib/clipboard";
import { printDossier, type DossierPayload } from "../lib/dossierExport";
import { CIRCLE_META, formatClock } from "../lib/formatters";
import { attachDialogEnhancements } from "../lib/modernWebEnhancements";
import type { MemoryProfile } from "../types";
import {
  ActionOverflowMenu,
  ConfirmActionDialog,
  type ConfirmDialogState,
  type OverflowMenuItem,
} from "../ui/Primitives";
import { MediaPreviewCarousel } from "../ui/primitives/index";

export type SheetCommitmentKind =
  | "preference"
  | "agreement"
  | "deadline"
  | "approval"
  | "contact"
  | "other";

export interface SheetCommitmentItem {
  id: string;
  kind: SheetCommitmentKind | string;
  content: string;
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
  busyAction?: string | null;
  onClose?: () => void;
  onNoteDraftChange?: (memoryId: string, value: string) => void;
  onSaveNote?: (profile: MemoryProfile, nextPinned?: boolean) => void | Promise<void>;
  onAddCommitment?: (input: {
    memoryId: string;
    kind: SheetCommitmentKind;
    content: string;
    dueHint: string;
  }) => void | Promise<void>;
  onRetireCommitment?: (commitmentId: string, memoryId: string) => void | Promise<void>;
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

function buildFollowupDraft(profile: MemoryProfile, activeCommitments: string[]): string {
  const name = profile.title.trim() || "你";
  const focus = activeCommitments[0] || profile.key_facts[0] || "";
  if (focus) {
    return `${name}好，跟进一下「${focus.slice(0, 48)}」，方便看下目前进展吗`;
  }
  return `${name}好，最近进展还顺利吗？有需要我配合的地方随时说`;
}

function buildDossierPayload(
  profile: MemoryProfile,
  commitments: SheetCommitmentItem[],
  journey?: SheetJourneyView | null,
): DossierPayload {
  const structuredCommitments = commitments
    .filter((item) => item.status !== "retired" && item.status !== "done")
    .map((item) => {
      const due = item.due_hint ? `（${item.due_hint}）` : "";
      return `[${commitmentKindLabel(item.kind)}] ${item.content}${due}`;
    });
  const fallbackCommitments = [
    ...profile.commitments,
    ...profile.preferences.map((pref) => `[偏好] ${pref}`),
  ];

  const now = new Date();
  const generatedAt = now.toLocaleString("zh-CN", {
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
  });

  const timeline = (journey?.events ?? []).slice(0, 40).map((ev) => ({
    when: `${formatDayHeading(ev.timestamp)} ${formatClock(ev.timestamp)}`.trim(),
    label: ev.author ? `${ev.author} · ${ev.label}` : ev.label,
    detail: ev.detail,
  }));

  const sections = [];
  if (profile.manual_notes.trim()) {
    sections.push({ heading: "手动备注", bullets: [profile.manual_notes.trim()] });
  }
  if (profile.recent_files.length > 0) {
    sections.push({ heading: "关联文件", bullets: profile.recent_files.slice(0, 12) });
  }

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
  dialogRef,
  profile,
  commitments = [],
  journey = null,
  neighbors = [],
  noteDraft,
  busyAction = null,
  onClose,
  onNoteDraftChange,
  onSaveNote,
  onAddCommitment,
  onRetireCommitment,
  onCopyFollowup,
  onAskChief,
  onTogglePin,
  onDeleteProfile,
  onNotify,
}: MemorySheet360Props): ReactElement {
  const titleId = useId();
  const panelBaseId = useId();
  const familyConfirmRef = useRef<HTMLDialogElement | null>(null);
  const [activeTab, setActiveTab] = useState<SheetTab>("overview");
  const [localNote, setLocalNote] = useState("");
  const [newKind, setNewKind] = useState<SheetCommitmentKind>("agreement");
  const [newContent, setNewContent] = useState("");
  const [newDueHint, setNewDueHint] = useState("");
  const [copiedFollowup, setCopiedFollowup] = useState(false);
  const [confirmState, setConfirmState] = useState<ConfirmDialogState | null>(null);

  useEffect(() => {
    return attachDialogEnhancements(dialogRef.current);
  }, [dialogRef]);

  useEffect(() => {
    setActiveTab("overview");
    setLocalNote(profile?.manual_notes ?? "");
    setNewContent("");
    setNewDueHint("");
    setCopiedFollowup(false);
  }, [profile?.memory_id, profile?.manual_notes]);

  const activeCommitments = useMemo(
    () => commitments.filter((item) => item.status !== "retired"),
    [commitments],
  );

  const groupedTimeline = useMemo(() => {
    const events = (journey?.events ?? []).toSorted((a, b) => b.timestamp - a.timestamp);
    const groups: Array<{ day: string; items: SheetJourneyEvent[] }> = [];
    for (const ev of events) {
      const day = formatDayHeading(ev.timestamp);
      const last = groups[groups.length - 1];
      if (last && last.day === day) {
        last.items.push(ev);
      } else {
        groups.push({ day, items: [ev] });
      }
    }
    return groups;
  }, [journey?.events]);

  const currentNote = noteDraft !== undefined ? noteDraft : localNote;
  const conflicts = profile?.conflict_alerts ?? [];
  const followupText = profile
    ? buildFollowupDraft(
        profile,
        activeCommitments.length > 0
          ? activeCommitments.map((item) => item.content)
          : profile.commitments,
      )
    : "";

  const executePrint = (target: MemoryProfile) => {
    const outcome = printDossier(buildDossierPayload(target, commitments, journey));
    if (outcome === "blocked") {
      onNotify?.("浏览器阻止了打印窗口，请允许当前页面弹窗后重试");
    } else if (outcome === "iframe") {
      onNotify?.("已通过内置打印预览调起系统打印");
    } else {
      onNotify?.("已生成离线简档并打开打印窗口");
    }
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
    if (!profile || !onAddCommitment) return;
    const content = newContent.trim();
    if (!content) return;
    await onAddCommitment({
      memoryId: profile.memory_id,
      kind: newKind,
      content,
      dueHint: newDueHint.trim(),
    });
    setNewContent("");
    setNewDueHint("");
  };

  const handleCopyFollowup = async () => {
    if (!profile || !followupText) return;
    if (onCopyFollowup) {
      await onCopyFollowup(profile, followupText);
    } else {
      const ok = await copyTextWithFallback(followupText);
      onNotify?.(ok ? "拟复内容已复制到剪贴板" : "复制失败，请手动选中复制");
    }
    setCopiedFollowup(true);
    window.setTimeout(() => setCopiedFollowup(false), 2000);
  };

  const overflowItems: OverflowMenuItem[] = profile
    ? [
        ...(onTogglePin
          ? [{ id: "sheet-pin", label: profile.pinned ? "取消置顶" : "置顶档案", onSelect: () => onTogglePin(profile) }]
          : []),
        { id: "sheet-print", label: "导出简档 / 打印 PDF", onSelect: handleRequestPrint },
        ...(onDeleteProfile
          ? [{ id: "sheet-delete", label: "删除该记忆", danger: true, onSelect: () => onDeleteProfile(profile.memory_id) }]
          : []),
      ]
    : [];

  return (
    <>
      <dialog
        ref={dialogRef}
        closedby="any"
        className="modal-sheet memory-sheet-dialog"
        aria-labelledby={titleId}
        data-testid="memory-sheet-360-dialog"
        onClose={onClose}
      >
        <div className="modal-header">
          <div className="sheet-header-meta">
            <h2 id={titleId} className="modal-title">
              {profile?.title ?? "档案详情"}
            </h2>
            {profile && (
              <div className="meta-row">
                <span className="tag-badge">
                  {profile.kind === "person" ? "联系人" : "事项"}
                </span>
                <span className="tag-badge">
                  {CIRCLE_META[profile.circle]?.badge ?? profile.circle}
                </span>
                {profile.subtitle && <span>{profile.subtitle}</span>}
              </div>
            )}
          </div>
          <button
            type="button"
            className="btn btn-compact"
            aria-label="关闭档案详情"
            onClick={() => dialogRef.current?.close()}
          >
            <IconClose size={16} />
          </button>
        </div>

        {profile && (
          <div className="modal-body">
            <div className="segmented-nav" role="tablist" aria-label="档案视图切换">
              {(
                [
                  ["overview", "总览"],
                  ["timeline", "往来脉络"],
                  ["actions", "资料与操作"],
                ] as Array<[SheetTab, string]>
              ).map(([tabId, label]) => (
                <button
                  key={tabId}
                  type="button"
                  role="tab"
                  className="tab-btn"
                  id={`${panelBaseId}-tab-${tabId}`}
                  aria-selected={activeTab === tabId}
                  aria-controls={`${panelBaseId}-panel-${tabId}`}
                  data-testid={`memory-sheet-tab-${tabId}`}
                  onClick={() => setActiveTab(tabId)}
                >
                  {label}
                </button>
              ))}
            </div>

            {activeTab === "overview" && (
              <div
                role="tabpanel"
                id={`${panelBaseId}-panel-overview`}
                aria-labelledby={`${panelBaseId}-tab-overview`}
                className="form-stack"
              >
                {conflicts.length > 0 && (
                  <div className="status-banner status-banner-error" role="alert">
                    <span className="field-label">发现口径冲突</span>
                    <ul className="decision-box">
                      {conflicts.map((alert, idx) => (
                        <li key={`conflict-${idx}`} className="decision-item">
                          <span className="status-dot" aria-hidden="true" />
                          <span>{alert}</span>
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
                  <label htmlFor={`${panelBaseId}-notes`} className="field-label">
                    手动备注
                  </label>
                  <textarea
                    id={`${panelBaseId}-notes`}
                    className="textarea-input"
                    value={currentNote}
                    placeholder="补充称呼、沟通禁忌或私下背景，仅留存本机"
                    onChange={(ev) => {
                      const val = ev.target.value;
                      setLocalNote(val);
                      onNoteDraftChange?.(profile.memory_id, val);
                    }}
                  />
                  {onSaveNote && (
                    <div>
                      <button
                        type="button"
                        className="btn btn-compact"
                        disabled={busyAction === `mem-save-${profile.memory_id}`}
                        onClick={() => void onSaveNote(profile)}
                      >
                        保存备注
                      </button>
                    </div>
                  )}
                </section>

                <section className="field-group">
                  <span className="field-label">约定与偏好</span>
                  {activeCommitments.length > 0 ? (
                    <ul className="sheet-commitment-list">
                      {activeCommitments.map((item) => (
                        <li key={item.id} className="msg-item sheet-commitment-row">
                          <div className="todo-main">
                            <div className="meta-row">
                              <span className="tag-badge">{commitmentKindLabel(item.kind)}</span>
                              {item.due_hint && <span className="mono">{item.due_hint}</span>}
                            </div>
                            <p className="body-copy">{item.content}</p>
                            {item.source_excerpt && (
                              <span className="muted-copy">{item.source_excerpt}</span>
                            )}
                          </div>
                          {onRetireCommitment && (
                            <button
                              type="button"
                              className="btn btn-compact"
                              onClick={() => void onRetireCommitment(item.id, profile.memory_id)}
                            >
                              已收起
                            </button>
                          )}
                        </li>
                      ))}
                    </ul>
                  ) : profile.commitments.length > 0 || profile.preferences.length > 0 ? (
                    <ul className="decision-box">
                      {profile.commitments.map((item, idx) => (
                        <li key={`raw-c-${idx}`} className="decision-item">
                          <span className="tag-badge">约定</span>
                          <span>{item}</span>
                        </li>
                      ))}
                      {profile.preferences.map((item, idx) => (
                        <li key={`raw-p-${idx}`} className="decision-item">
                          <span className="tag-badge">偏好</span>
                          <span>{item}</span>
                        </li>
                      ))}
                    </ul>
                  ) : (
                    <p className="muted-copy">暂无结构化约定与偏好记录。</p>
                  )}

                  {onAddCommitment && (
                    <form className="sheet-commitment-form" onSubmit={(ev) => void handleAddCommitmentSubmit(ev)}>
                      <div className="select-wrap sheet-kind-select">
                        <select
                          aria-label="条项类型"
                          className="select-control"
                          value={newKind}
                          onChange={(ev) => setNewKind(ev.target.value as SheetCommitmentKind)}
                        >
                          {COMMITMENT_KIND_OPTIONS.map((opt) => (
                            <option key={opt.value} value={opt.value}>
                              {opt.label}
                            </option>
                          ))}
                        </select>
                        <IconChevronDown className="select-chevron" size={16} />
                      </div>
                      <input
                        type="text"
                        className="text-input"
                        placeholder="写一条偏好、约定或交期"
                        aria-label="约定内容"
                        value={newContent}
                        onChange={(ev) => setNewContent(ev.target.value)}
                      />
                      <input
                        type="text"
                        className="text-input sheet-due-input"
                        placeholder="时间提示（选填）"
                        aria-label="时间提示"
                        value={newDueHint}
                        onChange={(ev) => setNewDueHint(ev.target.value)}
                      />
                      <button
                        type="submit"
                        className="btn btn-primary btn-compact"
                        disabled={!newContent.trim() || busyAction === "commitment-add"}
                      >
                        添加
                      </button>
                    </form>
                  )}
                </section>
              </div>
            )}

            {activeTab === "timeline" && (
              <div
                role="tabpanel"
                id={`${panelBaseId}-panel-timeline`}
                aria-labelledby={`${panelBaseId}-tab-timeline`}
                className="form-stack"
              >
                {journey?.stall_alert && (
                  <div className="status-banner sheet-stall-banner" role="status">
                    <span className="field-label">停滞提醒</span>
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
                      <li key={`moment-${idx}`} className="sheet-timeline-item">
                        <span className="status-dot" aria-hidden="true" />
                        <p className="body-copy">{moment}</p>
                      </li>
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
              <div
                role="tabpanel"
                id={`${panelBaseId}-panel-actions`}
                aria-labelledby={`${panelBaseId}-tab-actions`}
                className="form-stack"
              >
                <section className="field-group">
                  <span className="field-label">拟复跟进（仅复制，不自动发送）</span>
                  <div className="msg-item">
                    <p className="body-copy">{followupText}</p>
                  </div>
                  <div className="meta-row">
                    <button
                      type="button"
                      className="btn btn-primary btn-compact"
                      onClick={() => void handleCopyFollowup()}
                    >
                      {copiedFollowup ? <IconCheck size={16} /> : <IconCopy size={16} />}
                      <span>{copiedFollowup ? "已复制拟复" : "复制拟复"}</span>
                    </button>
                    <button
                      type="button"
                      className="btn btn-compact"
                      onClick={handleRequestPrint}
                    >
                      导出简档 / 打印 PDF
                    </button>
                  </div>
                </section>

                {onAskChief && (
                  <section className="field-group">
                    <span className="field-label">分身联动</span>
                    <p className="muted-copy">将本档案摘要带入主分身继续分析或预办。</p>
                    <div>
                      <button
                        type="button"
                        className="btn"
                        onClick={() => onAskChief(profile)}
                      >
                        带着档案问分身
                      </button>
                    </div>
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
          {overflowItems.length > 0 && (
            <ActionOverflowMenu label="更多档案操作" items={overflowItems} />
          )}
          {profile && onAskChief && (
            <button
              type="button"
              className="btn"
              onClick={() => onAskChief(profile)}
            >
              带着档案问分身
            </button>
          )}
          <button
            type="button"
            className="btn btn-primary"
            onClick={() => dialogRef.current?.close()}
          >
            关闭
          </button>
        </div>
      </dialog>

      <ConfirmActionDialog
        dialogRef={familyConfirmRef}
        state={confirmState}
        onClear={() => setConfirmState(null)}
      />
    </>
  );
}
