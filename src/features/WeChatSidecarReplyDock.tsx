import { memo, useCallback, useEffect, useId, useMemo, useRef, useState, type ReactElement } from "react";
import {
  IconChevronDown,
  IconFile,
  IconRefresh,
  IconSidebarMode,
} from "../components/Icons";
import { callBackendRpc } from "../lib/bridge";
import { DualStrategyReplyDeck } from "./DualStrategyReplyDeck";
import type {
  ChatSession,
  DualStrategyReplyBundle,
  SessionDraftStateEntry,
  SidecarSnapPlan,
} from "../types";

export interface WeChatSidecarReplyDockProps {
  snap: SidecarSnapPlan | null;
  sessions: ChatSession[];
  activeSessionId: string;
  sessionDrafts: Record<string, SessionDraftStateEntry>;
  busyAction: string | null;
  onSelectSession?: (sessionId: string) => void;
  onSyncSnap: (activateWechat: boolean) => void;
  onClearSessionDraft?: (sessionId: string) => void;
  onGenerateFollowupPreview?: (
    sessionId: string,
    sessionTitle?: string,
  ) => Promise<{ draft: string; sources: string[]; bundle?: DualStrategyReplyBundle | null } | null>;
  onStageHandoff: (
    mode: "copy_reply" | "clipboard_file" | "reveal_finder" | "activate_wechat" | "bundle_handoff",
    text?: string,
    filePath?: string,
    activateWechat?: boolean,
  ) => void;
  onPickReplyToComposer: (replyText: string) => void;
  onSendPersonalTurn?: (
    message: string,
    options?: {
      quickAction?: "summarize" | "suggest_reply" | "extract_order";
      sessionId?: string;
    },
  ) => void;
  onOpenDeliverables?: () => void;
}

function snapStatusLabel(snap: SidecarSnapPlan | null): string {
  if (!snap || !snap.target_detected) {
    return "未检测到微信窗口";
  }
  switch (snap.snapped_edge) {
    case "right":
      return "已磁吸微信右侧";
    case "left":
      return "已磁吸微信左侧";
    case "right-clamped":
      return "已靠屏右贴边（轻微重叠）";
    case "left-clamped":
      return "已靠屏左贴边（轻微重叠）";
    default:
      return "已磁吸微信";
  }
}

export const WeChatSidecarReplyDock = memo(function WeChatSidecarReplyDock({
  snap,
  sessions,
  activeSessionId,
  sessionDrafts,
  busyAction,
  onSelectSession,
  onSyncSnap,
  onClearSessionDraft,
  onGenerateFollowupPreview,
  onStageHandoff,
  onPickReplyToComposer,
  onSendPersonalTurn,
  onOpenDeliverables,
}: WeChatSidecarReplyDockProps): ReactElement {
  const selectId = useId();
  const [localSessionId, setLocalSessionId] = useState<string>(activeSessionId);
  const [instantBundles, setInstantBundles] = useState<Record<string, DualStrategyReplyBundle>>({});
  const [dismissedSessions, setDismissedSessions] = useState<Record<string, boolean>>({});
  const [loadingSessionId, setLoadingSessionId] = useState<string | null>(null);
  const [loadHint, setLoadHint] = useState<string>("");
  const reqSeqRef = useRef(0);
  const inFlightSessionRef = useRef<string | null>(null);

  useEffect(() => {
    return () => {
      reqSeqRef.current += 1;
      inFlightSessionRef.current = null;
    };
  }, []);

  const rankedSessions = useMemo(() => {
    return [...sessions]
      .filter((item) => !item.blacklisted && item.message_count > 0)
      .sort((a, b) => {
        if (a.whitelisted !== b.whitelisted) return a.whitelisted ? -1 : 1;
        return (b.last_active_ts || 0) - (a.last_active_ts || 0);
      })
      .slice(0, 30);
  }, [sessions]);

  useEffect(() => {
    if (activeSessionId && rankedSessions.some((s) => s.session_id === activeSessionId)) {
      setLocalSessionId(activeSessionId);
      return;
    }
    if (!localSessionId || !rankedSessions.some((s) => s.session_id === localSessionId)) {
      setLocalSessionId(rankedSessions[0]?.session_id ?? "");
    }
  }, [activeSessionId, localSessionId, rankedSessions]);

  const selectedSession = useMemo(
    () => rankedSessions.find((s) => s.session_id === localSessionId) ?? rankedSessions[0] ?? null,
    [rankedSessions, localSessionId],
  );
  const selectedSessionId = selectedSession?.session_id ?? "";
  const selectedTitle = selectedSession?.title ?? "";

  const isDismissed = Boolean(selectedSessionId && dismissedSessions[selectedSessionId]);
  // 贴边栏主动刷新的最新版本优先于旧 sessionDrafts；用户点「清除话术」后立即隐藏
  const cachedBundle = !selectedSessionId || isDismissed
    ? null
    : (instantBundles[selectedSessionId] ?? sessionDrafts[selectedSessionId]?.bundle ?? null);

  const loadInstantBundle = useCallback(async (sessionId: string) => {
    if (!sessionId) return;
    const seq = ++reqSeqRef.current;
    inFlightSessionRef.current = sessionId;
    setDismissedSessions((prev) => (prev[sessionId] ? { ...prev, [sessionId]: false } : prev));
    setLoadingSessionId(sessionId);
    setLoadHint("");
    try {
      const res = await callBackendRpc<{ session_id: string; bundle: DualStrategyReplyBundle }>(
        "generate_dual_strategy_replies",
        {
          session_id: sessionId,
          save: false,
          use_llm: false,
        },
      );
      if (seq !== reqSeqRef.current) return;
      if (!res.ok) {
        setLoadHint(res.error.message);
        return;
      }
      setInstantBundles((prev) => ({ ...prev, [sessionId]: res.data.bundle }));
    } catch (err) {
      if (seq !== reqSeqRef.current) return;
      console.warn("[WeChatSidecarReplyDock] loadInstantBundle failed:", err);
      setLoadHint("读取话术时出现网络或服务波动，请点下方按钮重试。");
    } finally {
      if (seq === reqSeqRef.current) {
        inFlightSessionRef.current = null;
        setLoadingSessionId(null);
      }
    }
  }, []);

  useEffect(() => {
    if (
      !selectedSessionId ||
      cachedBundle ||
      isDismissed ||
      inFlightSessionRef.current === selectedSessionId
    ) {
      return;
    }
    void loadInstantBundle(selectedSessionId);
  }, [selectedSessionId, cachedBundle, isDismissed, loadInstantBundle]);

  const handleSelectChange = (nextId: string) => {
    setLocalSessionId(nextId);
    setDismissedSessions((prev) => (prev[nextId] ? { ...prev, [nextId]: false } : prev));
    onSelectSession?.(nextId);
  };

  const handleDeepRefresh = async () => {
    if (!selectedSessionId) return;
    const seq = ++reqSeqRef.current;
    inFlightSessionRef.current = selectedSessionId;
    setLoadingSessionId(selectedSessionId);
    setLoadHint("");
    try {
      if (onGenerateFollowupPreview) {
        const result = await onGenerateFollowupPreview(selectedSessionId, selectedTitle);
        if (seq !== reqSeqRef.current) return;
        if (result?.bundle) {
          setDismissedSessions((prev) =>
            prev[selectedSessionId] ? { ...prev, [selectedSessionId]: false } : prev,
          );
          setInstantBundles((prev) => ({
            ...prev,
            [selectedSessionId]: result.bundle as DualStrategyReplyBundle,
          }));
          return;
        }
      }
      await loadInstantBundle(selectedSessionId);
    } catch (err) {
      if (seq !== reqSeqRef.current) return;
      console.warn("[WeChatSidecarReplyDock] handleDeepRefresh failed:", err);
      setLoadHint("刷新话术失败，请稍后重试。");
    } finally {
      if (seq === reqSeqRef.current) {
        inFlightSessionRef.current = null;
        setLoadingSessionId(null);
      }
    }
  };

  const handleDismissBundle = () => {
    if (!selectedSessionId) return;
    reqSeqRef.current += 1;
    inFlightSessionRef.current = null;
    setLoadingSessionId(null);
    setDismissedSessions((prev) => ({ ...prev, [selectedSessionId]: true }));
    setInstantBundles((prev) => {
      if (!(selectedSessionId in prev)) return prev;
      const next = { ...prev };
      delete next[selectedSessionId];
      return next;
    });
    onClearSessionDraft?.(selectedSessionId);
  };

  const isBusy =
    loadingSessionId === selectedSessionId ||
    busyAction === `followup-${selectedSessionId}`;
  const isSnapped = Boolean(snap?.target_detected);

  return (
    <section
      className="surface-card sidecar-reply-dock"
      data-testid="wechat-sidecar-reply-dock"
      aria-label="微信贴边话术栏"
    >
      <div className="sidecar-snap-strip">
        <div className="meta-row">
          <h2 className="card-title">微信旁实时话术</h2>
          <span className="snap-pill" data-testid="sidecar-snap-status-pill">
            <span
              className={isSnapped ? "snap-live-dot" : "snap-idle-dot"}
              aria-hidden="true"
            />
            <span>{snapStatusLabel(snap)}</span>
          </span>
        </div>
        <button
          type="button"
          className="btn btn-compact"
          data-testid="sidecar-resnap-btn"
          onClick={() => onSyncSnap(true)}
        >
          <IconSidebarMode size={16} />
          <span>{isSnapped ? "重新贴紧" : "唤起并贴紧"}</span>
        </button>
      </div>

      {rankedSessions.length > 0 ? (
        <div className="sidecar-chat-picker-row">
          <label htmlFor={selectId} className="visually-hidden">
            选择正在聊的微信对象
          </label>
          <div className="select-wrap sidecar-chat-select">
            <select
              id={selectId}
              className="select-control"
              data-testid="sidecar-chat-picker"
              aria-label="选择正在聊的微信对象"
              value={selectedSessionId}
              onChange={(e) => handleSelectChange(e.target.value)}
            >
              {rankedSessions.map((sess) => (
                <option key={sess.session_id} value={sess.session_id}>
                  {sess.title}（{sess.message_count} 条）
                </option>
              ))}
            </select>
            <IconChevronDown size={16} className="select-chevron" />
          </div>
          <button
            type="button"
            className="btn btn-compact"
            data-testid="sidecar-refresh-script-btn"
            disabled={isBusy || !selectedSessionId}
            onClick={() => void handleDeepRefresh()}
          >
            <IconRefresh size={16} />
            <span>{isBusy ? "生成中" : "换一版"}</span>
          </button>
        </div>
      ) : (
        <p className="muted-copy">
          同步微信聊天后，这里会自动给出当前对话的双策略回复，点一下即可复制并切回微信。
        </p>
      )}

      {selectedSessionId && (
        <details className="sidecar-dock-details" open>
          <summary className="raw-summary">
            <span>当前话术 · {selectedTitle || "微信会话"}</span>
          </summary>

          {cachedBundle ? (
            <div className="form-stack">
              <DualStrategyReplyDeck
                bundle={cachedBundle}
                sessionTitle={selectedTitle}
                busy={isBusy}
                onCopyToWeChat={(replyText) =>
                  onStageHandoff("copy_reply", replyText, undefined, true)
                }
                onPickReply={onPickReplyToComposer}
                onRefresh={() => void handleDeepRefresh()}
              />
              <div className="sidecar-snap-strip">
                <span className="muted-copy">不合适可直接清除或换一版</span>
                <button
                  type="button"
                  className="btn btn-compact"
                  data-testid="sidecar-dismiss-script-btn"
                  onClick={handleDismissBundle}
                >
                  <span>清除话术</span>
                </button>
              </div>
            </div>
          ) : isBusy ? (
            <p className="muted-copy" data-testid="sidecar-script-loading">
              正在根据最近聊天整理双策略话术…
            </p>
          ) : (
            <div className="sidecar-dock-empty">
              <p className="muted-copy">
                {loadHint || "点击下方按钮，立即为这段对话生成两版可直接复制的回复。"}
              </p>
              <button
                type="button"
                className="btn btn-primary btn-compact"
                onClick={() => void loadInstantBundle(selectedSessionId)}
              >
                <IconRefresh size={16} />
                <span>生成建议回复</span>
              </button>
            </div>
          )}
        </details>
      )}

      {selectedSessionId && (
        <div className="sidecar-dock-quick-bar" role="group" aria-label="贴边快捷动作">
          {onSendPersonalTurn && (
            <button
              type="button"
              className="btn btn-compact"
              disabled={Boolean(busyAction)}
              onClick={() =>
                onSendPersonalTurn(
                  `请总结「${selectedTitle}」最近的微信聊天重点与下一步安排`,
                  { quickAction: "summarize", sessionId: selectedSessionId },
                )
              }
            >
              <span>总结近聊</span>
            </button>
          )}
          {onSendPersonalTurn && (
            <button
              type="button"
              className="btn btn-compact"
              disabled={Boolean(busyAction)}
              onClick={() =>
                onSendPersonalTurn(
                  `请提取「${selectedTitle}」聊天里的商品规格、数量和交期并整理订单`,
                  { quickAction: "extract_order", sessionId: selectedSessionId },
                )
              }
            >
              <span>提取订单</span>
            </button>
          )}
          {onOpenDeliverables && (
            <button
              type="button"
              className="btn btn-compact"
              onClick={onOpenDeliverables}
            >
              <IconFile size={16} />
              <span>做报价·水印</span>
            </button>
          )}
        </div>
      )}
    </section>
  );
});
