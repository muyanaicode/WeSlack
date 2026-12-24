import type { RpcEnvelope } from "../types";

export interface NotificationPayload {
  title: string;
  subtitle: string;
  body: string;
  item_ids: string[];
  coalesced: boolean;
  urgent: boolean;
}

interface TauriInternals {
  invoke: <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
}

interface TauriGlobal {
  core?: {
    invoke: <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
  };
  event?: {
    listen: <T = unknown>(
      event: string,
      handler: (event: { payload: T }) => void,
    ) => Promise<() => void>;
  };
}

declare global {
  interface Window {
    __TAURI_INTERNALS__?: TauriInternals;
    __TAURI__?: TauriGlobal;
  }
}

export function isTauriRuntime(): boolean {
  return (
    typeof window !== "undefined" &&
    Boolean(window.__TAURI_INTERNALS__ || window.__TAURI__?.core)
  );
}

export async function callBackendRpc<T>(
  method: string,
  params: Record<string, unknown> = {},
): Promise<RpcEnvelope<T>> {
  try {
    const tauriInvoke = window.__TAURI__?.core?.invoke ?? window.__TAURI_INTERNALS__?.invoke;
    if (isTauriRuntime() && tauriInvoke) {
      return await tauriInvoke<RpcEnvelope<T>>("weslack_rpc", { method, params });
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
    let unlistenFn: (() => void) | null = null;
    let disposed = false;
    const tauriListen = window.__TAURI__?.event?.listen;
    if (tauriListen) {
      void tauriListen("weslack://proactive-delta", () => {
        if (!disposed) {
          onDelta();
        }
      })
        .then((fn) => {
          if (disposed) {
            fn();
          } else {
            unlistenFn = fn;
          }
        })
        .catch((err) => {
          console.warn("[WeSlack Tauri] event listen fallback to interval:", err);
        });
    }
    const timer = window.setInterval(() => {
      if (typeof document !== "undefined" && document.hidden) {
        return;
      }
      // Event listener already pushes live deltas; keep interval only as fallback when listen failed.
      if (unlistenFn) {
        return;
      }
      onDelta();
    }, 15000);
    return () => {
      disposed = true;
      window.clearInterval(timer);
      if (unlistenFn) {
        unlistenFn();
      }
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

/** 订阅原生桌面通知事件与通知点击聚焦事件（仅在 Tauri 桌面宿主生效）。 */
export function subscribeNotificationPayloads(
  onNotify: (notes: NotificationPayload[]) => void,
  onFocusItem: (itemId: string) => void,
): () => void {
  if (typeof window === "undefined" || !isTauriRuntime()) {
    return () => {
      // non-tauri no-op
    };
  }
  const tauriListen = window.__TAURI__?.event?.listen;
  if (!tauriListen) {
    return () => {
      // event api unavailable
    };
  }

  let disposed = false;
  const unlisteners: Array<() => void> = [];

  void tauriListen<NotificationPayload[]>("weslack://proactive-notifications", (ev) => {
    if (disposed) return;
    if (Array.isArray(ev?.payload) && ev.payload.length > 0) {
      onNotify(ev.payload);
    }
  })
    .then((fn) => {
      if (disposed) fn();
      else unlisteners.push(fn);
    })
    .catch((err) => {
      console.warn("[WeSlack Tauri] proactive-notifications listen failed:", err);
    });

  void tauriListen<{ item_id?: string }>("weslack://focus-proactive", (ev) => {
    if (disposed) return;
    const itemId = typeof ev?.payload?.item_id === "string" ? ev.payload.item_id : "";
    onFocusItem(itemId);
  })
    .then((fn) => {
      if (disposed) fn();
      else unlisteners.push(fn);
    })
    .catch((err) => {
      console.warn("[WeSlack Tauri] focus-proactive listen failed:", err);
    });

  return () => {
    disposed = true;
    for (const fn of unlisteners) {
      fn();
    }
  };
}

/** 唤起并聚焦 WeSlack 主窗口（仅在 Tauri 桌面宿主生效）。 */
export async function focusWeSlackWindow(): Promise<void> {
  if (!isTauriRuntime()) return;
  const tauriInvoke = window.__TAURI__?.core?.invoke ?? window.__TAURI_INTERNALS__?.invoke;
  if (!tauriInvoke) return;
  try {
    await tauriInvoke<void>("focus_main_window", {});
  } catch (err) {
    console.warn("[WeSlack Tauri] focus_main_window failed:", err);
  }
}
