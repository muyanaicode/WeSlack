import { memo, useDeferredValue, useMemo, useState, type FormEvent, type KeyboardEvent, type ReactElement, type RefObject } from "react";
import {
  IconChevronDown,
  IconCopy,
  IconFolder,
  IconPlus,
  IconRefresh,
  IconSearch,
} from "../components/Icons";
import { CIRCLE_META, type MemorySubView, type ShellMode } from "../lib/formatters";
import { ActionOverflowMenu } from "../ui/Primitives";
import { MemoryDeepAndSearch } from "./MemoryDeepAndSearch";
import { MemoryLedgerTable } from "./MemoryLedgerTable";
import type {
  AnalysisEntry,
  HybridSearchResponse,
  MaterialAsset,
  MaterialKind,
  MemoryEntityKind,
  MemoryProfile,
  VirtualChannel,
} from "../types";

const DEFAULT_VISIBLE_MEMORIES = 60;

export const MemoryHubView = memo(function MemoryHubView(props: {
  shellMode: ShellMode;
  subView: MemorySubView;
  onSubViewChange: (next: MemorySubView) => void;
  memoryProfiles: MemoryProfile[];
  memoryKindFilter: "all" | MemoryEntityKind;
  onMemoryKindFilterChange: (next: "all" | MemoryEntityKind) => void;
  memoryQuery: string;
  onMemoryQueryChange: (val: string) => void;
  memoryNoteDrafts: Record<string, string>;
  onMemoryNoteDraftChange: (memoryId: string, val: string) => void;
  newMemTitle: string;
  newMemKind: MemoryEntityKind;
  newMemSubtitle: string;
  newMemSummary: string;
  newMemNotes: string;
  onNewMemTitleChange: (val: string) => void;
  onNewMemKindChange: (val: MemoryEntityKind) => void;
  onNewMemSubtitleChange: (val: string) => void;
  onNewMemSummaryChange: (val: string) => void;
  onNewMemNotesChange: (val: string) => void;
  onSynthesizeMemories: () => void;
  onCreateMemoryProfile: (e: FormEvent<HTMLFormElement>) => void;
  onSaveMemoryNote: (profile: MemoryProfile, nextPinned?: boolean) => void;
  onDeleteMemoryProfile: (memoryId: string) => void;
  onStartAgentWithMemory: (profile: MemoryProfile) => void;
  onSyncContactMoments: (sessionId: string) => void;
  onOpenMemorySheet?: (profile: MemoryProfile) => void;
  materials: MaterialAsset[];
  materialQuery: string;
  newMatTitle: string;
  newMatKind: MaterialKind;
  newMatFilePath: string;
  newMatContent: string;
  newMatTags: string;
  scanDirInput: string;
  onSearchMaterials: (query: string) => void;
  onNewMatTitleChange: (val: string) => void;
  onNewMatKindChange: (val: MaterialKind) => void;
  onNewMatFilePathChange: (val: string) => void;
  onNewMatContentChange: (val: string) => void;
  onNewMatTagsChange: (val: string) => void;
  onScanDirInputChange: (val: string) => void;
  onAddMaterial: (e: FormEvent<HTMLFormElement>) => void;
  onScanMaterialDir: (e: FormEvent<HTMLFormElement>) => void;
  onSyncWechatFavorites: () => void;
  onStageMaterialSend: (asset: MaterialAsset, mode: "copy_text" | "clipboard_file" | "reveal_finder") => void;
  onDeleteMaterial: (assetId: string) => void;
  entries: AnalysisEntry[];
  pasteChat: string;
  pasteText: string;
  pasteStatus: string;
  archiveQuery: string;
  expandedEntryId: number | null;
  copiedDraftKey: string | null;
  pasteFormRef: RefObject<HTMLFormElement | null>;
  pasteTextRef: RefObject<HTMLTextAreaElement | null>;
  onPasteChatChange: (val: string) => void;
  onPasteTextChange: (val: string) => void;
  onAnalyzePaste: (e: FormEvent<HTMLFormElement>) => void;
  onPasteKeyDown: (e: KeyboardEvent<HTMLTextAreaElement>) => void;
  onArchiveQueryChange: (val: string) => void;
  onSearchArchiveEntries: (query: string) => void;
  onToggleEntryExpanded: (id: number | null) => void;
  onPromoteEntryTodos: (id: number) => void;
  onPromoteEntryToMemory: (id: number) => void;
  onTriggerCrmQuote: (item: AnalysisEntry) => void;
  onDeleteEntry: (id: number) => void;
  onCopyDraft: (key: string, text: string) => void;
  channels: VirtualChannel[];
  searchChannelId: string;
  searchQuery: string;
  searchResult: HybridSearchResponse | null;
  totalIndexed: number;
  searchInputRef: RefObject<HTMLInputElement | null>;
  onClearSearchChannel: () => void;
  onSearchQueryChange: (val: string) => void;
  onRunHybridSearch: (e?: FormEvent, overrideChannelId?: string) => void;
  busyAction: string | null;
}): ReactElement {
  const {
    shellMode,
    subView,
    onSubViewChange,
    memoryProfiles,
    memoryKindFilter,
    memoryQuery,
    memoryNoteDrafts,
    materials,
    entries,
    totalIndexed,
    busyAction,
  } = props;
  const [memoryViewMode, setMemoryViewMode] = useState<"cards" | "table">("cards");
  const [memoryLimit, setMemoryLimit] = useState(DEFAULT_VISIBLE_MEMORIES);
  const deferredMemoryQuery = useDeferredValue(memoryQuery);
  const deferredMaterialQuery = useDeferredValue(props.materialQuery);

  const filteredMemoryProfiles = useMemo(() => {
    const q = deferredMemoryQuery.trim().toLowerCase();
    return memoryProfiles.filter((item) => {
      if (memoryKindFilter !== "all" && item.kind !== memoryKindFilter) return false;
      if (!q) return true;
      const hay =
        `${item.title} ${item.subtitle} ${item.summary} ${item.manual_notes} ${item.key_facts.join(" ")} ${item.commitments.join(" ")}`.toLowerCase();
      return hay.includes(q);
    });
  }, [memoryProfiles, memoryKindFilter, deferredMemoryQuery]);

  const visibleMemoryProfiles =
    filteredMemoryProfiles.length > memoryLimit
      ? filteredMemoryProfiles.slice(0, memoryLimit)
      : filteredMemoryProfiles;
  const remainingMemories = Math.max(0, filteredMemoryProfiles.length - visibleMemoryProfiles.length);

  return (
    <div className="primary-column">
      <div className="subview-bar">
        <div className="pill-filter-bar" role="group" aria-label="记忆与资料子视图">
          <button
            type="button"
            className="pill-filter-btn"
            data-testid="subtab-memory-profiles"
            aria-pressed={subView === "profiles"}
            onClick={() => onSubViewChange("profiles")}
          >
            人物与事项记忆（{memoryProfiles.length}）
          </button>
          <button
            type="button"
            className="pill-filter-btn"
            data-testid="subtab-memory-materials"
            aria-pressed={subView === "materials"}
            onClick={() => onSubViewChange("materials")}
          >
            随手资料（{materials.length}）
          </button>
          <button
            type="button"
            className="pill-filter-btn"
            data-testid="subtab-memory-deep"
            aria-pressed={subView === "deep"}
            onClick={() => onSubViewChange("deep")}
          >
            粘贴深析（{entries.length}）
          </button>
          <button
            type="button"
            className="pill-filter-btn"
            data-testid="subtab-memory-search"
            aria-pressed={subView === "search"}
            onClick={() => {
              onSubViewChange("search");
              if (!props.searchResult) props.onRunHybridSearch();
            }}
          >
            原话检索（{totalIndexed}）
          </button>
        </div>
        {shellMode === "studio" && (
          <span className="muted-copy">家人至亲档案自动锁定仅驻留本机</span>
        )}
      </div>

      {(subView === "deep" || subView === "search") && (
        <MemoryDeepAndSearch
          subView={subView}
          entries={entries}
          pasteChat={props.pasteChat}
          pasteText={props.pasteText}
          pasteStatus={props.pasteStatus}
          archiveQuery={props.archiveQuery}
          expandedEntryId={props.expandedEntryId}
          copiedDraftKey={props.copiedDraftKey}
          pasteFormRef={props.pasteFormRef}
          pasteTextRef={props.pasteTextRef}
          onPasteChatChange={props.onPasteChatChange}
          onPasteTextChange={props.onPasteTextChange}
          onAnalyzePaste={props.onAnalyzePaste}
          onPasteKeyDown={props.onPasteKeyDown}
          onArchiveQueryChange={props.onArchiveQueryChange}
          onSearchArchiveEntries={props.onSearchArchiveEntries}
          onToggleEntryExpanded={props.onToggleEntryExpanded}
          onPromoteEntryTodos={props.onPromoteEntryTodos}
          onPromoteEntryToMemory={props.onPromoteEntryToMemory}
          onTriggerCrmQuote={props.onTriggerCrmQuote}
          onDeleteEntry={props.onDeleteEntry}
          onCopyDraft={props.onCopyDraft}
          channels={props.channels}
          searchChannelId={props.searchChannelId}
          searchQuery={props.searchQuery}
          searchResult={props.searchResult}
          searchInputRef={props.searchInputRef}
          onClearSearchChannel={props.onClearSearchChannel}
          onSearchQueryChange={props.onSearchQueryChange}
          onRunHybridSearch={props.onRunHybridSearch}
          busyAction={busyAction}
        />
      )}

      {subView === "profiles" && (
        <>
          <section className="surface-card" data-testid="memory-profiles-panel">
            <div className="card-header">
              <h2 className="card-title">人物与事项长期记忆档案</h2>
              <div className="topbar-row">
                <div className="ws-view-toggle" role="group" aria-label="切换展示方式">
                  <button
                    type="button"
                    className={`pill-filter-btn ${memoryViewMode === "cards" ? "is-active" : ""}`}
                    aria-pressed={memoryViewMode === "cards"}
                    onClick={() => setMemoryViewMode("cards")}
                  >
                    卡片
                  </button>
                  <button
                    type="button"
                    className={`pill-filter-btn ${memoryViewMode === "table" ? "is-active" : ""}`}
                    aria-pressed={memoryViewMode === "table"}
                    data-testid="memory-view-table-btn"
                    onClick={() => setMemoryViewMode("table")}
                  >
                    表格
                  </button>
                </div>
                <button
                  type="button"
                  className="btn btn-primary btn-compact"
                  disabled={busyAction === "memory-synth"}
                  onClick={props.onSynthesizeMemories}
                >
                  <IconRefresh size={16} />
                  <span>{busyAction === "memory-synth" ? "合成中" : "从微信脉络刷新"}</span>
                </button>
              </div>
            </div>
            <div className="pill-filter-bar" role="group" aria-label="按记忆类型筛选">
              {(
                [
                  ["all", "全部"],
                  ["person", "人物画像"],
                  ["matter", "事项档案"],
                ] as const
              ).map(([key, label]) => (
                <button
                  key={key}
                  type="button"
                  className="pill-filter-btn"
                  aria-pressed={memoryKindFilter === key}
                  onClick={() => props.onMemoryKindFilterChange(key)}
                >
                  {label}
                </button>
              ))}
            </div>
            <div className="search-bar">
              <div className="search-input-wrap">
                <input
                  id="memory-search-input"
                  type="search"
                  className="text-input"
                  placeholder="搜索人名、客户、承诺、金额或人工备注…"
                  value={memoryQuery}
                  onChange={(e) => props.onMemoryQueryChange(e.target.value)}
                  aria-label="检索长期记忆"
                />
              </div>
            </div>
            <details className="entry-details">
              <summary className="entry-summary">
                <span className="field-label">手动新建人物或事项记忆档案</span>
              </summary>
              <form className="form-stack entry-body" onSubmit={props.onCreateMemoryProfile}>
                <div className="inline-form-grid">
                  <div className="select-wrap">
                    <select
                      id="new-mem-kind"
                      className="select-control"
                      aria-label="档案类型"
                      value={props.newMemKind}
                      onChange={(e) =>
                        props.onNewMemKindChange(e.target.value as MemoryEntityKind)
                      }
                    >
                      <option value="person">人物画像</option>
                      <option value="matter">事项档案</option>
                    </select>
                    <IconChevronDown size={16} className="select-chevron" />
                  </div>
                  <input
                    id="new-mem-title"
                    type="text"
                    required
                    aria-label="记忆档案名称"
                    className="text-input"
                    placeholder="名称，如：老陈 / 9-11月财税申报"
                    value={props.newMemTitle}
                    onChange={(e) => props.onNewMemTitleChange(e.target.value)}
                  />
                </div>
                <div className="inline-form-grid">
                  <input
                    id="new-mem-sub"
                    type="text"
                    aria-label="身份或主题标签"
                    className="text-input"
                    placeholder="身份或主题标签（可选）"
                    value={props.newMemSubtitle}
                    onChange={(e) => props.onNewMemSubtitleChange(e.target.value)}
                  />
                  <input
                    id="new-mem-notes"
                    type="text"
                    aria-label="永久备注与偏好禁忌"
                    className="text-input"
                    placeholder="永久备注与偏好禁忌（分身必循）"
                    value={props.newMemNotes}
                    onChange={(e) => props.onNewMemNotesChange(e.target.value)}
                  />
                </div>
                <input
                  id="new-mem-summary"
                  type="text"
                  aria-label="背景或当前进展概括"
                  className="text-input"
                  placeholder="一句话概括背景或当前进展"
                  value={props.newMemSummary}
                  onChange={(e) => props.onNewMemSummaryChange(e.target.value)}
                />
                <div>
                  <button
                    type="submit"
                    className="btn btn-primary btn-compact"
                    disabled={busyAction === "memory-create" || !props.newMemTitle.trim()}
                  >
                    <IconPlus size={16} />
                    <span>{busyAction === "memory-create" ? "保存中" : "存入长期记忆"}</span>
                  </button>
                </div>
              </form>
            </details>
          </section>

          {memoryViewMode === "table" ? (
            <section className="surface-card">
              <MemoryLedgerTable
                profiles={filteredMemoryProfiles}
                onOpenSheet={props.onOpenMemorySheet}
                onRefresh={props.onSynthesizeMemories}
              />
            </section>
          ) : filteredMemoryProfiles.length === 0 ? (
            <section className="surface-card">
              <h3 className="card-title">
                {memoryQuery.trim() || memoryKindFilter !== "all"
                  ? "未找到匹配的记忆档案"
                  : "暂无人物与事项记忆"}
              </h3>
              {memoryQuery.trim() || memoryKindFilter !== "all" ? (
                <button
                  type="button"
                  className="btn btn-compact"
                  onClick={() => {
                    props.onMemoryQueryChange("");
                    props.onMemoryKindFilterChange("all");
                  }}
                >
                  清除筛选条件
                </button>
              ) : (
                <p className="body-copy">点击上方「从微信脉络刷新」自动合成人物与事项档案。</p>
              )}
            </section>
          ) : (
            <>
              <div className={shellMode === "sidecar" ? "primary-column" : "memory-grid"}>
                {visibleMemoryProfiles.map((prof) => {
                const isFamily = prof.circle === "family_inner";
                const noteValue =
                  memoryNoteDrafts[prof.memory_id] !== undefined
                    ? memoryNoteDrafts[prof.memory_id]
                    : prof.manual_notes;
                return (
                  <article
                    key={prof.memory_id}
                    className={`memory-card ${prof.pinned ? "memory-card-pinned" : ""} ${
                      isFamily ? "memory-card-family" : ""
                    }`}
                    data-testid="memory-profile-card"
                  >
                    <div className="card-header">
                      <div className="topbar-row">
                        <span className="tag-badge tag-accent">
                          {prof.kind === "person" ? "人物" : "事项"}
                        </span>
                        <h3 className="card-title">{prof.title}</h3>
                      </div>
                      <div className="topbar-row">
                        {prof.commitments.length > 0 && (
                          <span className="tag-badge">约定 {prof.commitments.length}</span>
                        )}
                        <span className={`tag-badge ${isFamily ? "tag-warning" : ""}`}>
                          {isFamily ? "家人私密锁" : CIRCLE_META[prof.circle].badge}
                        </span>
                      </div>
                    </div>

                    {prof.summary && <p className="body-copy">{prof.summary}</p>}

                    {(prof.conflict_alerts?.length ?? 0) > 0 && (
                      <div className="warning-note" role="alert">
                        {prof.conflict_alerts?.join("；")}
                      </div>
                    )}

                    {prof.key_facts.length > 0 && (
                      <ul className="decision-box" aria-label="核心定版事实">
                        {prof.key_facts.slice(0, 4).map((fact, idx) => (
                          <li key={`${prof.memory_id}-f-${idx}`} className="decision-item">
                            <span className="status-dot" aria-hidden="true" />
                            <span>{fact}</span>
                          </li>
                        ))}
                      </ul>
                    )}

                    {!isFamily && (prof.recent_moments?.length ?? 0) > 0 && (
                      <div className="section-block">
                        <span className="field-label">近期朋友圈动态（破冰参考）</span>
                        <ul className="decision-box">
                          {prof.recent_moments?.slice(0, 2).map((mom, idx) => (
                            <li key={`${prof.memory_id}-mom-${idx}`} className="decision-item">
                              <span className="status-dot" aria-hidden="true" />
                              <span>{mom}</span>
                            </li>
                          ))}
                        </ul>
                      </div>
                    )}

                    <div className="memory-notes-row">
                      <input
                        id={`mem-note-${prof.memory_id}`}
                        type="text"
                        aria-label={`「${prof.title}」的永久备注或偏好`}
                        className="text-input memory-notes-input"
                        placeholder="添加永久备注或偏好（自动刷新永不覆盖）"
                        value={noteValue}
                        onChange={(e) => props.onMemoryNoteDraftChange(prof.memory_id, e.target.value)}
                      />
                      <button
                        type="button"
                        className="btn btn-compact"
                        disabled={busyAction === `memory-save-${prof.memory_id}`}
                        onClick={() => props.onSaveMemoryNote(prof)}
                      >
                        保存备注
                      </button>
                    </div>

                    <div className="card-footer">
                      <button
                        type="button"
                        className="btn btn-primary btn-compact"
                        onClick={() => props.onStartAgentWithMemory(prof)}
                      >
                        带着此记忆吩咐分身
                      </button>
                      {props.onOpenMemorySheet && (
                        <button
                          type="button"
                          className="btn btn-compact"
                          data-testid="open-memory-sheet-btn"
                          onClick={() => props.onOpenMemorySheet?.(prof)}
                        >
                          查看 360 档案
                        </button>
                      )}
                      <ActionOverflowMenu
                        label={`管理记忆 ${prof.title}`}
                        items={[
                          ...(!isFamily &&
                          prof.kind === "person" &&
                          prof.linked_session_ids.length > 0
                            ? [
                                {
                                  id: `mem-mom-${prof.memory_id}`,
                                  label: "刷新朋友圈动态",
                                  disabled: busyAction === `moments-${prof.linked_session_ids[0]}`,
                                  onSelect: () =>
                                    props.onSyncContactMoments(prof.linked_session_ids[0]),
                                },
                              ]
                            : []),
                          {
                            id: `mem-pin-${prof.memory_id}`,
                            label: prof.pinned ? "取消置顶" : "置顶该档案",
                            onSelect: () => props.onSaveMemoryNote(prof, !prof.pinned),
                          },
                          {
                            id: `mem-del-${prof.memory_id}`,
                            label: "删除记忆档案",
                            danger: true,
                            onSelect: () => props.onDeleteMemoryProfile(prof.memory_id),
                          },
                        ]}
                      />
                    </div>
                  </article>
                );
              })}
              </div>
              {remainingMemories > 0 && (
                <div className="topbar-row">
                  <button
                    type="button"
                    className="btn btn-compact"
                    onClick={() => setMemoryLimit((n) => n + DEFAULT_VISIBLE_MEMORIES)}
                  >
                    显示更多（剩余 {remainingMemories} 条）
                  </button>
                </div>
              )}
            </>
          )}
        </>
      )}

      {subView === "materials" && (
        <>
          <section className="surface-card" data-testid="materials-vault-panel">
            <div className="card-header">
              <h2 className="card-title">随手资料库（秒找秒发）</h2>
              <button
                type="button"
                className="btn btn-compact"
                data-testid="sync-favorites-btn"
                disabled={busyAction === "sync-favorites"}
                onClick={props.onSyncWechatFavorites}
              >
                <IconRefresh size={16} />
                <span>{busyAction === "sync-favorites" ? "导入中" : "导入微信收藏"}</span>
              </button>
            </div>
            <search>
              <form
                className="search-bar"
                onSubmit={(e) => {
                  e.preventDefault();
                  props.onSearchMaterials(props.materialQuery);
                }}
              >
                <div className="search-input-wrap">
                  <input
                    id="material-search-input"
                    type="search"
                    aria-label="搜索随手资料"
                    className="text-input"
                    placeholder="按资料名、产品规格、案例或发送场景秒搜…"
                    value={props.materialQuery}
                    aria-busy={props.materialQuery !== deferredMaterialQuery || undefined}
                    onChange={(e) => props.onSearchMaterials(e.target.value)}
                  />
                </div>
                <button type="submit" className="btn">
                  <IconSearch size={16} />
                  <span>查找</span>
                </button>
              </form>
            </search>
          </section>

          <details className="surface-card entry-details">
            <summary className="entry-summary">
              <span className="field-label">登记新资料或扫描本地资料夹</span>
            </summary>
            <div className="entry-body">
              <form className="search-bar" onSubmit={props.onScanMaterialDir}>
                <div className="search-input-wrap">
                  <input
                    id="scan-dir-input"
                    type="text"
                    aria-label="本地资料夹路径"
                    className="text-input mono"
                    placeholder="输入本地资料夹路径一键建索引，例如：~/Documents/对外资料"
                    value={props.scanDirInput}
                    onChange={(e) => props.onScanDirInputChange(e.target.value)}
                  />
                </div>
                <button type="submit" className="btn" disabled={busyAction === "scan-materials"}>
                  <IconFolder size={16} />
                  <span>{busyAction === "scan-materials" ? "扫描中" : "扫描目录"}</span>
                </button>
              </form>

              <form className="form-stack" onSubmit={props.onAddMaterial}>
                <div className="inline-form-grid">
                  <input
                    id="mat-title-input"
                    type="text"
                    required
                    aria-label="资料标题"
                    className="text-input"
                    placeholder="资料标题，如：2026 公司简介与核心案例集"
                    value={props.newMatTitle}
                    onChange={(e) => props.onNewMatTitleChange(e.target.value)}
                  />
                  <div className="select-wrap">
                    <select
                      id="mat-kind-select"
                      className="select-control"
                      aria-label="资料形态"
                      value={props.newMatKind}
                      onChange={(e) => props.onNewMatKindChange(e.target.value as MaterialKind)}
                    >
                      <option value="snippet">常用介绍与回复话术</option>
                      <option value="file">本地文件（PDF / PPT / 图片）</option>
                      <option value="link">在线演示或预约链接</option>
                    </select>
                    <IconChevronDown size={16} className="select-chevron" />
                  </div>
                </div>
                {props.newMatKind === "file" && (
                  <input
                    id="mat-path-input"
                    type="text"
                    aria-label="本地资料文件路径"
                    className="text-input mono"
                    placeholder="/Users/yourname/Documents/company-profile.pdf"
                    value={props.newMatFilePath}
                    onChange={(e) => props.onNewMatFilePathChange(e.target.value)}
                  />
                )}
                <textarea
                  id="mat-content-input"
                  aria-label="配套发送话术或链接内容"
                  className="textarea-input"
                  placeholder="配套发送话术或链接内容"
                  value={props.newMatContent}
                  onChange={(e) => props.onNewMatContentChange(e.target.value)}
                />
                <div className="search-bar">
                  <div className="search-input-wrap">
                    <input
                      id="mat-tags-input"
                      type="text"
                      aria-label="资料匹配关键词"
                      className="text-input"
                      placeholder="匹配关键词：案例 报价 介绍"
                      value={props.newMatTags}
                      onChange={(e) => props.onNewMatTagsChange(e.target.value)}
                    />
                  </div>
                  <button
                    type="submit"
                    className="btn btn-primary btn-compact"
                    disabled={busyAction === "add-material"}
                  >
                    保存资料
                  </button>
                </div>
              </form>
            </div>
          </details>

          {materials.length === 0 ? (
            <section className="surface-card">
              <h3 className="card-title">没有匹配的随手资料</h3>
              <p className="body-copy">可点击「导入微信收藏」或展开上方表单登记常用文档与话术。</p>
            </section>
          ) : (
            materials.map((asset) => (
              <article key={asset.asset_id} className="surface-card" data-testid="material-card">
                <div className="card-header">
                  <h3 className="card-title">{asset.title}</h3>
                  <span className="mono muted-copy">已使用 {asset.use_count} 次</span>
                </div>
                {asset.file_path && <p className="mono muted-copy">{asset.file_path}</p>}
                {asset.content_or_url && <p className="body-copy">{asset.content_or_url}</p>}
                <div className="card-footer">
                  <button
                    type="button"
                    className="btn btn-primary btn-compact"
                    disabled={busyAction === `stage-${asset.asset_id}`}
                    onClick={() =>
                      props.onStageMaterialSend(
                        asset,
                        asset.kind === "file" ? "clipboard_file" : "copy_text",
                      )
                    }
                  >
                    <IconCopy size={16} />
                    <span>{asset.kind === "file" ? "装填文件粘贴" : "复制内容话术"}</span>
                  </button>
                  <ActionOverflowMenu
                    label={`更多操作 ${asset.title}`}
                    items={[
                      ...(asset.kind === "file"
                        ? [
                            {
                              id: `mat-copy-${asset.asset_id}`,
                              label: "仅复制说明话术",
                              onSelect: () => props.onStageMaterialSend(asset, "copy_text"),
                            },
                            {
                              id: `mat-finder-${asset.asset_id}`,
                              label: "在访达中定位",
                              onSelect: () => props.onStageMaterialSend(asset, "reveal_finder"),
                            },
                          ]
                        : []),
                      {
                        id: `mat-del-${asset.asset_id}`,
                        label: "删除该资料",
                        danger: true,
                        onSelect: () => props.onDeleteMaterial(asset.asset_id),
                      },
                    ]}
                  />
                </div>
              </article>
            ))
          )}
        </>
      )}
    </div>
  );
});
