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
    const fakeAcp = join(tempDir, "fake-acp-agent.sh");
    await writeFile(
      fakeAcp,
      `#!/bin/sh
while IFS= read -r line; do
  id=$(printf '%s' "$line" | grep -o '"id":[0-9][0-9]*' | head -1 | cut -d: -f2)
  case "$line" in
    *'"initialize"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentCapabilities":{}}}\n' "$id" ;;
    *'"session/new"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"fake-acp-session"}}\n' "$id" ;;
    *'"session/prompt"'*)
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"已读取老陈的框架合同，列出结算与违约条款差异"}}}}\n'
      printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id" ;;
  esac
done
`,
      "utf8",
    );
    await chmod(fakeAcp, 0o755);
    const acpConfig = join(tempDir, "acp-agents.json");
    await writeFile(
      acpConfig,
      JSON.stringify({ agents: [{ id: "claude", label: "替身 ACP", command: [fakeAcp] }] }),
      "utf8",
    );
    const prevAcpCfg = process.env.WESLACK_AGENTS_CONFIG;
    process.env.WESLACK_AGENTS_CONFIG = acpConfig;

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
    assert.ok(Array.isArray(bootJson.data.memory_profiles) && bootJson.data.memory_profiles.length >= 1);
    assert.ok(Array.isArray(bootJson.data.agent_skills));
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

    // 6. 本机智能体对话（ACP 常驻会话）：建会话 → 预览随附上下文 → 发一句话走替身 ACP agent
    const chatCreateRes = await fetch(`${baseUrl}/api/rpc`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        method: "agent_chat_create",
        params: { session_id: "grp-overseas-01", channel_id: "", agent: "claude" },
      }),
    });
    const chatCreateJson = await chatCreateRes.json();
    assert.equal(chatCreateJson.ok, true, JSON.stringify(chatCreateJson));
    assert.ok(chatCreateJson.data.chat.chat_id.startsWith("chat-"));
    assert.ok(Array.isArray(chatCreateJson.data.context));

    const chatId = chatCreateJson.data.chat.chat_id;
    const chatSendRes = await fetch(`${baseUrl}/api/rpc`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        method: "agent_chat_send",
        params: { chat_id: chatId, text: "把老陈的框架合同审一遍", agent: "claude" },
      }),
    });
    const chatSendJson = await chatSendRes.json();
    assert.equal(chatSendJson.ok, true, JSON.stringify(chatSendJson));
    assert.equal(chatSendJson.data.turn.status, "running");

    // ACP 轮次在后台线程完成：轮询 agent_chat_turns 直到出正文。
    let finalTurn = null;
    for (let i = 0; i < 60; i += 1) {
      await new Promise((r) => setTimeout(r, 100));
      const turnsRes = await fetch(`${baseUrl}/api/rpc`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ method: "agent_chat_turns", params: { chat_id: chatId } }),
      });
      const turnsJson = await turnsRes.json();
      const agentTurn = turnsJson.data.turns.filter((t) => t.role === "agent").at(-1);
      if (agentTurn && agentTurn.status !== "running") {
        finalTurn = agentTurn;
        break;
      }
    }
    assert.ok(finalTurn, "ACP 轮次应落地");
    assert.equal(finalTurn.status, "done");
    assert.match(finalTurn.content, /老陈的框架合同/);

    // 7. Personal Agent 长期记忆合成/人工备注写入与 2 秒回传闭环 RPC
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

    const prevNoOsa = process.env.WESLACK_NO_OSASCRIPT;
    process.env.WESLACK_NO_OSASCRIPT = "1";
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
    if (prevNoOsa === undefined) delete process.env.WESLACK_NO_OSASCRIPT;
    else process.env.WESLACK_NO_OSASCRIPT = prevNoOsa;
    const handoffJson = await handoffRes.json();
    assert.equal(handoffJson.ok, true, JSON.stringify(handoffJson));
    assert.equal(handoffJson.data.staged.mode, "copy_reply");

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
    if (prevAcpCfg === undefined) {
      delete process.env.WESLACK_AGENTS_CONFIG;
    } else {
      process.env.WESLACK_AGENTS_CONFIG = prevAcpCfg;
    }
    await new Promise((resolve) => server.close(resolve));
    await rm(tempDir, { recursive: true, force: true });
  }
});
