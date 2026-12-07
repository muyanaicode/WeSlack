import type { RpcEnvelope } from "../types";

interface TauriInternals {
  invoke: <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
}

declare global {
  interface Window {
    __TAURI_INTERNALS__?: TauriInternals;
  }
}

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && Boolean(window.__TAURI_INTERNALS__);
}

export async function callBackendRpc<T>(
  method: string,
  params: Record<string, unknown> = {},
): Promise<RpcEnvelope<T>> {
  try {
    if (isTauriRuntime() && window.__TAURI_INTERNALS__) {
      return await window.__TAURI_INTERNALS__.invoke<RpcEnvelope<T>>(
        "weslack_rpc",
        { method, params },
      );
    }

    const response = await fetch("/api/rpc", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ method, params }),
    });

    if (!response.ok) {
      const detail = `HTTP ${response.status}`;
      console.error("[WeSlack RPC] 非 2xx 响应:", method, detail);
      return {
        ok: false,
        error: {
          error_code: "ERR_STORAGE_IO",
          message: `本地副驾驶服务响应异常（${detail}）。`,
          hint: "请确认桌面伴随服务已正常启动，随后点击重试。",
        },
      };
    }

    return (await response.json()) as RpcEnvelope<T>;
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    console.error("[WeSlack RPC] 调用失败:", method, err);
    return {
      ok: false,
      error: {
        error_code: "ERR_STORAGE_IO",
        message: `无法连接本地只读引擎（${msg}）。`,
        hint: "请检查本地预览服务或 Tauri 桌面宿主是否已启动，随后点击重试。",
      },
    };
  }
}

/** 订阅后台常驻守护进程的实时增量事件（Web 走 SSE `/api/events`，Tauri 走事件监听/兜底保活）。 */
export function subscribeProactiveEvents(onDelta: () => void): () => void {
  if (typeof window === "undefined") {
    return () => {
      // non-browser no-op
    };
  }

  if (isTauriRuntime()) {
    const timer = window.setInterval(() => {
      onDelta();
    }, 15000);
    return () => {
      window.clearInterval(timer);
    };
  }

  if (typeof EventSource === "undefined") {
    return () => {
      // EventSource unavailable
    };
  }

  let closed = false;
  const source = new EventSource("/api/events");
  source.addEventListener("proactive-delta", () => {
    if (!closed) {
      onDelta();
    }
  });
  source.onerror = () => {
    // 浏览器 EventSource 会自动重连，这里不静默吞错也不打断主界面
    if (!closed) {
      console.warn("[WeSlack SSE] 实时连接暂断，正在自动重连");
    }
  };

  return () => {
    closed = true;
    source.close();
  };
}
