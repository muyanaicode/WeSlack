import { execFile } from "node:child_process";
import { existsSync, statSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { extname, join, normalize, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";

const execFileAsync = promisify(execFile);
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

export function createSidecarPreviewServer({
  dbPath = join(ROOT, ".weslack-data", "weslack.db"),
} = {}) {
  return createServer(async (req, res) => {
    try {
      const reqUrl = new URL(req.url || "/", "http://127.0.0.1");

      if (req.method === "POST" && reqUrl.pathname === "/api/rpc") {
        const chunks = [];
        for await (const chunk of req) {
          chunks.push(chunk);
        }
        const bodyRaw = Buffer.concat(chunks).toString("utf8") || "{}";
        const parsed = JSON.parse(bodyRaw);
        const method = String(parsed.method || "bootstrap");
        const paramsJson = JSON.stringify(parsed.params || {});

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

        const { stdout } = await execFileAsync(cliBin, [
          "rpc",
          "--db",
          dbPath,
          "--method",
          method,
          "--params",
          paramsJson,
        ]);
        res.writeHead(200, { "Content-Type": "application/json; charset=utf-8" });
        res.end(stdout.trim());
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
      res.writeHead(200, { "Content-Type": mime });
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
}

if (import.meta.url === `file://${process.argv[1]}`) {
  const port = Number(process.env.PORT || 4173);
  const dbPath = process.env.WESLACK_DB_PATH || join(ROOT, ".weslack-data", "weslack.db");
  const server = createSidecarPreviewServer({ dbPath });
  server.listen(port, "127.0.0.1", () => {
    console.log(`WeSlack sidecar preview listening at http://127.0.0.1:${port}`);
  });
}
