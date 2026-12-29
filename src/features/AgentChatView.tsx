import { memo, useState, type FormEvent, type KeyboardEvent, type ReactElement } from "react";
import {
  IconChevronDown,
  IconClose,
  IconCopy,
  IconHash,
  IconPlus,
  IconSendExternal,
} from "../components/Icons";
import {
  extractSuggestedReply,
  formatClock,
  formatDateTimeShort,
  type ShellMode,
} from "../lib/formatters";
import { ActionOverflowMenu } from "../ui/Primitives";
import { ContextDropzone, type DroppedContextFile } from "../ui/primitives/index";
import type {
  AgentChat,
  AgentChatTurn,
  AgentContextRef,
  AgentExecutor,
  ChatSession,
} from "../types";

export const AgentChatView = memo(function AgentChatView({
  shellMode,
  sessions,
  activeSessionId,
  activeChannelId,
  agentChats,
  activeChatId,
  agentTurns,
  agentDraft,
  agentContext,
  agentAlwaysAllowed,
  agentExecutors,
  agentChoice,
  busyAction,
  hasUnsentDraft,
  onSelectSession,
  onSelectChat,
  onCreateChat,
  onAgentChoiceChange,
  onAgentDraftChange,
  onSendMessage,
  onCancelAgentChat,
  onRespondPermission,
  onClearAlwaysAllowed,
  onTranscribeSessionVoices,
  onStageHandoff,
  onNotify,
}: {
  shellMode: ShellMode;
  sessions: ChatSession[];
  activeSessionId: string;
  activeChannelId: string;
  agentChats: AgentChat[];
  activeChatId: string;
  agentTurns: AgentChatTurn[];
  agentDraft: string;
  agentContext: AgentContextRef[];
  agentAlwaysAllowed: string[];
  agentExecutors: AgentExecutor[];
  agentChoice: string;
  busyAction: string | null;
  hasUnsentDraft?: (chatId: string) => boolean;
  onSelectSession: (sessionId: string) => void;
  onSelectChat: (chatId: string) => void;
  onCreateChat: (sessionId: string, channelId: string) => void;
  onAgentChoiceChange: (id: string) => void;
  onAgentDraftChange: (text: string) => void;
  onSendMessage: (e: FormEvent<HTMLFormElement>) => void;
  onCancelAgentChat?: (chatId?: string) => void;
  onRespondPermission: (decision: "once" | "always" | "reject") => void;
  onClearAlwaysAllowed: () => void;
  onTranscribeSessionVoices: (sessionId: string) => void;
  onStageHandoff: (
    mode: "copy_reply" | "clipboard_file" | "reveal_finder" | "activate_wechat" | "bundle_handoff",
    text?: string,
    filePath?: string,
    activateWechat?: boolean,
  ) => void;
  onNotify?: (message: string) => void;
}): ReactElement {
  const [contextFiles, setContextFiles] = useState<DroppedContextFile[]>([]);
  const activeChat = agentChats.find((c) => c.chat_id === activeChatId);
  const whitelistedSessions = sessions.filter((s) => s.whitelisted && !s.blacklisted);
  const isRunning = agentTurns.some((t) => t.role === "agent" && t.status === "running");

  return (
    <section
      className={shellMode === "sidecar" ? "primary-column" : "agent-workspace-grid"}
      data-testid="agent-workspace"
    >
      {shellMode === "sidecar" ? (
        <div className="surface-card">
          <div className="topbar-row">
            <div className="select-wrap">
              <label htmlFor="sidecar-chat-select" className="visually-hidden">
                切换智能体对话
              </label>
              <select
                id="sidecar-chat-select"
                className="select-control"
                value={activeChatId}
                onChange={(e) => onSelectChat(e.target.value)}
              >
                <option value="">选择或新建分身对话…</option>
                {agentChats.map((chat) => (
                  <option key={chat.chat_id} value={chat.chat_id}>
                    {chat.title}（{chat.turn_count} 轮）
                  </option>
                ))}
              </select>
              <IconChevronDown size={16} className="select-chevron" />
            </div>
            <button
              type="button"
              className="btn btn-compact"
              disabled={busyAction === "agent-chat-create"}
              onClick={() => onCreateChat(activeSessionId, activeChannelId)}
            >
              <IconPlus size={16} />
              <span>新建</span>
            </button>
          </div>
        </div>
      ) : (
        <aside className="agent-chat-rail surface-card" aria-label="本机智能体会话">
          <div className="card-header">
            <span className="field-label">本机智能体对话</span>
            <button
              type="button"
              className="btn btn-compact"
              disabled={busyAction === "agent-chat-create"}
              onClick={() => onCreateChat(activeSessionId, activeChannelId)}
            >
              <IconPlus size={16} />
              <span>新建</span>
            </button>
          </div>
          <div className="select-wrap">
            <label htmlFor="agent-rail-session" className="visually-hidden">
              选择对话关联的微信会话
            </label>
            <select
              id="agent-rail-session"
              className="select-control"
              value={activeSessionId}
              onChange={(e) => onSelectSession(e.target.value)}
            >
              <option value="">不带会话的通用对话</option>
              {whitelistedSessions.map((s) => (
                <option key={`agent-rail-${s.session_id}`} value={s.session_id}>
                  {s.title}
                </option>
              ))}
            </select>
            <IconChevronDown size={16} className="select-chevron" />
          </div>
          {agentChats.length === 0 ? (
            <p className="muted-copy">
              选一个微信会话后点「新建」，把群里的合同、报价与语音上下文直接交给本机智能体。
            </p>
          ) : (
            <div className="agent-chat-list">
              {agentChats.map((chat) => (
                <button
                  key={chat.chat_id}
                  type="button"
                  className="agent-chat-item"
                  aria-current={chat.chat_id === activeChatId}
                  onClick={() => onSelectChat(chat.chat_id)}
                >
                  <span className="agent-chat-item-title">{chat.title}</span>
                  <span className="muted-copy">
                    {chat.last_preview || chat.session_title || "尚未开始"}
                  </span>
                  <span className="agent-chat-item-meta">
                    <span className={`agent-status agent-status-${chat.status}`}>
                      {chat.status === "running" ? "执行中" : `${chat.turn_count} 轮`}
                    </span>
                    {chat.chat_id !== activeChatId && hasUnsentDraft?.(chat.chat_id) && (
                      <span className="draft-dot-badge">有未发输入</span>
                    )}
                    <span className="mono muted-copy">
                      {formatDateTimeShort(chat.updated_ts)}
                    </span>
                  </span>
                </button>
              ))}
            </div>
          )}
        </aside>
      )}

      <div className="primary-column">
        {!activeChatId ? (
          <section className="surface-card" data-testid="agent-empty">
            <div className="card-header">
              <h2 className="card-title">把微信里的真实事情，直接交给本机智能体办</h2>
            </div>
            <p className="body-copy">
              选一个微信会话后新建对话，分身会自动带上群聊原话、附件文件与长期记忆；涉及签约与付款必停在最后一屏等你确认。
            </p>
            <div className="topbar-row">
              <div className="select-wrap">
                <label htmlFor="agent-new-session" className="visually-hidden">
                  选择要带入的微信会话
                </label>
                <select
                  id="agent-new-session"
                  className="select-control"
                  value={activeSessionId}
                  onChange={(e) => onSelectSession(e.target.value)}
                >
                  <option value="">通用对话（不带微信上下文）</option>
                  {whitelistedSessions.map((s) => (
                    <option key={`agent-new-${s.session_id}`} value={s.session_id}>
                      {s.title}（{s.message_count} 条）
                    </option>
                  ))}
                </select>
                <IconChevronDown size={16} className="select-chevron" />
              </div>
              <button
                type="button"
                className="btn btn-primary"
                disabled={busyAction === "agent-chat-create"}
                onClick={() => onCreateChat(activeSessionId, activeChannelId)}
              >
                {busyAction === "agent-chat-create" ? "创建中" : "与本机智能体开始"}
              </button>
            </div>
          </section>
        ) : (
          <section className="surface-card agent-chat-surface" data-testid="agent-chat-surface">
            <div className="card-header">
              <div className="topbar-row">
                <h2 className="card-title channel-title-inline">
                  <IconHash size={16} />
                  <span>{activeChat?.title ?? "智能体对话"}</span>
                </h2>
                <span className="tag-badge">{activeChat?.session_title || "通用对话"}</span>
              </div>
              <div className="select-wrap">
                <label className="visually-hidden" htmlFor="agent-chat-executor">
                  选择 AI 助手
                </label>
                <select
                  id="agent-chat-executor"
                  className="select-control"
                  value={agentChoice}
                  onChange={(e) => onAgentChoiceChange(e.target.value)}
                >
                  {agentExecutors.map((executor) => (
                    <option key={executor.id} value={executor.id} disabled={!executor.available}>
                      {executor.label}
                      {executor.available ? "" : "（未安装）"}
                    </option>
                  ))}
                </select>
                <IconChevronDown size={16} className="select-chevron" />
              </div>
            </div>

            {agentContext.length > 0 && (
              <div className="agent-context-strip" aria-label="本轮携带的微信上下文与长期记忆">
                {agentContext.map((ref, idx) => (
                  <span
                    key={`ctx-${idx}-${ref.label}`}
                    className={`tag-badge ${
                      ref.kind === "memory" || ref.path ? "tag-accent" : "tag-warning"
                    }`}
                    title={ref.detail}
                  >
                    {ref.kind === "memory"
                      ? "长期记忆"
                      : ref.kind === "workspace"
                        ? "工作区"
                        : ref.kind === "attachment"
                          ? "文件"
                          : "会话"}
                    ：{ref.label}
                  </span>
                ))}
                {(activeChat?.session_id || activeSessionId) && (
                  <button
                    type="button"
                    className="btn btn-compact"
                    disabled={busyAction === "voice-session"}
                    onClick={() =>
                      onTranscribeSessionVoices(activeChat?.session_id || activeSessionId)
                    }
                  >
                    {busyAction === "voice-session" ? "转写中" : "离线转写语音"}
                  </button>
                )}
              </div>
            )}

            {agentAlwaysAllowed.length > 0 && (
              <div className="agent-permission-summary" data-testid="permission-always-summary">
                <span className="muted-copy">
                  本会话已自动放行：{agentAlwaysAllowed.join("、")}
                </span>
                <button
                  type="button"
                  className="btn btn-compact"
                  disabled={busyAction === "agent-permission-clear"}
                  onClick={onClearAlwaysAllowed}
                >
                  撤销自动放行
                </button>
              </div>
            )}

            <div className="agent-turn-list" aria-live="polite">
              {agentTurns.length === 0 ? (
                <p className="muted-copy">
                  直接交代要办的事，例如「审一遍刚发来的框架合同，列出结算与违约风险并拟一版人话回复」。
                </p>
              ) : (
                agentTurns.map((turn) => {
                  const reply =
                    turn.role === "agent" && turn.status === "done"
                      ? extractSuggestedReply(turn.content)
                      : null;
                  return (
                    <article
                      key={turn.turn_id}
                      className={`agent-turn agent-turn-${turn.role}`}
                      data-testid={`agent-turn-${turn.role}`}
                    >
                      <div className="agent-turn-head">
                        <span className="field-label">
                          {turn.role === "user" ? "你" : turn.agent_id || "本机智能体"}
                        </span>
                        <span className="mono muted-copy">{formatClock(turn.created_ts)}</span>
                        {turn.role === "agent" && (
                          <span className={`agent-status agent-status-${turn.status}`}>
                            {{
                              running: "执行中",
                              done: "已完成",
                              needs_permission: "待授权",
                              needs_confirmation: "待你确认",
                              failed: "未完成",
                            }[turn.status] ?? turn.status}
                          </span>
                        )}
                      </div>
                      {turn.content ? (
                        <p className="agent-turn-body">{turn.content}</p>
                      ) : (
                        <p className="muted-copy">
                          {turn.status === "running"
                            ? "正在本机执行，读文件与产出会写在工作目录…"
                            : "（无内容）"}
                        </p>
                      )}
                      {reply && (
                        <div className="handoff-bar" data-testid="turn-handoff-bar">
                          <span className="field-label">2 秒回传微信（零自动代发）</span>
                          <p className="handoff-reply-preview">{reply}</p>
                          <div className="handoff-actions">
                            <button
                              type="button"
                              className="btn btn-primary btn-compact"
                              onClick={() => onStageHandoff("copy_reply", reply, undefined, true)}
                            >
                              <IconCopy size={16} />
                              <span>复制并切回微信</span>
                            </button>
                            <ActionOverflowMenu
                              label="更多回传选项"
                              items={[
                                {
                                  id: `${turn.turn_id}-copy-only`,
                                  label: "仅复制建议回复",
                                  onSelect: () =>
                                    onStageHandoff("copy_reply", reply, undefined, false),
                                },
                              ]}
                            />
                          </div>
                        </div>
                      )}
                      {turn.status === "needs_permission" && (
                        <div className="agent-permission-bar">
                          <span className="muted-copy">
                            分身请求执行一步需你授权的本机操作：
                          </span>
                          <button
                            type="button"
                            className="btn btn-compact"
                            data-testid="permission-once"
                            disabled={busyAction === "agent-permission"}
                            onClick={() => onRespondPermission("once")}
                          >
                            允许这一步
                          </button>
                          <button
                            type="button"
                            className="btn btn-compact"
                            data-testid="permission-always"
                            disabled={busyAction === "agent-permission"}
                            onClick={() => onRespondPermission("always")}
                          >
                            本会话总是允许
                          </button>
                          <button
                            type="button"
                            className="btn btn-compact"
                            data-testid="permission-reject"
                            disabled={busyAction === "agent-permission"}
                            onClick={() => onRespondPermission("reject")}
                          >
                            拒绝
                          </button>
                        </div>
                      )}
                    </article>
                  );
                })
              )}
            </div>

            <form className="form-stack" onSubmit={(e) => {
              if (contextFiles.length > 0 && agentDraft.trim()) {
                onAgentDraftChange(
                  `${agentDraft}\n\n参考文件：${contextFiles.map((f) => f.name).join("、")}`,
                );
                setContextFiles([]);
              }
              onSendMessage(e);
            }}>
              <ContextDropzone
                files={contextFiles}
                onFilesChange={setContextFiles}
                onNotify={onNotify}
                compact
              />
              <div className="field-group">
                <label htmlFor="agent-draft" className="visually-hidden">
                  对智能体说的话
                </label>
                <textarea
                  id="agent-draft"
                  className="textarea-input"
                  placeholder="输入指令，按 ⌘⏎ 发送给本机分身…"
                  value={agentDraft}
                  onChange={(e) => onAgentDraftChange(e.target.value)}
                  onKeyDown={(e: KeyboardEvent<HTMLTextAreaElement>) => {
                    if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
                      e.preventDefault();
                      e.currentTarget.form?.requestSubmit();
                    }
                  }}
                />
              </div>
              <div className="card-footer">
                {isRunning && onCancelAgentChat ? (
                  <button
                    type="button"
                    className="btn btn-danger"
                    data-testid="agent-chat-cancel-btn"
                    disabled={busyAction === "agent-cancel"}
                    onClick={() => onCancelAgentChat(activeChatId)}
                  >
                    <IconClose size={16} />
                    <span>{busyAction === "agent-cancel" ? "正在停止" : "停止生成"}</span>
                  </button>
                ) : (
                  <button
                    type="submit"
                    className="btn btn-primary"
                    disabled={busyAction === "agent-send" || !agentDraft.trim() || isRunning}
                  >
                    <IconSendExternal size={16} />
                    <span>{isRunning ? "处理中" : "交给分身办"}</span>
                  </button>
                )}
                <span className="muted-copy">只读本机微信上下文；重要决定前必停下等你确认</span>
              </div>
            </form>
          </section>
        )}
      </div>
    </section>
  );
});
