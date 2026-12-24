import { useState, type ReactElement } from "react";
import { useDropzone, type Accept, type FileRejection } from "react-dropzone";
import { IconClose, IconFolder } from "../../components/Icons";

export interface DroppedContextFile {
  id: string;
  name: string;
  size: number;
  type: string;
}

const DEFAULT_ACCEPT: Accept = {
  "text/plain": [".txt", ".md", ".csv"],
  "application/json": [".json"],
  "application/pdf": [".pdf"],
  "application/vnd.openxmlformats-officedocument.wordprocessingml.document": [".docx"],
  "image/*": [".png", ".jpg", ".jpeg", ".webp"],
  "audio/*": [".m4a", ".wav", ".mp3"],
};

const MAX_BYTES = 25 * 1024 * 1024;

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function ContextDropzone({
  files,
  onFilesChange,
  onNotify,
  compact = false,
  label = "拖入文档、图片或语音作为本轮参考资料",
}: {
  files: DroppedContextFile[];
  onFilesChange: (next: DroppedContextFile[]) => void;
  onNotify?: (msg: string) => void;
  compact?: boolean;
  label?: string;
}): ReactElement {
  const [errorHint, setErrorHint] = useState<string>("");

  const handleDrop = (accepted: File[], rejected: FileRejection[]) => {
    if (rejected.length > 0) {
      const first = rejected[0];
      const msg = first.errors[0]?.message || "文件类型不支持或超过 25 MB，请更换后重试。";
      setErrorHint(`未添加「${first.file.name}」：${msg}`);
    } else {
      setErrorHint("");
    }
    if (accepted.length === 0) return;

    const existingKeys = new Set(files.map((f) => `${f.name}:${f.size}`));
    const additions: DroppedContextFile[] = [];
    for (const f of accepted) {
      const key = `${f.name}:${f.size}`;
      if (existingKeys.has(key)) continue;
      additions.push({
        id: `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
        name: f.name,
        size: f.size,
        type: f.type || "文件",
      });
    }
    if (additions.length > 0) {
      const next = [...files, ...additions].slice(-10);
      onFilesChange(next);
      onNotify?.(`已挂载 ${additions.length} 份参考文件到本轮输入（仅留本机）`);
    }
  };

  const { getRootProps, getInputProps, isDragActive, isDragReject, open } = useDropzone({
    accept: DEFAULT_ACCEPT,
    maxFiles: 10,
    maxSize: MAX_BYTES,
    noClick: false,
    noKeyboard: false,
    noPaste: false,
    onDrop: handleDrop,
    getErrorMessage: (err) => {
      if (err.code === "file-invalid-type") {
        return "仅支持文档、文本、图片或常见音频，请改选对应格式。";
      }
      if (err.code === "file-too-large") {
        return "单个文件不能超过 25 MB，请压缩或拆分后再试。";
      }
      if (err.code === "too-many-files") {
        return "一次最多挂载 10 份文件，请先移除部分再试。";
      }
      return err.message;
    },
  });

  const handleRemove = (id: string) => {
    onFilesChange(files.filter((f) => f.id !== id));
  };

  return (
    <div className={`ws-dropzone-wrap ${compact ? "is-compact" : ""}`}>
      <div
        {...getRootProps({
          className: `ws-dropzone ${isDragActive ? "is-drag-active" : ""} ${
            isDragReject ? "is-drag-reject" : ""
          }`,
          "data-testid": "agent-context-dropzone",
          "aria-label": label,
        })}
      >
        <input {...getInputProps()} />
        <IconFolder size={16} />
        <div className="ws-dropzone-copy">
          <span className="field-label">
            {isDragReject
              ? "不支持该文件类型，请改用 PDF、文档、图片或音频"
              : isDragActive
                ? "松开即可挂载到本轮分身上下文"
                : label}
          </span>
          <span className="muted-copy">点击选择、拖放或直接粘贴文件（单文件 ≤ 25 MB，仅留本机）</span>
        </div>
        <button
          type="button"
          className="btn btn-compact"
          onClick={(e) => {
            e.stopPropagation();
            open();
          }}
        >
          选择文件
        </button>
      </div>

      {errorHint && (
        <p className="ws-dropzone-error" role="alert">
          {errorHint}
        </p>
      )}

      {files.length > 0 && (
        <ul className="ws-dropzone-chips" aria-label="已挂载参考文件">
          {files.map((file) => (
            <li key={file.id} className="ws-file-chip">
              <span className="ws-file-chip-name">{file.name}</span>
              <span className="mono muted-copy">{formatBytes(file.size)}</span>
              <button
                type="button"
                className="anchor-chip-remove"
                aria-label={`移除文件 ${file.name}`}
                onClick={() => handleRemove(file.id)}
              >
                <IconClose size={16} />
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
