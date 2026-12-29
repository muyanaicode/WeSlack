import { memo, useDeferredValue, useId, type FormEvent, type KeyboardEvent, type ReactElement, type RefObject } from "react";
import { IconCopy, IconSearch } from "../components/Icons";
import { degradationLabel, entryKindLabel, type MemorySubView } from "../lib/formatters";
import { ActionOverflowMenu } from "../ui/Primitives";
import type { AnalysisEntry, HybridSearchResponse, VirtualChannel } from "../types";

export const MemoryDeepAndSearch = memo(function MemoryDeepAndSearch({
  subView,
  entries,
  pasteChat,
  pasteText,
  pasteStatus,
  archiveQuery,
  expandedEntryId,
  copiedDraftKey,
  pasteFormRef,
  pasteTextRef,
  onPasteChatChange,
  onPasteTextChange,
  onAnalyzePaste,
  onPasteKeyDown,
  onArchiveQueryChange,
  onSearchArchiveEntries,
  onToggleEntryExpanded,
  onPromoteEntryTodos,
  onPromoteEntryToMemory,
  onTriggerCrmQuote,
  onDeleteEntry,
  onCopyDraft,
  channels,
  searchChannelId,
  searchQuery,
  searchResult,
  searchInputRef,
  onClearSearchChannel,
  onSearchQueryChange,
  onRunHybridSearch,
  busyAction,
}: {
  subView: MemorySubView;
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
  searchInputRef: RefObject<HTMLInputElement | null>;
  onClearSearchChannel: () => void;
  onSearchQueryChange: (val: string) => void;
  onRunHybridSearch: (e?: FormEvent, overrideChannelId?: string) => void;
  busyAction: string | null;
}): ReactElement {
  const pasteFormTitleId = useId();
  const pasteChatId = useId();
  const pasteTextId = useId();
  const archiveQueryId = useId();
  const deferredArchiveQuery = useDeferredValue(archiveQuery);

  if (subView === "search") {
    return (
      <section className="surface-card">
        <div className="card-header">
          <h2 className="card-title">查找微信原话</h2>
          {searchChannelId && (
            <button type="button" className="btn btn-compact" onClick={onClearSearchChannel}>
              当前仅搜 #
              {channels.find((c) => c.channel_id === searchChannelId)?.display_name ??
                searchChannelId}{" "}
              · 切回全部已选聊天
            </button>
          )}
        </div>
        <form className="search-bar" onSubmit={(e) => onRunHybridSearch(e)}>
          <div className="search-input-wrap">
            <input
              id="hybrid-search-input"
              ref={searchInputRef}
              type="search"
              aria-label="输入要找的人名、内容或时间"
              className="text-input"
              value={searchQuery}
              onChange={(e) => onSearchQueryChange(e.target.value)}
              placeholder="例如：上周张总发的报价、合同截止时间、发票抬头"
            />
          </div>
          <button type="submit" className="btn btn-primary" disabled={busyAction === "search"}>
            <IconSearch size={16} />
            <span>查找原话</span>
          </button>
        </form>

        {searchResult && (
          <>
            <div className="meta-row">
              <span className="muted-copy">
                已查过 {searchResult.total_indexed} 条已选聊天原话（用时 {searchResult.elapsed_ms} 毫秒）
              </span>
            </div>
            {searchResult.hits.length === 0 ? (
              <p className="muted-copy">未找到匹配原话，请尝试更换人名、品类或时间关键词。</p>
            ) : (
              <ul className="form-stack">
                {searchResult.hits.map((hit) => {
                  const degText = degradationLabel(hit.message.degradation);
                  const matchHint =
                    hit.bm25_rank && hit.vector_rank
                      ? "关键词与语义双重命中"
                      : hit.bm25_rank
                        ? "关键词精准命中"
                        : "语义相近命中";
                  return (
                    <li key={hit.message.message_id} className="msg-item">
                      <div className="card-header">
                        <span className="field-label">
                          {hit.message.sender_name}（{hit.message.session_title}）
                        </span>
                        <div className="topbar-row">
                          <span className="tag-badge">{matchHint}</span>
                          <button
                            type="button"
                            className="btn btn-compact"
                            onClick={() =>
                              onCopyDraft(`hit-${hit.message.message_id}`, hit.message.display_text)
                            }
                          >
                            <IconCopy size={16} />
                            <span>
                              {copiedDraftKey === `hit-${hit.message.message_id}` ? "已复制" : "复制"}
                            </span>
                          </button>
                        </div>
                      </div>
                      <p className="body-copy">{hit.matched_snippet}</p>
                      {degText && <span className="tag-badge tag-warning">{degText}</span>}
                    </li>
                  );
                })}
              </ul>
            )}
          </>
        )}
      </section>
    );
  }

  return (
    <>
      <form
        ref={pasteFormRef}
        className="surface-card"
        onSubmit={onAnalyzePaste}
        aria-labelledby={pasteFormTitleId}
      >
        <div className="card-header">
          <h2 id={pasteFormTitleId} className="card-title">
            粘贴文本深析与事实定版
          </h2>
          <span className="muted-copy">议价记录 / 语音转写 / 备忘录</span>
        </div>
        <div className="field-group">
          <label htmlFor={pasteChatId} className="field-label">
            来源标题或群聊名称
          </label>
          <input
            id={pasteChatId}
            name="chat"
            type="text"
            maxLength={200}
            className="text-input"
            placeholder="例如：五金件报价群 / 手机备忘录"
            value={pasteChat}
            onChange={(e) => onPasteChatChange(e.target.value)}
          />
        </div>
        <div className="field-group">
          <label htmlFor={pasteTextId} className="field-label">
            待清洗原始文本
          </label>
          <textarea
            ref={pasteTextRef}
            id={pasteTextId}
            name="text"
            maxLength={12000}
            className="textarea-input"
            placeholder="粘贴多版本报价群记录或语音转文字，按 ⌘⏎ 提取定版事实、拍板依据与冲突风险。"
            value={pasteText}
            onChange={(e) => onPasteTextChange(e.target.value)}
            onKeyDown={onPasteKeyDown}
          />
        </div>
        <div className="topbar-row">
          <button
            type="submit"
            className="btn btn-primary"
            disabled={busyAction === "analyze-paste"}
          >
            {busyAction === "analyze-paste" ? "提取保存中" : "提取事实台账并保存"}
          </button>
          {pasteStatus && (
            <span role="status" aria-live="polite" className="muted-copy">
              {pasteStatus}
            </span>
          )}
        </div>
      </form>

      <section className="surface-card">
        <div className="card-header">
          <h2 className="card-title">本地深析台账记录</h2>
          <span className="mono muted-copy">共 {entries.length} 条</span>
        </div>
        <form
          className="search-bar"
          onSubmit={(e) => {
            e.preventDefault();
            onSearchArchiveEntries(archiveQuery);
          }}
        >
          <div className="search-input-wrap">
            <label htmlFor={archiveQueryId} className="visually-hidden">
              检索本地深析台账
            </label>
            <input
              id={archiveQueryId}
              name="q"
              type="search"
              className="text-input"
              placeholder="按客户、报价版本、金额或责任人检索…"
              value={archiveQuery}
              aria-busy={archiveQuery !== deferredArchiveQuery || undefined}
              onChange={(e) => onArchiveQueryChange(e.target.value)}
            />
          </div>
          <button type="submit" className="btn">
            <IconSearch size={16} />
            <span>筛选</span>
          </button>
        </form>
      </section>

      {entries.map((item) => {
        const dp = item.deep;
        const isOpen = expandedEntryId === item.id;
        return (
          <details
            key={item.id}
            className="surface-card entry-details"
            open={isOpen}
            onToggle={(e) => {
              if (e.currentTarget.open) onToggleEntryExpanded(item.id);
              else if (expandedEntryId === item.id) onToggleEntryExpanded(null);
            }}
          >
            <summary className="entry-summary">
              <div className="card-header">
                <span className="card-title">{item.chat || "未命名业务片段"}</span>
                <span className="mono muted-copy">
                  {item.created_at.replace("T", " ").slice(0, 16)}
                </span>
              </div>
              <div className="meta-row">
                <span className="tag-badge">{entryKindLabel(dp.kind)}</span>
                <span>事实 {dp.facts.length}</span>
                <span>风险 {dp.risks.length}</span>
              </div>
              <span className="entry-gist">{item.summary}</span>
            </summary>
            <div className="entry-body">
              {dp.facts.length > 0 && (
                <ul className="decision-box">
                  {dp.facts.map((fact, idx) => (
                    <li key={`f-${item.id}-${idx}`} className="decision-item">
                      <span className="status-dot" aria-hidden="true" />
                      <span>{fact}</span>
                    </li>
                  ))}
                </ul>
              )}
              {dp.risks.length > 0 && (
                <ul className="decision-box">
                  {dp.risks.map((risk, idx) => (
                    <li key={`r-${item.id}-${idx}`} className="decision-item">
                      <span className="status-dot status-dot-warning" aria-hidden="true" />
                      <span>{risk}</span>
                    </li>
                  ))}
                </ul>
              )}
              {item.drafts.length > 0 && (
                <div className="form-stack">
                  {item.drafts.map((draft, idx) => {
                    const dk = `${item.id}-${idx}`;
                    return (
                      <div key={dk} className="draft-box">
                        <div className="draft-copy">
                          <span className="field-label">{draft.tone}</span>
                          <p className="body-copy">{draft.text}</p>
                        </div>
                        <button
                          type="button"
                          className="btn btn-compact"
                          onClick={() => onCopyDraft(dk, draft.text)}
                        >
                          {copiedDraftKey === dk ? "已复制" : "复制回复"}
                        </button>
                      </div>
                    );
                  })}
                </div>
              )}
              <details className="raw-details">
                <summary className="raw-summary">查看原始粘贴文本</summary>
                <p className="body-copy msg-prewrap raw-pre">{item.raw}</p>
              </details>
              <div className="card-footer">
                <button
                  type="button"
                  className="btn btn-primary btn-compact"
                  disabled={busyAction === `promote-mem-${item.id}`}
                  onClick={() => onPromoteEntryToMemory(item.id)}
                >
                  沉淀至长期记忆
                </button>
                <ActionOverflowMenu
                  label="台账更多操作"
                  items={[
                    ...(item.todos.length > 0
                      ? [
                          {
                            id: `ent-todos-${item.id}`,
                            label: "转入行动待办看板",
                            disabled: busyAction === `promote-${item.id}`,
                            onSelect: () => onPromoteEntryTodos(item.id),
                          },
                        ]
                      : []),
                    {
                      id: `ent-crm-${item.id}`,
                      label: "生成客户报价单",
                      disabled: busyAction === `crm-quote-${item.id}`,
                      onSelect: () => onTriggerCrmQuote(item),
                    },
                    {
                      id: `ent-del-${item.id}`,
                      label: "删除该记录",
                      danger: true,
                      onSelect: () => onDeleteEntry(item.id),
                    },
                  ]}
                />
              </div>
            </div>
          </details>
        );
      })}
    </>
  );
});
