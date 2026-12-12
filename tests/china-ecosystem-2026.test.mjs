import assert from "node:assert/strict";
import { chmod, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { createSidecarPreviewServer } from "../scripts/preview-server.mjs";

test("2026 China Ecosystem Personal Agent E2E: presets, persona, brief, WeCom/DingTalk, .ics, and bundle handoff", async () => {
  const tempDir = await mkdtemp(join(tmpdir(), "weslack-cn2026-e2e-"));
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
if [ "$1" = "favorites" ]; then
  echo '{"count":1,"favorites":[{"id":"9001","type":"文章","time":"2026-12-13 08:00","summary":"2026 中国制造出海报价核对清单","from":"陈顾问","source_chat":"外贸协同群"}]}'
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

  const rpc = async (method, params = {}) => {
    const res = await fetch(`${baseUrl}/api/rpc`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ method, params }),
    });
    assert.equal(res.status, 200);
    return res.json();
  };

  try {
    const boot = await rpc("bootstrap", { auto_seed: true });
    assert.equal(boot.ok, true);
    assert.ok(Array.isArray(boot.data.provider_presets) && boot.data.provider_presets.length >= 8);
    assert.ok(boot.data.provider_presets.some((p) => p.preset_id === "cn-deepseek"));
    assert.ok(boot.data.provider_presets.some((p) => p.preset_id === "cn-qwen"));
    assert.ok(boot.data.agent_persona && typeof boot.data.agent_persona.reply_style === "string");

    const savedPersona = await rpc("save_agent_persona", {
      persona: {
        owner_name: "凯文",
        role_title: "业务负责人",
        organization: "沐言科技",
        reply_style: "结论先行，简练真人微信口吻",
        taboo_redlines: "报价签约一律人工拍板",
        focus_priorities: "客户交付与商机推进",
        updated_ts: 0,
      },
    });
    assert.equal(savedPersona.ok, true, JSON.stringify(savedPersona));
    assert.equal(savedPersona.data.persona.owner_name, "凯文");

    const brief = await rpc("generate_personal_brief", {});
    assert.equal(brief.ok, true, JSON.stringify(brief));
    assert.match(brief.data.brief.headline, /今日分身简报/);

    const pushedBrief = await rpc("push_personal_brief", { target: "wecom", dry_run: true });
    assert.equal(pushedBrief.ok, true, JSON.stringify(pushedBrief));
    assert.equal(pushedBrief.data.receipt.mapped_payload.weslack_schema, "wecom-brief-bridge/v1");

    const firstTodoId = boot.data.todos[0].todo_id;
    const dingTodo = await rpc("push_todo_external", {
      todo_id: firstTodoId,
      target: "dingtalk",
      dry_run: true,
    });
    assert.equal(dingTodo.ok, true, JSON.stringify(dingTodo));
    assert.equal(dingTodo.data.receipt.mapped_payload.weslack_schema, "dingtalk-bot-bridge/v1");

    const ics = await rpc("export_todo_ics", { todo_id: firstTodoId, open_in_finder: false });
    assert.equal(ics.ok, true, JSON.stringify(ics));
    assert.match(ics.data.calendar.ics_path, /\.ics$/);

    const fav = await rpc("sync_wechat_favorites", { limit: 10 });
    assert.equal(fav.ok, true, JSON.stringify(fav));
    assert.equal(fav.data.imported, 1);

    const bundle = await rpc("agent_handoff_stage", {
      mode: "bundle_handoff",
      text: "收到，合同修订要点和附件已备好，请查收。",
      file_path: ics.data.calendar.ics_path,
      activate_wechat: true,
    });
    assert.equal(bundle.ok, true, JSON.stringify(bundle));
    assert.equal(bundle.data.staged.mode, "bundle_handoff");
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
