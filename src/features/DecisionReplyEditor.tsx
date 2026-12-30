import {
  memo,
  useEffect,
  useId,
  useRef,
  useState,
  type ReactElement,
} from "react";
import { IconRefresh } from "../components/Icons";
import { DualStrategyReplyDeck } from "./DualStrategyReplyDeck";
import type { DualStrategyReplyBundle, SessionDraftStateEntry } from "../types";

function humanizeSourceTags(rawSources: string[]): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const raw of rawSources) {
    const trimmed = raw.trim();
    if (!trimmed) continue;
    let label = trimmed;
    if (/^commitment:/i.test(trimmed)) label = "生效约定";
    else if (/^memory:/i.test(trimmed)) label = "联系人档案";
    else if (/^message:/i.test(trimmed)) label = "近期聊天原话";
    else if (/^voice:/i.test(trimmed)) label = "历史语音口吻";
    else if (/^session:/i.test(trimmed)) label = "当前聊天上下文";
    else if (/^material:/i.test(trimmed)) label = "随手资料";
    else if (/^[a-z_]+:[a-z0-9_-]+$/i.test(trimmed)) label = "本地聊天脉络";
    if (!seen.has(label)) {
      seen.add(label);
      out.push(label);
    }
  }
  return out.slice(0, 4);
}

export interface DecisionReplyEditorProps {
  sessionId: string;
  sessionTitle: string;
  initialReply: string;
  savedDraft?: SessionDraftStateEntry;
  isVirtualSession?: boolean;
  defaultEditing?: boolean;
  busyAction: string | null;
  onDraftValueChange: (nextText: string) => void;
  onPersistDraft?: (sessionId: string, text: string, sourceKind?: string) => void;
  onClearDraft?: (sessionId: string) => void;
  onRegenerateDraft?: (
    sessionId: string,
    sessionTitle?: string,
  ) => Promise<{ draft: string; sources: string[]; bundle?: DualStrategyReplyBundle | null } | null> | void;
  onStageHandoff?: (
    mode: "copy_reply" | "clipboard_file" | "reveal_finder" | "activate_wechat" | "bundle_handoff",
    text?: string,
    filePath?: string,
    activateWechat?: boolean,
  ) => void;
}

export const DecisionReplyEditor = memo(function DecisionReplyEditor({
  sessionId,
  sessionTitle,
  initialReply,
  savedDraft,
  isVirtualSession = false,
  defaultEditing = false,
  busyAction,
  onDraftValueChange,
  onPersistDraft,
  onClearDraft,
  onRegenerateDraft,
  onStageHandoff,
}: DecisionReplyEditorProps): ReactElement {
  const textareaId = useId();
  const hintId = useId();
  const baselineText = savedDraft?.text || initialReply;
  const [text, setText] = useState<string>(baselineText);
  const [editing, setEditing] = useState<boolean>(defaultEditing);
  const [sources, setSources] = useState<string[]>(savedDraft?.sources ?? []);
  const [bundle, setBundle] = useState<DualStrategyReplyBundle | null>(savedDraft?.bundle ?? null);
  const saveTimerRef = useRef<number | undefined>(undefined);

  useEffect(() => {
    const incoming = savedDraft?.text || initialReply;
    setText(incoming);
    setSources(savedDraft?.sources ?? []);
    setBundle(savedDraft?.bundle ?? null);
    onDraftValueChange(incoming);
    // Sync when external regenerated draft or card changes
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sessionId, initialReply, savedDraft?.text, savedDraft?.updatedAtTs, savedDraft?.bundle]);

  useEffect(() => {
    return () => {
      window.clearTimeout(saveTimerRef.current);
    };
  }, []);

  const handleTextChange = (nextVal: string) => {
    setText(nextVal);
    onDraftValueChange(nextVal);
    if (!isVirtualSession && sessionId && onPersistDraft) {
      window.clearTimeout(saveTimerRef.current);
      saveTimerRef.current = window.setTimeout(() => {
        onPersistDraft(sessionId, nextVal, "inline_edit");
      }, 450);
    }
  };

  const handleReset = () => {
    window.clearTimeout(saveTimerRef.current);
    setText(initialReply);
    setSources([]);
    onDraftValueChange(initialReply);
    if (!isVirtualSession && sessionId && onClearDraft) {
      onClearDraft(sessionId);
    }
  };

  const handleRegenerate = async () => {
    if (!onRegenerateDraft || !sessionId || isVirtualSession) return;
    setEditing(true);
    const res = await onRegenerateDraft(sessionId, sessionTitle);
    if (res && res.draft) {
      setText(res.draft);
      setSources(res.sources ?? []);
      if (res.bundle !== undefined) {
        setBundle(res.bundle ?? null);
      }
      onDraftValueChange(res.draft);
    }
  };

  const isDirty = text.trim() !== initialReply.trim();
  const isRegenerating = busyAction === `followup-${sessionId}`;

  const readableSources = humanizeSourceTags(sources);

  return (
    <div className="handoff-bar reply-inline-editor" data-testid="decision-reply-box">
      <div className="reply-editor-meta">
        <h3 className="field-label">
          {editing ? (
            <label htmlFor={textareaId}>建议回复（可改字，绝不自动发出）</label>
          ) : (
            <span>建议回复（可改字，绝不自动发出）</span>
          )}
        </h3>
        <div className="topbar-row">
          {!isVirtualSession && onRegenerateDraft && (
            <button
              type="button"
              className="btn btn-compact"
              disabled={isRegenerating}
              aria-label={`换口吻重拟发给 ${sessionTitle} 的回复`}
              onClick={() => void handleRegenerate()}
            >
              <IconRefresh size={16} />
              <span>{isRegenerating ? "重拟中" : "换口吻重拟"}</span>
            </button>
          )}
          <button
            type="button"
            className="btn btn-compact"
            aria-expanded={editing}
            aria-label={editing ? `完成微调发给 ${sessionTitle} 的回复` : `微调发给 ${sessionTitle} 的回复`}
            onClick={() => setEditing((prev) => !prev)}
          >
            {editing ? "收起编辑" : "微调文字"}
          </button>
          {isDirty && (
            <button
              type="button"
              className="btn btn-compact"
              onClick={handleReset}
            >
              恢复原句
            </button>
          )}
        </div>
      </div>

      {editing ? (
        <>
          <textarea
            id={textareaId}
            className="textarea-input reply-editor-textarea"
            aria-describedby={hintId}
            rows={3}
            value={text}
            placeholder="在这里按你的习惯改一两个字，点下方按钮直接复制并切回微信…"
            onChange={(ev) => handleTextChange(ev.target.value)}
          />
          <span id={hintId} className="muted-copy">
            改动会自动留在本机，换个界面回来也不会丢。
          </span>
        </>
      ) : (
        <p className="handoff-reply-preview">
          {text || "暂无建议回复，点「换口吻重拟」生成一版。"}
        </p>
      )}

      {bundle && bundle.strategies.length > 0 && (
        <DualStrategyReplyDeck
          bundle={bundle}
          sessionTitle={sessionTitle}
          busy={isRegenerating}
          onCopyToWeChat={(replyText) => {
            if (onStageHandoff) {
              onStageHandoff("copy_reply", replyText, undefined, true);
            } else {
              handleTextChange(replyText);
            }
          }}
          onPickReply={(replyText) => {
            setEditing(true);
            handleTextChange(replyText);
          }}
          onRefresh={!isVirtualSession && onRegenerateDraft ? () => void handleRegenerate() : undefined}
        />
      )}

      {readableSources.length > 0 && (
        <div className="meta-row">
          <span className="muted-copy">参考依据：</span>
          {readableSources.map((src, idx) => (
            <span key={`src-${idx}`} className="tag-badge">
              {src}
            </span>
          ))}
        </div>
      )}
    </div>
  );
});
