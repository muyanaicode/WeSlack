import assert from "node:assert/strict";
import { chmod, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { createSidecarPreviewServer } from "../scripts/preview-server.mjs";

test("Personal Agent E2E: bootstrap memory_profiles & agent_skills, synthesize/upsert memory, and 2s handoff stage", async () => {
  const tempDir = await mkdtemp(join(tmpdir(), "weslack-pa-e2e-"));
  const dbPath = join(tempDir, "test.db");
  const providerCfgPath = join(tempDir, "provider-config.json");
  const mockVaultBin = join(tempDir, "mock-wechat-vault.sh");
  await writeFile(
    mockVaultBin,
    `#!/bin/sh
if [ "$1" = "status" ]; then
  echo '{"exists":true,"databases":[{"path":"message/message_0.db","available":true},{"path":"session/session.db","available":true}]}'
  exit 0
fi
echo '[]'
`,
    "utf8",
  );
  await chmod(mockVaultBin, 0o755);

  const prevVaultBin = process.env.WESLACK_VAULT_BIN;
  const prevCfgPath = process.env.WESLACK_CONFIG;
  const prevNoOsa = process.env.WESLACK_NO_OSASCRIPT;
  process.env.WESLACK_VAULT_BIN = mockVaultBin;
  process.env.WESLACK_CONFIG = providerCfgPath;
  process.env.WESLACK_NO_OSASCRIPT = "1";

  const server = createSidecarPreviewServer({ dbPath });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const address = server.address();
  const port = typeof address === "object" && address ? address.port : 0;
  const baseUrl = `http://127.0.0.1:${port}`;

  try {
    const bootRes = await fetch(`${baseUrl}/api/rpc`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ method: "bootstrap", params: { auto_seed: true } }),
    });
    assert.equal(bootRes.status, 200);
    const bootJson = await bootRes.json();
    assert.equal(bootJson.ok, true);
    assert.ok(Array.isArray(bootJson.data.memory_profiles) && bootJson.data.memory_profiles.length >= 1);
    assert.ok(Array.isArray(bootJson.data.agent_skills));

    const synthRes = await fetch(`${baseUrl}/api/rpc`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ method: "synthesize_memories", params: {} }),
    });
    const synthJson = await synthRes.json();
    assert.equal(synthJson.ok, true, JSON.stringify(synthJson));
    assert.ok(Array.isArray(synthJson.data.memories) && synthJson.data.memories.length >= 1);

    const upsertMemRes = await fetch(`${baseUrl}/api/rpc`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        method: "upsert_memory",
        params: {
          kind: "person",
          title: "老陈",
          subtitle: "法务合作方",
          summary: "框架合同对接人",
          manual_notes: "条款修改先给要点清单",
          pinned: true,
        },
      }),
    });
    const upsertMemJson = await upsertMemRes.json();
    assert.equal(upsertMemJson.ok, true, JSON.stringify(upsertMemJson));
    assert.equal(upsertMemJson.data.memory.manual_notes, "条款修改先给要点清单");

    const handoffRes = await fetch(`${baseUrl}/api/rpc`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        method: "agent_handoff_stage",
        params: {
          mode: "copy_reply",
          text: "老陈您好，框架合同结算与违约条款修订要点已整理好，请查收。",
          activate_wechat: true,
        },
      }),
    });
    const handoffJson = await handoffRes.json();
    assert.equal(handoffJson.ok, true, JSON.stringify(handoffJson));
    assert.equal(handoffJson.data.staged.mode, "copy_reply");
  } finally {
    if (prevVaultBin === undefined) delete process.env.WESLACK_VAULT_BIN;
    else process.env.WESLACK_VAULT_BIN = prevVaultBin;
    if (prevCfgPath === undefined) delete process.env.WESLACK_CONFIG;
    else process.env.WESLACK_CONFIG = prevCfgPath;
    if (prevNoOsa === undefined) delete process.env.WESLACK_NO_OSASCRIPT;
    else process.env.WESLACK_NO_OSASCRIPT = prevNoOsa;
    await new Promise((resolve) => server.close(resolve));
    await rm(tempDir, { recursive: true, force: true });
  }
});
