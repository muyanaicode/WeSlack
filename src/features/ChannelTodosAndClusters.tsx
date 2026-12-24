import { memo, type ReactElement } from "react";
import { IconChevronDown } from "../components/Icons";
import {
  categoryLabel,
  CIRCLE_META,
  degradationLabel,
  formatClock,
  type ChannelSubView,
} from "../lib/formatters";
import { ActionOverflowMenu } from "../ui/Primitives";
import type {
  ActionTodo,
  ChatSession,
  CircleTier,
  NormalizedMessage,
  ThreadClusterCard,
  VaultStatusReport,
} from "../types";

export const ChannelTodosAndClusters = memo(function ChannelTodosAndClusters({
  subView,
  onSubViewChange,
  sessions,
  activeSessionId,
  clusters,
  todos,
  editingTodoId,
  editingTodoTitle,
  selectedClusterId,
  contextExpanded,
  scopedMessages,
  vaultStatus,
  busyAction,
  onSelectSession,
  onSetSessionCircle,
  onSyncVaultSessions,
  onSyncBeeperSessions,
  onSyncBeeperHistory,
  onSyncVaultHistory,
  onRefreshClusters,
  onLocateClusterContext,
  onCloseContextDrawer,
  onSyncInsight,
  onToggleTodo,
  onStartEditTodo,
  onEditTodoTitleChange,
  onSaveTodoTitle,
  onCancelEditTodo,
  onDeleteTodo,
  onPushTodo,
  onExportTodoIcs,
}: {
  subView: ChannelSubView;
  onSubViewChange: (next: ChannelSubView) => void;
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
  onSelectSession: (sessionId: string) => void;
  onSetSessionCircle: (sessionId: string, circle: CircleTier) => void;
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
  const activeSession = sessions.find((s) => s.session_id === activeSessionId) ?? null;
  const showContextDrawer = subView === "clusters" && contextExpanded;

  const sessionBar = (
    <section className="surface-card">
      <div className="session-bar">
        <div className="select-wrap">
          <label htmlFor="session-select" className="visually-hidden">
            选择关注会话
          </label>
          <select
            id="session-select"
            className="select-control"
            value={activeSessionId}
            onChange={(e) => onSelectSession(e.target.value)}
          >
            <option value="">选择需要查看的微信会话</option>
            {sessions.map((s) => (
              <option key={s.session_id} value={s.session_id}>
                {s.session_id.startsWith("beeper:")
                  ? "Beeper · "
                  : s.session_id === "paste-archive"
                    ? "深析 · "
                    : "微信 · "}
                {s.title}（{CIRCLE_META[s.circle ?? "customer_delivery"].badge} ·{" "}
                {s.whitelisted ? `${s.message_count} 条` : "未授权"}）
              </option>
            ))}
          </select>
          <IconChevronDown size={16} className="select-chevron" />
        </div>
        {activeSession && (
          <div className="select-wrap circle-select-wrap">
            <label htmlFor="circle-select" className="visually-hidden">
              切换该会话关系圈层
            </label>
            <select
              id="circle-select"
              className="select-control"
              value={activeSession.circle ?? "customer_delivery"}
              disabled={busyAction === "set-circle"}
              onChange={(e) =>
                onSetSessionCircle(activeSession.session_id, e.target.value as CircleTier)
              }
            >
              <option value="family_inner">圈层：家人与至亲（本机私密锁）</option>
              <option value="customer_delivery">圈层：接单与客户服务</option>
              <option value="prospect_followup">圈层：商机推进跟进</option>
              <option value="network_nurture">圈层：好友与人脉维护</option>
              <option value="community_radar">圈层：行业社群机会雷达</option>
            </select>
            <IconChevronDown size={16} className="select-chevron" />
          </div>
        )}
        <ActionOverflowMenu
          label="会话同步与来源操作"
          items={[
            ...(subView === "clusters"
              ? [
                  {
                    id: "sync-clusters",
                    label: busyAction === "refresh" ? "折叠中…" : "刷新话题聚类",
                    disabled: !activeSessionId || busyAction === "refresh",
                    onSelect: onRefreshClusters,
                  },
                ]
              : []),
            ...(vaultStatus?.vault_ready
              ? [
                  {
                    id: "sync-vault-sess",
                    label: "导入本机微信会话",
                    disabled: busyAction === "vault-sessions",
                    onSelect: onSyncVaultSessions,
                  },
                ]
              : []),
            {
              id: "sync-beeper",
              label: "接入本机 Beeper 会话",
              disabled: busyAction === "beeper-sessions",
              onSelect: onSyncBeeperSessions,
            },
            ...(activeSessionId.startsWith("beeper:")
              ? [
                  {
                    id: "sync-beeper-hist",
                    label: "同步当前 Beeper 历史",
                    disabled: busyAction === "beeper-history",
                    onSelect: onSyncBeeperHistory,
                  },
                ]
              : []),
          ]}
        />
      </div>
    </section>
  );

  return (
    <div className={showContextDrawer ? "workspace-split" : "primary-column"}>
      <div className="primary-column">
        {sessionBar}
        {subView === "todos" &&
          (todos.length === 0 ? (
            <section className="surface-card">
              <h3 className="card-title">暂无待跟进行动项</h3>
              <p className="body-copy">
                包含报价金额、时间节点、交付承诺或点名提及的消息会自动生成待办条目。
              </p>
            </section>
          ) : (
            todos.map((todo) => (
              <article key={todo.todo_id} className="surface-card" data-testid="todo-card">
                <div className="todo-row">
                  <label className="checkbox-label">
                    <input
                      type="checkbox"
                      className="checkbox-input"
                      checked={todo.completed}
                      onChange={() => onToggleTodo(todo)}
                      aria-label={`标记完成：${todo.title}`}
                    />
                    <span className="visually-hidden">完成状态</span>
                  </label>
                  <div className="todo-main">
                    {editingTodoId === todo.todo_id ? (
                      <div className="topbar-row">
                        <input
                          type="text"
                          className="text-input"
                          value={editingTodoTitle}
                          onChange={(e) => onEditTodoTitleChange(e.target.value)}
                          aria-label="编辑待办标题"
                        />
                        <button
                          type="button"
                          className="btn btn-primary btn-compact"
                          onClick={() => onSaveTodoTitle(todo.todo_id)}
                        >
                          保存
                        </button>
                        <button
                          type="button"
                          className="btn btn-compact"
                          onClick={onCancelEditTodo}
                        >
                          取消
                        </button>
                      </div>
                    ) : (
                      <p className={`body-copy ${todo.completed ? "todo-done-text" : ""}`}>
                        {todo.title}
                      </p>
                    )}
                    <div className="meta-row">
                      <span className="tag-badge">{categoryLabel(todo.category)}</span>
                      {todo.due_hint && <span>节点：{todo.due_hint}</span>}
                      {todo.amount_hint && <span className="mono">金额：{todo.amount_hint}</span>}
                      {todo.pushed_targets.map((target) => (
                        <span key={target} className="snap-pill">
                          已同步 {target}
                        </span>
                      ))}
                    </div>
                  </div>
                </div>
                <div className="card-footer">
                  <button
                    type="button"
                    className="btn btn-primary btn-compact"
                    disabled={busyAction === `ics-${todo.todo_id}`}
                    onClick={() => onExportTodoIcs(todo.todo_id)}
                  >
                    <span>{busyAction === `ics-${todo.todo_id}` ? "导出中" : "加入日历 .ics"}</span>
                  </button>
                  <button
                    type="button"
                    className="btn btn-compact"
                    onClick={() => onStartEditTodo(todo)}
                  >
                    编辑
                  </button>
                  <ActionOverflowMenu
                    label="同步外部工具或删除待办"
                    items={[
                      {
                        id: `todo-wecom-${todo.todo_id}`,
                        label: "同步到企业微信",
                        disabled: busyAction === `push-${todo.todo_id}-wecom`,
                        onSelect: () => onPushTodo(todo.todo_id, "wecom"),
                      },
                      {
                        id: `todo-ding-${todo.todo_id}`,
                        label: "同步到钉钉",
                        disabled: busyAction === `push-${todo.todo_id}-dingtalk`,
                        onSelect: () => onPushTodo(todo.todo_id, "dingtalk"),
                      },
                      {
                        id: `todo-feishu-${todo.todo_id}`,
                        label: "同步到飞书",
                        disabled: busyAction === `push-${todo.todo_id}-feishu`,
                        onSelect: () => onPushTodo(todo.todo_id, "feishu"),
                      },
                      {
                        id: `todo-notion-${todo.todo_id}`,
                        label: "同步到 Notion",
                        disabled: busyAction === `push-${todo.todo_id}-notion`,
                        onSelect: () => onPushTodo(todo.todo_id, "notion"),
                      },
                      {
                        id: `todo-team-${todo.todo_id}`,
                        label: "脱敏同步团队看板",
                        disabled: busyAction === `sync-${todo.todo_id}`,
                        onSelect: () =>
                          onSyncInsight(
                            "action",
                            todo.todo_id,
                            `${todo.title}\n${todo.due_hint || ""}`,
                          ),
                      },
                      {
                        id: `todo-del-${todo.todo_id}`,
                        label: "删除该待办",
                        danger: true,
                        onSelect: () => onDeleteTodo(todo.todo_id),
                      },
                    ]}
                  />
                </div>
              </article>
            ))
          ))}

        {subView === "clusters" && (
          <>
            <div className="card-header">
              <h2 className="card-title">过去 24 小时话题聚类卡片流</h2>
              {vaultStatus?.vault_ready && activeSessionId.includes("@chatroom") && (
                <button
                  type="button"
                  className="btn btn-primary btn-compact"
                  onClick={onSyncVaultHistory}
                  disabled={busyAction === "vault-history"}
                >
                  {busyAction === "vault-history" ? "同步中" : "拉取最新群聊记录"}
                </button>
              )}
            </div>
            {clusters.length === 0 ? (
              <section className="surface-card">
                <h3 className="card-title">该群近 24 小时暂无可聚合话题</h3>
                <p className="body-copy">捕获到新发言后将自动按主题折叠为结构化结论卡片。</p>
              </section>
            ) : (
              clusters.map((card) => {
                const isSelected = contextExpanded && selectedClusterId === card.cluster_id;
                return (
                  <article
                    key={card.cluster_id}
                    className={`surface-card ${isSelected ? "card-selected" : ""}`}
                  >
                    <div className="card-header">
                      <h3 className="card-title">{card.topic_title}</h3>
                      <span className="mono muted-copy">
                        {formatClock(card.start_ts)}–{formatClock(card.end_ts)}
                      </span>
                    </div>
                    <p className="body-copy">{card.conclusion}</p>
                    <div className="meta-row">
                      <span>参与人：{card.participants.join("、")}</span>
                      <span className="mono">关联 {card.message_ids.length} 条原话</span>
                    </div>
                    {card.pending_decisions.length > 0 && (
                      <ul className="decision-box" aria-label="待拍板事项">
                        {card.pending_decisions.map((item, i) => (
                          <li key={`${card.cluster_id}-d-${i}`} className="decision-item">
                            <span className="status-dot" aria-hidden="true" />
                            <span>{item}</span>
                          </li>
                        ))}
                      </ul>
                    )}
                    <div className="card-footer">
                      <button
                        type="button"
                        className="btn btn-compact"
                        onClick={() => onLocateClusterContext(card)}
                      >
                        {isSelected ? "收起原话上下文" : "查看原话上下文"}
                      </button>
                      <button
                        type="button"
                        className="btn btn-compact"
                        onClick={() => onSubViewChange("todos")}
                      >
                        查看关联待办
                      </button>
                      <ActionOverflowMenu
                        label="话题卡片更多操作"
                        items={[
                          {
                            id: `cluster-sync-${card.cluster_id}`,
                            label: "脱敏同步团队看板",
                            disabled: busyAction === `sync-${card.cluster_id}`,
                            onSelect: () =>
                              onSyncInsight(
                                "topic",
                                card.cluster_id,
                                `${card.topic_title}\n${card.conclusion}`,
                              ),
                          },
                        ]}
                      />
                    </div>
                  </article>
                );
              })
            )}
          </>
        )}
      </div>

      {showContextDrawer && (
        <aside className="context-column" aria-label="关联原话上下文">
          <section className="surface-card">
            <div className="card-header">
              <h2 className="card-title">关联原话上下文核对</h2>
              <button type="button" className="btn btn-compact" onClick={onCloseContextDrawer}>
                收起原话
              </button>
            </div>
            <ul className="scroll-list">
              {scopedMessages.map((m) => {
                const degText = degradationLabel(m.degradation);
                return (
                  <li key={m.message_id} className="msg-item msg-highlighted">
                    <div className="card-header">
                      <span className="field-label">{m.sender_name}</span>
                      <span className="mono muted-copy">{formatClock(m.timestamp)}</span>
                    </div>
                    <p className="body-copy">{m.display_text}</p>
                    {degText && <span className="tag-badge tag-warning">{degText}</span>}
                  </li>
                );
              })}
            </ul>
          </section>
        </aside>
      )}
    </div>
  );
});
