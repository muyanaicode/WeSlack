import assert from "node:assert/strict";
import { chmod, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { createSidecarPreviewServer } from "../scripts/preview-server.mjs";

test("Proactive Agentic workflow: subscriptions, materials quick-send, reminders, family lock and SSE", async () => {
  const tempDir = await mkdtemp(join(tmpdir(), "weslack-proactive-e2e-"));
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
    // 1. Bootstrap seeds proactive items, subscriptions and quick-send materials
    const bootRes = await fetch(`${baseUrl}/api/rpc`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ method: "bootstrap", params: { auto_seed: true } }),
    });
    assert.equal(bootRes.status, 200);
    const bootJson = await bootRes.json();
    assert.equal(bootJson.ok, true);
    assert.ok(Array.isArray(bootJson.data.proactive_items) && bootJson.data.proactive_items.length >= 1);
    assert.ok(Array.isArray(bootJson.data.subscriptions) && bootJson.data.subscriptions.length >= 2);
    assert.ok(Array.isArray(bootJson.data.materials) && bootJson.data.materials.length >= 3);

    // 2. Manual natural-language timed reminder + snooze + done
    const remRes = await fetch(`${baseUrl}/api/rpc`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        method: "create_manual_reminder",
        params: { title: "明天下午3点跟进核心客户报价确认" },
      }),
    });
    const remJson = await remRes.json();
    assert.equal(remJson.ok, true);
    assert.ok(remJson.data.item.remind_at_ts > 0);

    const snoozeRes = await fetch(`${baseUrl}/api/rpc`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        method: "act_proactive_item",
        params: { item_id: remJson.data.item.item_id, action: "snooze", snooze_preset: "30m" },
      }),
    });
    const snoozeJson = await snoozeRes.json();
    assert.equal(snoozeJson.ok, true);
    assert.equal(snoozeJson.data.item.status, "snoozed");

    const doneRes = await fetch(`${baseUrl}/api/rpc`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        method: "act_proactive_item",
        params: { item_id: remJson.data.item.item_id, action: "done" },
      }),
    });
    const doneJson = await doneRes.json();
    assert.equal(doneJson.ok, true);
    assert.equal(doneJson.data.item.status, "done");

    // 3. Quick-send material registration & clipboard_file staging
    const samplePdf = join(tempDir, "company-profile.pdf");
    await writeFile(samplePdf, "%PDF-1.4 sample", "utf8");
    const matRes = await fetch(`${baseUrl}/api/rpc`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        method: "upsert_material",
        params: {
          title: "企业能力画册 PDF",
          kind: "file",
          file_path: samplePdf,
          content_or_url: "您好，附上公司能力画册请查收。",
          tags: "画册 案例 介绍",
        },
      }),
    });
    const matJson = await matRes.json();
    assert.equal(matJson.ok, true);

    const stageRes = await fetch(`${baseUrl}/api/rpc`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        method: "stage_material_send",
        params: { asset_id: matJson.data.material.asset_id, mode: "clipboard_file" },
      }),
    });
    const stageJson = await stageRes.json();
    assert.equal(stageJson.ok, true);
    assert.equal(stageJson.data.staged.asset.use_count, 1);

    // 4. Circle tier switching -> family_inner hard privacy lock blocks external Feishu export
    const firstTodo = bootJson.data.todos[0];
    const circRes = await fetch(`${baseUrl}/api/rpc`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        method: "set_session_circle",
        params: { session_id: firstTodo.session_id, circle: "family_inner" },
      }),
    });
    const circJson = await circRes.json();
    assert.equal(circJson.ok, true);
    assert.equal(circJson.data.session.circle, "family_inner");

    const blockedFamilyPush = await fetch(`${baseUrl}/api/rpc`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        method: "push_todo_external",
        params: { todo_id: firstTodo.todo_id, target: "feishu", dry_run: true },
      }),
    });
    const blockedFamilyJson = await blockedFamilyPush.json();
    assert.equal(blockedFamilyJson.ok, false);
    assert.ok(blockedFamilyJson.error.message.includes("家人与至亲"));

    // 5. SSE live events endpoint responds with text/event-stream
    const ac = new AbortController();
    const sseRes = await fetch(`${baseUrl}/api/events`, { signal: ac.signal });
    assert.equal(sseRes.status, 200);
    assert.ok((sseRes.headers.get("content-type") || "").includes("text/event-stream"));
    ac.abort();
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
