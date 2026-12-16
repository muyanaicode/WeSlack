import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { createSidecarPreviewServer } from "../scripts/preview-server.mjs";

test("Chief-of-Staff bootstrap, sanitize_personal_agent, and filehelper_poll RPC contract", async () => {
  const tempDir = await mkdtemp(join(tmpdir(), "weslack-chief-rpc-"));
  const dbPath = join(tempDir, "test.db");
  // 隔离公司运行时：rpc-stdio 子进程继承 env，filehelper_poll 的队列归档绝不能触碰真实 auto-queue/company_daemon.db。
  const companyEnv = {
    WESLACK_COMPANY_AUTO_QUEUE_DIR: join(tempDir, "company-queue"),
    COMPANY_RUNTIME_DIR: join(tempDir, "company-runtime"),
    WESLACK_LOCAL_DAEMON_URL: "http://127.0.0.1:1",
    WESLACK_LOCAL_DAEMON_TOKEN: "test-token",
    WESLACK_COMPANY_DAEMON_SCRIPT: "/usr/bin/true",
  };
  const prevEnv = {};
  for (const [key, value] of Object.entries(companyEnv)) {
    prevEnv[key] = process.env[key];
    process.env[key] = value;
  }

  const server = createSidecarPreviewServer({ dbPath });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const { port } = server.address();
  const baseUrl = `http://127.0.0.1:${port}`;

  const rpc = async (method, params = {}) => {
    const res = await fetch(`${baseUrl}/api/rpc`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ method, params }),
    });
    return res.json();
  };

  try {
    // 1. Bootstrap must expose persistent Chief-of-Staff chat & owner voice profile
    const boot = await rpc("bootstrap", { auto_seed: true });
    assert.equal(boot.ok, true);
    assert.equal(boot.data.chief_chat_id, "chat-chief-of-staff");
    assert.ok(Array.isArray(boot.data.chief_turns), "bootstrap must include chief_turns array");
    assert.ok(boot.data.owner_voice_profile, "bootstrap must include owner_voice_profile");
    assert.equal(typeof boot.data.owner_voice_profile.detected_owner_name, "string");
    assert.ok(
      boot.data.agent_chats.some((c) => c.chat_id === "chat-chief-of-staff"),
      "agent_chats must include persistent Chief-of-Staff chat",
    );

    // 2. sanitize_personal_agent RPC returns structured hygiene report + owner_voice_profile
    const clean = await rpc("sanitize_personal_agent", {});
    assert.equal(clean.ok, true);
    assert.ok(clean.data.report, "sanitize_personal_agent must return hygiene report");
    assert.equal(typeof clean.data.report.resolved_proactive_items, "number");
    assert.equal(typeof clean.data.report.purged_garbage_memories, "number");
    assert.ok(clean.data.owner_voice_profile, "sanitize_personal_agent must refresh voice profile");

    // 3. filehelper_poll RPC works cleanly even when filehelper session is not yet present
    const fh = await rpc("filehelper_poll", { force_latest: false });
    assert.equal(fh.ok, true);
    assert.ok(Array.isArray(fh.data.receipts), "filehelper_poll must return receipts array");
    assert.equal(fh.data.chief_chat_id, "chat-chief-of-staff");
    assert.ok(Array.isArray(fh.data.chief_turns), "filehelper_poll must return chief_turns");
  } finally {
    await new Promise((resolve) => server.close(resolve));
    for (const [key, value] of Object.entries(prevEnv)) {
      if (value === undefined) delete process.env[key];
      else process.env[key] = value;
    }
    await rm(tempDir, { recursive: true, force: true });
  }
});
