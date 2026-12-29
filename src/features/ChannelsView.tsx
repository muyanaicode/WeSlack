import { memo, useDeferredValue, useMemo, useState, type FormEvent, type ReactElement } from "react";
import { IconChevronDown, IconClose, IconHash, IconLock, IconPlus, IconRefresh, IconSearch, IconUndo } from "../components/Icons";
import { anchorTypeLabel, channelKindLabel, formatClock, formatDateTimeShort, laneMeta, richCardBadgeLabel, TRIAGE_INBOX_CHANNEL_ID, type ChannelSubView, type ShellMode } from "../lib/formatters";
import { ActionOverflowMenu, type OverflowMenuItem } from "../ui/Primitives";
import { MediaPreviewCarousel, SortableChannelList } from "../ui/primitives/index";
import { VoiceClipPlayer } from "../ui/VoiceClipPlayer";
import { applyChannelOrder, buildSpanMediaSlides, DEFAULT_VISIBLE_CHANNELS, loadChannelOrder, saveChannelOrder, sliceChannelsWithActive } from "./channelHelpers";
import { ChannelTodosAndClusters } from "./ChannelTodosAndClusters";
import type {
  ActionTodo,
  AnchorType,
  ChannelBindOp,
  ChatSession,
  CircleTier,
  MessageSpan,
  NormalizedMessage,
  ResolvedSessionMediaItem,
  SessionRoutingMode,
  ThreadClusterCard,
  VaultStatusReport,
  VirtualChannel,
} from "../types";

export const ChannelsView = memo(function ChannelsView(props: {
  shellMode: ShellMode;
  subView: ChannelSubView;
  onSubViewChange: (next: ChannelSubView) => void;
  channels: VirtualChannel[];
  activeChannelId: string;
  channelSpans: MessageSpan[];
  channelTodos: ActionTodo[];
  lastChannelOp: ChannelBindOp | null;
  expandedSpanIds: Set<string>;
  proposalNames: Record<string, string>;
  proposalBindPeople: Record<string, boolean>;
  showCreateChannel: boolean;
  showAddAnchor: boolean;
  channelFilter: string;
  newChannelName: string;
  newChannelDomain: string;
  newAnchorType: AnchorType;
  newAnchorValue: string;
  sessions: ChatSession[];
  activeSessionId: string;
  clusters: ThreadClusterCard[];
  todos: ActionTodo[];
  editingTodoId: string | null;
  editingTodoTitle: string;
  selectedClusterId: string | null;
  contextExpanded: boolean;
  scopedMessages: NormalizedMessage[];
  vaultStatus: VaultStatusReport | null;
  busyAction: string | null;
  sessionMediaCache?: Record<string, ResolvedSessionMediaItem[]>;
  onResolveSessionMedia?: (sessionId: string) => void;
  onSelectChannel: (channelId: string) => void;
  onToggleCreateChannel: () => void;
  onToggleAddAnchor: () => void;
  onChannelFilterChange: (val: string) => void;
  onNewChannelNameChange: (val: string) => void;
  onNewChannelDomainChange: (val: string) => void;
  onCreateChannel: (e: FormEvent<HTMLFormElement>) => void;
  onNewAnchorTypeChange: (val: AnchorType) => void;
  onNewAnchorValueChange: (val: string) => void;
  onAddAnchor: (e: FormEvent<HTMLFormElement>) => void;
  onDeleteAnchor: (anchorId: string) => void;
  onConfirmProposedChannel: (span: MessageSpan) => void;
  onProposalNameChange: (spanId: string, val: string) => void;
  onProposalBindPeopleChange: (spanId: string, checked: boolean) => void;
  onAssignSpanChannel: (span: MessageSpan, targetChannelId: string, learn: boolean) => void;
  onSplitSpan: (spanId: string, splitAtMessageId: string) => void;
  onToggleSpanExpanded: (spanId: string) => void;
  onUndoChannelOp: () => void;
  onRebuildChannels: () => void;
  onMuteChannel: (channelId: string) => void;
  onSearchInChannel: (channelId: string) => void;
  onCreateAgentChat: (sessionId: string, channelId: string, spanId?: string) => void;
  onTranscribeVoiceMessage: (messageId: string) => void;
  onExtractImageText: (messageId: string) => void;
  onSelectSession: (sessionId: string) => void;
  onSetSessionCircle: (sessionId: string, circle: CircleTier) => void;
  onSetSessionRouting: (sessionId: string, mode: SessionRoutingMode) => void;
  onSyncVaultSessions: () => void;
  onSyncBeeperSessions: () => void;
  onSyncBeeperHistory: () => void;
  onSyncVaultHistory: () => void;
  onRefreshClusters: () => void;
  onLocateClusterContext: (card: ThreadClusterCard) => void;
  onCloseContextDrawer: () => void;
  onSyncInsight: (kind: "topic" | "action", id: string, preview: string) => void;
  onToggleTodo: (todo: ActionTodo) => void;
  onStartEditTodo: (todo: ActionTodo) => void;
  onEditTodoTitleChange: (val: string) => void;
  onSaveTodoTitle: (todoId: string) => void;
  onCancelEditTodo: () => void;
  onDeleteTodo: (todoId: string) => void;
  onPushTodo: (todoId: string, target: "feishu" | "notion" | "wecom" | "dingtalk") => void;
  onExportTodoIcs: (todoId: string) => void;
}): ReactElement {
  const {
    shellMode, subView, onSubViewChange, channels, activeChannelId, channelSpans, channelTodos,
    lastChannelOp, expandedSpanIds, proposalNames, proposalBindPeople, showCreateChannel,
    showAddAnchor, channelFilter, newChannelName, newChannelDomain, newAnchorType, newAnchorValue,
    sessions, activeSessionId, clusters, todos, busyAction, sessionMediaCache = {},
  } = props;

  const deferredChannelFilter = useDeferredValue(channelFilter);
  const [channelOrder, setChannelOrder] = useState<string[]>(() => loadChannelOrder());
  const [channelLimit, setChannelLimit] = useState(DEFAULT_VISIBLE_CHANNELS);
  const [rawSessionsOpen, setRawSessionsOpen] = useState(false);

  const activeChannel = useMemo(() => channels.find((c) => c.channel_id === activeChannelId) ?? null, [channels, activeChannelId]);
  const activeSession = useMemo(() => sessions.find((s) => s.session_id === activeSessionId) ?? null, [sessions, activeSessionId]);
  const triageChannel = useMemo(() => channels.find((c) => c.channel_id === TRIAGE_INBOX_CHANNEL_ID) ?? null, [channels]);
  const businessChannels = useMemo(
    () => channels.filter((c) => c.channel_id !== TRIAGE_INBOX_CHANNEL_ID && c.kind !== "family_private"),
    [channels],
  );
  const { customerChannels, partnerChannels, radarChannels, familyChannels } = useMemo(() => {
    const q = deferredChannelFilter.trim().toLowerCase();
    const match = (ch: VirtualChannel) =>
      !q || ch.display_name.toLowerCase().includes(q) || (ch.primary_domain?.toLowerCase().includes(q) ?? false) || ch.anchors.some((a) => a.anchor_value.toLowerCase().includes(q));
    return {
      customerChannels: applyChannelOrder(channels.filter((c) => c.kind === "customer_deal" && match(c)), channelOrder),
      partnerChannels: channels.filter((c) => c.kind === "partner_ops" && match(c)),
      radarChannels: channels.filter((c) => c.kind === "topic_radar" && match(c)),
      familyChannels: channels.filter((c) => c.kind === "family_private" && match(c)),
    };
  }, [channels, deferredChannelFilter, channelOrder]);
  const mobileChannelOptions = useMemo(() => sliceChannelsWithActive(channels, DEFAULT_VISIBLE_CHANNELS, activeChannelId).visible, [channels, activeChannelId]);

  return (
    <div className="primary-column">
      <div className="subview-bar">
        <div className="pill-filter-bar" role="group" aria-label="频道与脉络子视图">
          <button
            type="button"
            className="pill-filter-btn"
            data-testid="subtab-channels-stream"
            aria-pressed={subView === "stream"}
            onClick={() => onSubViewChange("stream")}
          >
            对话脉络（{channels.length}）
          </button>
          <button
            type="button"
            className="pill-filter-btn"
            data-testid="subtab-channels-todos"
            aria-pressed={subView === "todos"}
            onClick={() => onSubViewChange("todos")}
          >
            行动待办（{todos.filter((t) => !t.completed).length}）
          </button>
          <button
            type="button"
            className="pill-filter-btn"
            data-testid="subtab-channels-clusters"
            aria-pressed={subView === "clusters"}
            onClick={() => onSubViewChange("clusters")}
          >
            话题折叠（{clusters.length}）
          </button>
        </div>
        {shellMode === "studio" && (
          <span className="muted-copy">支持合并转发深层展开、离线语音转写与端侧图片识字</span>
        )}
      </div>

      {subView !== "stream" ? (
        <ChannelTodosAndClusters
          subView={subView}
          onSubViewChange={onSubViewChange}
          sessions={sessions}
          activeSessionId={activeSessionId}
          clusters={clusters}
          todos={todos}
          editingTodoId={props.editingTodoId}
          editingTodoTitle={props.editingTodoTitle}
          selectedClusterId={props.selectedClusterId}
          contextExpanded={props.contextExpanded}
          scopedMessages={props.scopedMessages}
          vaultStatus={props.vaultStatus}
          busyAction={busyAction}
          onSelectSession={props.onSelectSession}
          onSetSessionCircle={props.onSetSessionCircle}
          onSyncVaultSessions={props.onSyncVaultSessions}
          onSyncBeeperSessions={props.onSyncBeeperSessions}
          onSyncBeeperHistory={props.onSyncBeeperHistory}
          onSyncVaultHistory={props.onSyncVaultHistory}
          onRefreshClusters={props.onRefreshClusters}
          onLocateClusterContext={props.onLocateClusterContext}
          onCloseContextDrawer={props.onCloseContextDrawer}
          onSyncInsight={props.onSyncInsight}
          onToggleTodo={props.onToggleTodo}
          onStartEditTodo={props.onStartEditTodo}
          onEditTodoTitleChange={props.onEditTodoTitleChange}
          onSaveTodoTitle={props.onSaveTodoTitle}
          onCancelEditTodo={props.onCancelEditTodo}
          onDeleteTodo={props.onDeleteTodo}
          onPushTodo={props.onPushTodo}
          onExportTodoIcs={props.onExportTodoIcs}
        />
      ) : (
        <section
          className={shellMode === "sidecar" ? "primary-column" : "channel-workspace-grid"}
          data-testid="channels-workspace"
        >
          <div className={shellMode === "sidecar" ? "surface-card" : "channel-mobile-bar surface-card"}>
            <div className="card-header">
              <span className="field-label">微信话题整理</span>
              <div className="topbar-row">
                {triageChannel && (
                  <button
                    type="button"
                    className={`btn btn-compact ${activeChannelId === TRIAGE_INBOX_CHANNEL_ID ? "btn-primary" : ""}`}
                    onClick={() => props.onSelectChannel(TRIAGE_INBOX_CHANNEL_ID)}
                  >
                    <span>#待整理</span>
                    <span className="count-pill">{triageChannel.span_count}</span>
                  </button>
                )}
                <ActionOverflowMenu
                  label="频道管理操作"
                  items={[
                    {
                      id: "mob-rebuild",
                      label: "重算全部频道",
                      disabled: busyAction === "rebuild-channels",
                      onSelect: props.onRebuildChannels,
                    },
                    {
                      id: "mob-mute",
                      label: "不再关注此频道",
                      disabled: !activeChannelId,
                      onSelect: () => activeChannelId && props.onMuteChannel(activeChannelId),
                    },
                  ]}
                />
              </div>
            </div>
            <div className="select-wrap">
              <label htmlFor="mobile-channel-select" className="visually-hidden">
                切换虚拟频道
              </label>
              <select
                id="mobile-channel-select"
                className="select-control"
                value={activeChannelId}
                onChange={(e) => props.onSelectChannel(e.target.value)}
              >
                {mobileChannelOptions.map((ch) => (
                  <option key={ch.channel_id} value={ch.channel_id}>
                    #{ch.display_name}（{ch.span_count} 段）
                  </option>
                ))}
              </select>
              <IconChevronDown size={16} className="select-chevron" />
            </div>
          </div>

          {shellMode === "studio" && (
            <aside className="channel-rail-desktop surface-card" aria-label="虚拟话题频道目录">
              <div className="card-header">
                <span className="field-label">跨会话话题频道</span>
                <button
                  type="button"
                  className="btn btn-compact"
                  onClick={props.onToggleCreateChannel}
                >
                  {showCreateChannel ? (
                    <span>收起</span>
                  ) : (
                    <>
                      <IconPlus size={16} />
                      <span>新建</span>
                    </>
                  )}
                </button>
              </div>
              <input
                id="channel-quick-filter"
                type="search"
                className="text-input channel-filter-input"
                placeholder="筛选 #频道、域名或联系人…"
                value={channelFilter}
                onChange={(e) => props.onChannelFilterChange(e.target.value)}
                aria-label="筛选话题频道"
              />
              {showCreateChannel && (
                <form className="form-stack" onSubmit={props.onCreateChannel}>
                  <input
                    id="new-channel-name"
                    type="text"
                    required
                    aria-label="新频道名称"
                    className="text-input"
                    placeholder="客户/项目频道名，如 枣阳军创"
                    value={newChannelName}
                    onChange={(e) => props.onNewChannelNameChange(e.target.value)}
                  />
                  <input
                    id="new-channel-domain"
                    type="text"
                    aria-label="新频道关联主域名"
                    className="text-input"
                    placeholder="主域名（可选），如 zyjcxs.com"
                    value={newChannelDomain}
                    onChange={(e) => props.onNewChannelDomainChange(e.target.value)}
                  />
                  <button
                    type="submit"
                    className="btn btn-primary btn-compact"
                    disabled={busyAction === "create-channel"}
                  >
                    {busyAction === "create-channel" ? "建档回扫中" : "建档并自动回扫"}
                  </button>
                </form>
              )}

              {triageChannel && (
                <div className="channel-rail-group">
                  <span className="channel-rail-heading">新线索分诊</span>
                  <button
                    type="button"
                    data-testid="channel-nav-triage"
                    className={`channel-nav-item ${
                      activeChannelId === TRIAGE_INBOX_CHANNEL_ID
                        ? "channel-nav-item-active"
                        : triageChannel.span_count > 0
                          ? "channel-nav-triage"
                          : ""
                    }`}
                    onClick={() => props.onSelectChannel(TRIAGE_INBOX_CHANNEL_ID)}
                  >
                    <span className="channel-nav-label">
                      <IconHash size={16} />
                      <span>{triageChannel.display_name}</span>
                    </span>
                    <span className="count-pill">{triageChannel.span_count}</span>
                  </button>
                </div>
              )}

              {(
                [
                  ["客户与商机", customerChannels, false],
                  ["伙伴与协同", partnerChannels, false],
                  ["机会雷达", radarChannels, false],
                  ["家人与至亲", familyChannels, true],
                ] as const
              ).map(([heading, list, isLock]) => {
                if (list.length === 0) return null;
                const { visible, remaining } = sliceChannelsWithActive(list, channelLimit, activeChannelId);
                return (
                  <div key={heading} className="channel-rail-group">
                    <span className="channel-rail-heading">{heading}</span>
                    {heading === "客户与商机" && visible.length > 1 ? (
                      <SortableChannelList
                        items={visible.map((ch) => ({ id: ch.channel_id, label: ch.display_name, ch }))}
                        ariaLabel="客户频道置顶排序"
                        onReorder={(ids) => {
                          const nextIds = [...ids, ...list.slice(visible.length).map((c) => c.channel_id)];
                          setChannelOrder(nextIds);
                          saveChannelOrder(nextIds);
                        }}
                        renderItem={({ ch }) => (
                          <button type="button" data-testid={`channel-nav-${ch.channel_id}`} className={`channel-nav-item ${activeChannelId === ch.channel_id ? "channel-nav-item-active" : ""}`} onClick={() => props.onSelectChannel(ch.channel_id)}>
                            <span className="channel-nav-label"><IconHash size={16} /><span>{ch.display_name}</span></span>
                            <span className="count-pill">{ch.span_count}</span>
                          </button>
                        )}
                      />
                    ) : visible.map((ch) => (
                      <button key={ch.channel_id} type="button" data-testid={`channel-nav-${ch.channel_id}`} className={`channel-nav-item ${activeChannelId === ch.channel_id ? "channel-nav-item-active" : ""}`} onClick={() => props.onSelectChannel(ch.channel_id)}>
                        <span className="channel-nav-label">{isLock ? <IconLock size={16} /> : <IconHash size={16} />}<span>{ch.display_name}</span></span>
                        <span className="count-pill">{ch.span_count}</span>
                      </button>
                    ))}
                    {remaining > 0 && (
                      <button type="button" className="btn btn-compact" onClick={() => setChannelLimit((n) => n + DEFAULT_VISIBLE_CHANNELS)}>
                        显示更多（剩余 {remaining} 条）
                      </button>
                    )}
                  </div>
                );
              })}

              <details className="raw-details" onToggle={(e) => setRawSessionsOpen(e.currentTarget.open)}>
                <summary className="raw-summary">原始微信会话与路由（{sessions.length}）</summary>
                {rawSessionsOpen && (
                <div className="form-stack">
                  <div className="select-wrap">
                    <select
                      id="rail-raw-session-select"
                      className="select-control"
                      value={activeSessionId}
                      aria-label="选择原始微信会话"
                      onChange={(e) => props.onSelectSession(e.target.value)}
                    >
                      <option value="">选择原始会话…</option>
                      {sessions.map((s) => (
                        <option key={`rail-raw-${s.session_id}`} value={s.session_id}>
                          {s.title}（{s.whitelisted ? `${s.message_count} 条` : "未授权"}）
                        </option>
                      ))}
                    </select>
                    <IconChevronDown size={16} className="select-chevron" />
                  </div>
                  {activeSession && (
                    <div className="select-wrap">
                      <select
                        id="rail-routing-mode"
                        className="select-control"
                        value={activeSession.routing_mode ?? "auto"}
                        aria-label="设置频道路由模式"
                        disabled={busyAction === `routing-${activeSession.session_id}`}
                        onChange={(e) =>
                          props.onSetSessionRouting(
                            activeSession.session_id,
                            e.target.value as SessionRoutingMode,
                          )
                        }
                      >
                        <option value="auto">归类方式：自动识别</option>
                        <option value="dedicated">归类方式：专群归入同一项目</option>
                        <option value="multiplexed_hub">归类方式：按不同客户自动拆开</option>
                        <option value="radar_pool">归类方式：行业群静默关注</option>
                        <option value="family_locked">归类方式：家人私密仅留本机</option>
                      </select>
                      <IconChevronDown size={16} className="select-chevron" />
                    </div>
                  )}
                </div>
                )}
              </details>
            </aside>
          )}

          <div className="primary-column">
            {lastChannelOp && (
              <div className="undo-bar" data-testid="channel-undo-bar">
                <span className="body-copy">
                  最近操作：
                  {lastChannelOp.op_kind === "confirm_proposed_channel"
                    ? "一键建档并归位"
                    : lastChannelOp.op_kind === "split_span"
                      ? "拆出独立对话"
                      : "手动改绑频道"}
                </span>
                <button
                  type="button"
                  className="btn btn-compact"
                  data-testid="undo-channel-op-btn"
                  disabled={busyAction === "undo-channel-op"}
                  onClick={props.onUndoChannelOp}
                >
                  <IconUndo size={16} />
                  <span>{busyAction === "undo-channel-op" ? "撤销中" : "撤销"}</span>
                </button>
              </div>
            )}

            {activeChannel ? (
              <article className="surface-card" data-testid="active-channel-header">
                <div className="card-header">
                  <div className="topbar-row">
                    <h2 className="card-title channel-title-inline">
                      {activeChannel.kind === "family_private" ? (
                        <IconLock size={16} />
                      ) : (
                        <IconHash size={16} />
                      )}
                      <span>{activeChannel.display_name}</span>
                    </h2>
                    <span className="tag-badge">{channelKindLabel(activeChannel.kind)}</span>
                    {activeChannel.primary_domain && (
                      <span className="mono tag-badge tag-accent">
                        {activeChannel.primary_domain}
                      </span>
                    )}
                  </div>
                  <div className="topbar-row">
                    <button
                      type="button"
                      className="btn btn-compact"
                      onClick={() => props.onSearchInChannel(activeChannel.channel_id)}
                    >
                      <IconSearch size={16} />
                      <span>频道内搜</span>
                    </button>
                    <button
                      type="button"
                      className="btn btn-compact"
                      disabled={busyAction === "rebuild-channels"}
                      onClick={props.onRebuildChannels}
                    >
                      <IconRefresh size={16} />
                      <span>{busyAction === "rebuild-channels" ? "重算中" : "重算"}</span>
                    </button>
                  </div>
                </div>

                {activeChannel.kind !== "triage_inbox" &&
                  activeChannel.kind !== "family_private" && (
                    <div className="anchor-chip-list">
                      {activeChannel.anchors.map((anc) => (
                        <span key={anc.anchor_id} className="anchor-chip">
                          <span>
                            {anchorTypeLabel(anc.anchor_type)}：{anc.anchor_value}
                          </span>
                          <button
                            type="button"
                            className="anchor-chip-remove"
                            aria-label={`移除归类词 ${anc.anchor_value}`}
                            onClick={() => props.onDeleteAnchor(anc.anchor_id)}
                          >
                            <IconClose size={16} />
                          </button>
                        </span>
                      ))}
                      <button
                        type="button"
                        className="anchor-add-toggle"
                        onClick={props.onToggleAddAnchor}
                      >
                        <IconPlus size={16} />
                        <span>{showAddAnchor ? "收起" : "添加归类词"}</span>
                      </button>
                    </div>
                  )}

                {showAddAnchor && (
                  <form className="search-bar" onSubmit={props.onAddAnchor}>
                    <div className="select-wrap">
                      <select
                        id="anchor-type-select"
                        className="select-control"
                        aria-label="归类词类型"
                        value={newAnchorType}
                        onChange={(e) => props.onNewAnchorTypeChange(e.target.value as AnchorType)}
                      >
                        <option value="domain">企业域名</option>
                        <option value="company_name">企业简称</option>
                        <option value="external_person">外部联系人</option>
                        <option value="file_prefix">文件前缀</option>
                      </select>
                      <IconChevronDown size={16} className="select-chevron" />
                    </div>
                    <div className="search-input-wrap">
                      <input
                        id="anchor-value-input"
                        type="text"
                        aria-label="关键词内容"
                        className="text-input"
                        placeholder="例如：zyjcxs.com / Grace Qian"
                        value={newAnchorValue}
                        onChange={(e) => props.onNewAnchorValueChange(e.target.value)}
                      />
                    </div>
                    <button
                      type="submit"
                      className="btn btn-compact"
                      disabled={busyAction === "add-anchor"}
                    >
                      添加
                    </button>
                  </form>
                )}

                {channelTodos.length > 0 && (
                  <details className="raw-details">
                    <summary className="raw-summary">
                      本频道关联待办（{channelTodos.length} 条）
                    </summary>
                    <ul className="decision-box">
                      {channelTodos.map((td) => (
                        <li key={td.todo_id} className="decision-item">
                          <span className="status-dot" aria-hidden="true" />
                          <span>
                            {td.title}
                            {td.due_hint ? `（${td.due_hint}）` : ""}
                          </span>
                        </li>
                      ))}
                    </ul>
                  </details>
                )}
              </article>
            ) : (
              <section className="surface-card">
                <h2 className="card-title">尚未生成虚拟话题频道</h2>
                <p className="body-copy">请先在设置中授权白名单会话，或点击重算频道。</p>
              </section>
            )}

            {activeChannel && channelSpans.length === 0 ? (
              <section className="surface-card">
                <h3 className="card-title">
                  {activeChannel.kind === "triage_inbox"
                    ? "待归属收件箱已清空"
                    : `频道 #${activeChannel.display_name} 暂无已聚合的对话片段`}
                </h3>
                <p className="body-copy">新消息命中本频道锚点后将自动归位呈现。</p>
              </section>
            ) : (
              channelSpans.map((span) => {
                const lane = laneMeta(span.visibility_lane);
                const isExpanded = expandedSpanIds.has(span.span_id);
                const proposal = span.proposed_channel;
                const isFamilySpan = activeChannel?.kind === "family_private";
                const allowedTargets = isFamilySpan
                  ? familyChannels.filter((c) => c.channel_id !== span.channel_id)
                  : businessChannels.filter((c) => c.channel_id !== span.channel_id);

                const spanOverflowItems: OverflowMenuItem[] = [];
                if (activeChannel?.kind === "triage_inbox") {
                  for (const cand of span.candidate_channels
                    .filter((c) => c.channel_id !== span.channel_id)
                    .slice(0, 3)) {
                    spanOverflowItems.push({
                      id: `${span.span_id}-q-${cand.channel_id}`,
                      label: `快速归入 #${cand.display_name}`,
                      onSelect: () => props.onAssignSpanChannel(span, cand.channel_id, true),
                    });
                  }
                }
                for (const target of allowedTargets.slice(0, 8)) {
                  spanOverflowItems.push({
                    id: `${span.span_id}-move-${target.channel_id}`,
                    label: `改绑到 #${target.display_name}`,
                    onSelect: () => props.onAssignSpanChannel(span, target.channel_id, true),
                  });
                }

                return (
                  <article
                    key={span.span_id}
                    className={`surface-card ${lane.cardClass}`}
                    data-testid="channel-span-card"
                  >
                    <div className="card-header">
                      <h3 className="card-title">{span.topic_headline}</h3>
                      <div className="meta-row">
                        <span className={`tag-badge ${lane.badgeClass}`}>{lane.label}</span>
                        <span className="tag-badge">{span.session_title}</span>
                        <span className="mono muted-copy">
                          {formatDateTimeShort(span.start_ts)} · {span.message_count} 条
                        </span>
                      </div>
                    </div>

                    {proposal && (
                      <div className="proposal-box" data-testid="proposed-channel-box">
                        <div className="card-header">
                          <span className="field-label">发现未建档企业线索 · 确认后一键建档</span>
                          <span className="mono tag-badge tag-accent">
                            {proposal.primary_domain}
                          </span>
                        </div>
                        <div className="search-bar">
                          <div className="search-input-wrap">
                            <input
                              id={`prop-name-${span.span_id}`}
                              type="text"
                              aria-label="建议新建频道名称"
                              className="text-input"
                              value={proposalNames[span.span_id] ?? proposal.suggested_name}
                              onChange={(e) =>
                                props.onProposalNameChange(span.span_id, e.target.value)
                              }
                            />
                          </div>
                          <button
                            type="button"
                            className="btn btn-primary btn-compact"
                            data-testid="confirm-proposed-channel-btn"
                            disabled={busyAction === `confirm-prop-${span.span_id}`}
                            onClick={() => props.onConfirmProposedChannel(span)}
                          >
                            {busyAction === `confirm-prop-${span.span_id}`
                              ? "建档中"
                              : "一键建档并归位"}
                          </button>
                        </div>
                        {proposal.candidate_people.length > 0 && (
                          <label className="checkbox-label">
                            <input
                              type="checkbox"
                              className="checkbox-input"
                              checked={proposalBindPeople[span.span_id] ?? true}
                              onChange={(e) =>
                                props.onProposalBindPeopleChange(span.span_id, e.target.checked)
                              }
                            />
                            <span>
                              同时绑定联系人 {proposal.candidate_people.join("、")}
                            </span>
                          </label>
                        )}
                      </div>
                    )}

                    {!isExpanded ? (
                      <ul className="decision-box">
                        {span.preview_lines.map((line, idx) => (
                          <li key={`${span.span_id}-pre-${idx}`} className="decision-item">
                            <span className="status-dot" aria-hidden="true" />
                            <span>{line}</span>
                          </li>
                        ))}
                      </ul>
                    ) : (
                      <div className="span-msg-list">
                        {buildSpanMediaSlides(span).length > 0 && (
                          <MediaPreviewCarousel slides={buildSpanMediaSlides(span)} ariaLabel="本段媒体与文件预览" />
                        )}
                        {span.messages.map((msg, idx) => {
                          const richBadge = richCardBadgeLabel(msg.display_text);
                          return (
                            <div key={msg.message_id} className="span-msg-row">
                              <div className="span-msg-body">
                                <span className="field-label">{msg.sender_name}</span>{" "}
                                <span className="mono muted-copy">
                                  {formatClock(msg.timestamp)}
                                </span>
                                {richBadge && (
                                  <>
                                    {" "}
                                    <span className="tag-badge tag-accent">{richBadge}</span>
                                  </>
                                )}
                                {msg.msg_type === "voice" || msg.degradation === "voice_untranscribed" ? (() => {
                                  const mediaHit = sessionMediaCache[span.session_id]?.find((m) => m.message_id === msg.message_id);
                                  return (
                                    <VoiceClipPlayer
                                      messageId={msg.message_id}
                                      durationMs={mediaHit?.duration_ms ?? 0}
                                      audioSrc={mediaHit?.audio_url ?? null}
                                      transcript={msg.degradation === "voice_untranscribed" ? "" : msg.display_text}
                                      transcribing={busyAction === `voice-${msg.message_id}`}
                                      onRequestTranscribe={msg.degradation === "voice_untranscribed" ? () => props.onTranscribeVoiceMessage(msg.message_id) : undefined}
                                    />
                                  );
                                })() : (
                                  <p className="body-copy msg-prewrap">{msg.display_text}</p>
                                )}
                              </div>
                              {(msg.msg_type === "image" ||
                                msg.degradation === "image_encrypted") && (
                                <button
                                  type="button"
                                  className="btn btn-compact"
                                  disabled={busyAction === `ocr-${msg.message_id}`}
                                  onClick={() => props.onExtractImageText(msg.message_id)}
                                >
                                  {busyAction === `ocr-${msg.message_id}` ? "识图中" : "提取图文字"}
                                </button>
                              )}
                              {idx >= 1 && !isFamilySpan && (
                                <button
                                  type="button"
                                  className="btn btn-compact"
                                  disabled={busyAction === `split-${msg.message_id}`}
                                  onClick={() => props.onSplitSpan(span.span_id, msg.message_id)}
                                >
                                  从本句拆分
                                </button>
                              )}
                            </div>
                          );
                        })}
                      </div>
                    )}

                    <div className="card-footer">
                      {!isFamilySpan && (
                        <button
                          type="button"
                          className="btn btn-primary btn-compact"
                          data-testid="span-handoff-agent"
                          disabled={busyAction === "agent-chat-create"}
                          onClick={() =>
                            props.onCreateAgentChat(
                              span.session_id,
                              activeChannel?.channel_id ?? "",
                              span.span_id,
                            )
                          }
                        >
                          交给分身办
                        </button>
                      )}
                      <button
                        type="button"
                        className="btn btn-compact"
                        onClick={() => {
                          if (!isExpanded && props.onResolveSessionMedia && !sessionMediaCache[span.session_id] && span.messages.some((m) => m.msg_type === "voice" || m.msg_type === "image")) {
                            props.onResolveSessionMedia(span.session_id);
                          }
                          props.onToggleSpanExpanded(span.span_id);
                        }}
                      >
                        {isExpanded ? "收起原话" : `展开 ${span.message_count} 条原话`}
                      </button>
                      <ActionOverflowMenu label="归位与改绑频道" items={spanOverflowItems} />
                    </div>
                  </article>
                );
              })
            )}
          </div>
        </section>
      )}
    </div>
  );
});
