import { execFile, spawn } from "node:child_process";
import { existsSync, statSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { dirname, extname, join, normalize, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";

const execFileAsync = promisify(execFile);

/**
 * 常驻 RPC 客户端：一个 `weslack-cli rpc-stdio` 子进程长期持有 ACP 智能体会话，
 * 请求按行 JSON 往返（与 Paseo/Alma 的 daemon 模式同构）。崩溃时自动重启一次。
 */
export function createRpcBridge({ cliBin, dbPath }) {
  let child = null;
  let buffer = "";
  let nextId = 1;
  const pending = new Map();
  let chain = Promise.resolve();

  const failAll = (message) => {
    for (const [, entry] of pending) {
      entry.reject(new Error(message));
    }
    pending.clear();
  };

  const ensureChild = () => {
    if (child) return child;
    child = spawn(cliBin, ["rpc-stdio", "--db", dbPath], {
      stdio: ["pipe", "pipe", "pipe"],
    });
    child.stdout.setEncoding("utf8");
    child.stdout.on("data", (chunk) => {
      buffer += chunk;
      let idx;
      while ((idx = buffer.indexOf("\n")) >= 0) {
        const line = buffer.slice(0, idx).trim();
        buffer = buffer.slice(idx + 1);
        if (!line) continue;
        let parsed;
        try {
          parsed = JSON.parse(line);
        } catch {
          continue;
        }
        const entry = pending.get(parsed.id);
        if (!entry) continue;
        pending.delete(parsed.id);
        entry.resolve(parsed);
      }
    });
    child.stderr.setEncoding("utf8");
    child.stderr.on("data", (chunk) => {
      const text = String(chunk).trim();
      if (text) console.error("[rpc-stdio]", text);
    });
    child.on("exit", () => {
      child = null;
      failAll("本地引擎进程已退出，请重试。");
    });
    // 预览/测试进程不应因为常驻引擎而无法退出。
    child.unref();
    child.stdin.unref?.();
    child.stdout.unref?.();
    child.stderr.unref?.();
    return child;
  };

  const call = (method, params) =>
    new Promise((resolve, reject) => {
      const proc = ensureChild();
      const id = nextId++;
      pending.set(id, { resolve, reject });
      proc.stdin.write(`${JSON.stringify({ id, method, params: params ?? {} })}\n`);
      const timer = setTimeout(() => {
        if (pending.has(id)) {
          pending.delete(id);
          reject(new Error(`本地引擎响应超时：${method}`));
        }
      }, 900_000);
      timer.unref?.();
    });

  return {
    call,
    close() {
      if (child) {
        child.stdin.end();
        child.kill();
        child = null;
      }
    },
  };
}
const ROOT = resolve(fileURLToPath(new URL("..", import.meta.url)));
const DIST_DIR = join(ROOT, "dist");
const BIN_NAME = process.platform === "win32" ? "weslack-cli.exe" : "weslack-cli";
const RELEASE_BIN = join(ROOT, "target", "release", BIN_NAME);
const DEBUG_BIN = join(ROOT, "target", "debug", BIN_NAME);

export function resolveCliBin(releaseBin = RELEASE_BIN, debugBin = DEBUG_BIN) {
  const hasRelease = existsSync(releaseBin);
  const hasDebug = existsSync(debugBin);
  if (hasRelease && hasDebug) {
    return statSync(debugBin).mtimeMs > statSync(releaseBin).mtimeMs ? debugBin : releaseBin;
  }
  if (hasDebug) {
    return debugBin;
  }
  return releaseBin;
}

const MIME_MAP = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".svg": "image/svg+xml",
  ".png": "image/png",
};

const MUTATING_METHODS = new Set([
  "set_session_circle",
  "set_session_whitelist",
  "act_proactive_item",
  "create_manual_reminder",
  "run_proactive_tick",
  "save_proactive_settings",
  "upsert_subscription",
  "delete_subscription",
  "upsert_material",
  "delete_material",
  "scan_material_dir",
  "stage_material_send",
  "analyze_text",
  "promote_entry_todos",
  "trigger_crm_quote",
  "sync_vault_history",
  "sync_beeper_history",
  "upsert_contact",
  "create_channel",
  "confirm_proposed_channel",
  "assign_span_channel",
  "split_message_span",
  "upsert_channel_anchor",
  "delete_channel_anchor",
  "set_session_routing",
  "undo_channel_op",
  "rebuild_channels",
  "agent_chat_create",
  "agent_chat_send",
]);

export function createSidecarPreviewServer({
  dbPath = join(ROOT, ".weslack-data", "weslack.db"),
  enableDaemon = false,
  externalDaemonWatcher = false,
  daemonIntervalMs = 15000,
} = {}) {
  const sseClients = new Set();
  const bridge = createRpcBridge({ cliBin: resolveCliBin(), dbPath });
  let lastBroadcastRev = -1;
  let tickInFlight = false;

  const broadcastDelta = (rev) => {
    if (typeof rev === "number" && rev === lastBroadcastRev) {
      return;
    }
    if (typeof rev === "number") {
      lastBroadcastRev = rev;
    }
    const frame = `event: proactive-delta\ndata: ${JSON.stringify({ proactive_rev: lastBroadcastRev, ts: Date.now() })}\n\n`;
    for (const client of sseClients) {
      try {
        client.write(frame);
      } catch {
        sseClients.delete(client);
      }
    }
  };

  const server = createServer(async (req, res) => {
    try {
      const reqUrl = new URL(req.url || "/", "http://127.0.0.1");

      if (req.method === "GET" && reqUrl.pathname === "/api/events") {
        res.writeHead(200, {
          "Content-Type": "text/event-stream; charset=utf-8",
          "Cache-Control": "no-cache",
          Connection: "keep-alive",
        });
        res.write(`event: connected\ndata: ${JSON.stringify({ ok: true, ts: Date.now() })}\n\n`);
        sseClients.add(res);
        req.on("close", () => {
          sseClients.delete(res);
        });
        return;
      }

      if (req.method === "POST" && reqUrl.pathname === "/api/rpc") {
        const chunks = [];
        for await (const chunk of req) {
          chunks.push(chunk);
        }
        const bodyRaw = Buffer.concat(chunks).toString("utf8") || "{}";
        const parsed = JSON.parse(bodyRaw);
        const method = String(parsed.method || "bootstrap");

        const cliBin = resolveCliBin();
        if (!existsSync(cliBin)) {
          res.writeHead(500, { "Content-Type": "application/json; charset=utf-8" });
          res.end(
            JSON.stringify({
              ok: false,
              error: {
                error_code: "ERR_STORAGE_IO",
                message: "未找到编译后的本地引擎可执行文件。",
                hint: "请在项目根目录运行 cargo build -p weslack-cli 后重试。",
              },
            }),
          );
          return;
        }

        let reply;
        try {
          const envelope = await bridge.call(method, parsed.params || {});
          reply = JSON.stringify({
            ok: envelope.ok === true,
            data: envelope.data ?? undefined,
            error: envelope.error ?? undefined,
          });
        } catch (err) {
          reply = JSON.stringify({
            ok: false,
            error: {
              error_code: "ERR_STORAGE_IO",
              message: err instanceof Error ? err.message : String(err),
              hint: "请检查本地引擎进程与执行器环境后重试。",
            },
          });
        }
        const trimmed = reply;
        res.writeHead(200, { "Content-Type": "application/json; charset=utf-8" });
        res.end(trimmed);

        if (MUTATING_METHODS.has(method) && sseClients.size > 0) {
          try {
            const resp = JSON.parse(trimmed);
            const rev = resp?.data?.proactive_rev;
            broadcastDelta(typeof rev === "number" ? rev : lastBroadcastRev + 1);
          } catch {
            broadcastDelta(lastBroadcastRev + 1);
          }
        }
        return;
      }

      const relPath = reqUrl.pathname === "/" ? "index.html" : reqUrl.pathname.replace(/^\/+/, "");
      const safeRel = normalize(relPath).replace(/^(\.\.(\/|\\|$))+/, "");
      let filePath = join(DIST_DIR, safeRel);
      if (!existsSync(filePath)) {
        filePath = join(DIST_DIR, "index.html");
      }

      const content = await readFile(filePath);
      const mime = MIME_MAP[extname(filePath)] || "application/octet-stream";
      res.writeHead(200, { "Content-Type": mime, "Cache-Control": "no-cache" });
      res.end(content);
    } catch (err) {
      console.error("[preview-server] error:", err);
      res.writeHead(500, { "Content-Type": "application/json; charset=utf-8" });
      res.end(
        JSON.stringify({
          ok: false,
          error: {
            error_code: "ERR_STORAGE_IO",
            message: err instanceof Error ? err.message : String(err),
            hint: "请检查请求参数格式与本地编译产物后重试。",
          },
        }),
      );
    }
  });

  let daemonTimer = null;
  if (enableDaemon) {
    daemonTimer = setInterval(async () => {
      if (tickInFlight) return;
      const cliBin = resolveCliBin();
      if (!existsSync(cliBin)) return;
      tickInFlight = true;
      try {
        const { stdout } = await execFileAsync(cliBin, ["daemon", "--db", dbPath, "--once"]);
        const report = JSON.parse(stdout.trim() || "{}");
        if (typeof report.proactive_rev === "number" && report.proactive_rev !== lastBroadcastRev) {
          broadcastDelta(report.proactive_rev);
        }
      } catch (err) {
        console.error("[preview-server] daemon tick error:", err instanceof Error ? err.message : err);
      } finally {
        tickInFlight = false;
      }
    }, daemonIntervalMs);
    daemonTimer.unref();
  }

  let statusWatchTimer = null;
  if (externalDaemonWatcher) {
    const statusPath = join(dirname(dbPath), "daemon.status.json");
    statusWatchTimer = setInterval(async () => {
      if (sseClients.size === 0 || !existsSync(statusPath)) return;
      try {
        const raw = await readFile(statusPath, "utf8");
        const parsed = JSON.parse(raw);
        if (typeof parsed.proactive_rev === "number" && parsed.proactive_rev !== lastBroadcastRev) {
          broadcastDelta(parsed.proactive_rev);
        }
      } catch (err) {
        console.error("[preview-server] external daemon status watch error:", err instanceof Error ? err.message : err);
      }
    }, 3000);
    statusWatchTimer.unref();
  }

  server.on("close", () => {
    bridge.close();
    if (daemonTimer) {
      clearInterval(daemonTimer);
      daemonTimer = null;
    }
    if (statusWatchTimer) {
      clearInterval(statusWatchTimer);
      statusWatchTimer = null;
    }
    for (const client of sseClients) {
      try {
        client.end();
      } catch {
        // ignore closed client
      }
    }
    sseClients.clear();
  });

  return server;
}

if (import.meta.url === `file://${process.argv[1]}`) {
  const port = Number(process.env.PORT || 4173);
  const dbPath = process.env.WESLACK_DB_PATH || join(ROOT, ".weslack-data", "weslack.db");
  const externalDaemon = process.env.WESLACK_EXTERNAL_DAEMON === "1";
  const server = createSidecarPreviewServer({
    dbPath,
    enableDaemon: !externalDaemon,
    externalDaemonWatcher: externalDaemon,
  });
  server.listen(port, "127.0.0.1", () => {
    console.log(`WeSlack sidecar preview listening at http://127.0.0.1:${port}`);
  });
}
