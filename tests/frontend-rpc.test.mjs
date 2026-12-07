import assert from "node:assert/strict";
import { chmod, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { createSidecarPreviewServer } from "../scripts/preview-server.mjs";

// guard: allow inject portable mock WESLACK_VAULT_BIN so clean GitHub Actions runners pass without host ~/.local/bin/wechat-vault
test("Sidecar preview RPC bridge connects end-to-end to Rust SQLite hybrid store", async () => {
  const tempDir = await mkdtemp(join(tmpdir(), "weslack-fe-rpc-"));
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
  process.env.WESLACK_VAULT_BIN = mockVaultBin;
  process.env.WESLACK_CONFIG = providerCfgPath;
  const server = createSidecarPreviewServer({ dbPath });

  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const address = server.address();
  const port = typeof address === "object" && address ? address.port : 0;
  const baseUrl = `http://127.0.0.1:${port}`;

  try {
    // 1. Bootstrap seeds demo workspace and returns clusters + todos + provider_settings + entries + snap plan
    const bootRes = await fetch(`${baseUrl}/api/rpc`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ method: "bootstrap", params: { auto_seed: true } }),
    });
    assert.equal(bootRes.status, 200);
    const bootJson = await bootRes.json();
    assert.equal(bootJson.ok, true);
    assert.ok(bootJson.data.clusters.length >= 2);
    assert.ok(bootJson.data.todos.length >= 2);
    assert.equal(bootJson.data.provider_settings.active, "local");
    assert.equal(bootJson.data.provider_settings.leaves_computer, false);
    assert.equal("api_key" in bootJson.data.provider_settings.providers.byok, false);
    assert.ok(Array.isArray(bootJson.data.entries) && bootJson.data.entries.length >= 1);
    assert.equal(typeof bootJson.data.vault_status.cli_installed, "boolean");
    assert.equal(bootJson.data.vault_status.cli_installed, true);
    assert.equal(bootJson.data.vault_status.vault_ready, true);

    // 2. Non-whitelisted session returns structured self-healing error ERR_SESSION_NOT_WHITELISTED
    const blockedRes = await fetch(`${baseUrl}/api/rpc`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        method: "select_session",
        params: { session_id: "grp-private-03" },
      }),
    });
    const blockedJson = await blockedRes.json();
    assert.equal(blockedJson.ok, false);
    assert.equal(blockedJson.error.error_code, "ERR_SESSION_NOT_WHITELISTED");

    // 3. Hybrid search returns exact FOB quote message via Jieba + Vector RRF
    const searchRes = await fetch(`${baseUrl}/api/rpc`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        method: "hybrid_search",
        params: { query: "宁波港不锈钢铰链FOB报价", top_k: 5 },
      }),
    });
    const searchJson = await searchRes.json();
    assert.equal(searchJson.ok, true);
    assert.equal(searchJson.data.hits[0].message.message_id, "m-101");

    // 4. Push Todo preview generates Feishu Bitable JSON mapping
    const firstTodoId = bootJson.data.todos[0].todo_id;
    const pushRes = await fetch(`${baseUrl}/api/rpc`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        method: "push_todo_external",
        params: { todo_id: firstTodoId, target: "feishu", dry_run: true },
      }),
    });
    const pushJson = await pushRes.json();
    assert.equal(pushJson.ok, true);
    assert.equal(
      pushJson.data.receipt.mapped_payload.weslack_schema,
      "feishu-bitable-bridge/v1",
    );

    // 5. Paste deep analysis extracts facts/risks/todos, searches archive, and promotes todos
    const pasteRes = await fetch(`${baseUrl}/api/rpc`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        method: "analyze_text",
        params: {
          chat: "报价定版核对群",
          text: "张三（销售）：群里同时有「最终版」和「最终确认版0606」两份报价单，上次发错版本赔了违约金。\n李财务（核算）：昨晚核定单价定死为 RMB 24.5/件，请今天 18:00前发群里确认。",
        },
      }),
    });
    const pasteJson = await pasteRes.json();
    assert.equal(pasteJson.ok, true);
    assert.ok(pasteJson.data.entry.deep.facts.length >= 1);
    assert.ok(pasteJson.data.entry.deep.risks.length >= 1);
    assert.ok(pasteJson.data.entry.todos.length >= 1);

    const listRes = await fetch(`${baseUrl}/api/rpc`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        method: "list_entries",
        params: { query: "最终确认版0606 RMB" },
      }),
    });
    const listJson = await listRes.json();
    assert.equal(listJson.ok, true);
    assert.equal(listJson.data.entries.length, 1);

    const promoteRes = await fetch(`${baseUrl}/api/rpc`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        method: "promote_entry_todos",
        params: { id: pasteJson.data.entry.id },
      }),
    });
    const promoteJson = await promoteRes.json();
    assert.equal(promoteJson.ok, true);
    assert.ok(promoteJson.data.promoted >= 1);

    // 6. Proactive Agentic workflow: subscriptions, materials quick-send, manual reminder, circle lock & SSE
    assert.ok(Array.isArray(bootJson.data.proactive_items) && bootJson.data.proactive_items.length >= 1);
    assert.ok(Array.isArray(bootJson.data.subscriptions) && bootJson.data.subscriptions.length >= 2);
    assert.ok(Array.isArray(bootJson.data.materials) && bootJson.data.materials.length >= 3);

    // 6a. Manual natural-language timed reminder + snooze + done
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

    // 6b. Quick-send material staging (file + text) with WESLACK_NO_OSASCRIPT=1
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
    const prevNoOsa = process.env.WESLACK_NO_OSASCRIPT;
    process.env.WESLACK_NO_OSASCRIPT = "1";
    const stageRes = await fetch(`${baseUrl}/api/rpc`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        method: "stage_material_send",
        params: { asset_id: matJson.data.material.asset_id, mode: "clipboard_file" },
      }),
    });
    if (prevNoOsa === undefined) delete process.env.WESLACK_NO_OSASCRIPT;
    else process.env.WESLACK_NO_OSASCRIPT = prevNoOsa;
    const stageJson = await stageRes.json();
    assert.equal(stageJson.ok, true);
    assert.equal(stageJson.data.staged.asset.use_count, 1);

    // 6c. Circle tier switching -> family_inner privacy lock blocks external Feishu export
    const firstTodoSessionId = bootJson.data.todos[0].session_id;
    const circRes = await fetch(`${baseUrl}/api/rpc`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        method: "set_session_circle",
        params: { session_id: firstTodoSessionId, circle: "family_inner" },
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
        params: { todo_id: firstTodoId, target: "feishu", dry_run: true },
      }),
    });
    const blockedFamilyJson = await blockedFamilyPush.json();
    assert.equal(blockedFamilyJson.ok, false);
    assert.ok(blockedFamilyJson.error.message.includes("家人与至亲"));

    // 6d. Verify SSE live events endpoint responds with text/event-stream
    const ac = new AbortController();
    const sseRes = await fetch(`${baseUrl}/api/events`, { signal: ac.signal });
    assert.equal(sseRes.status, 200);
    assert.ok((sseRes.headers.get("content-type") || "").includes("text/event-stream"));
    ac.abort();
  } finally {
    if (prevVaultBin === undefined) {
      delete process.env.WESLACK_VAULT_BIN;
    } else {
      process.env.WESLACK_VAULT_BIN = prevVaultBin;
    }
    if (prevCfgPath === undefined) {
      delete process.env.WESLACK_CONFIG;
    } else {
      process.env.WESLACK_CONFIG = prevCfgPath;
    }
    await new Promise((resolve) => server.close(resolve));
    await rm(tempDir, { recursive: true, force: true });
  }
});
