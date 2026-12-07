import assert from "node:assert/strict";
import { chmod, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { createSidecarPreviewServer } from "../scripts/preview-server.mjs";

async function rpc(baseUrl, method, params = {}) {
  const res = await fetch(`${baseUrl}/api/rpc`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ method, params }),
  });
  assert.equal(res.status, 200, `HTTP status for ${method}`);
  return await res.json();
}

test("Virtual #Channels E2E: bootstrap, 2.B triage confirmation, split, assign, undo, channel search & family lock", async () => {
  const tempDir = await mkdtemp(join(tmpdir(), "weslack-vchannels-e2e-"));
  const dbPath = join(tempDir, "test.db");
  const providerCfgPath = join(tempDir, "provider-config.json");
  const mockVaultBin = join(tempDir, "mock-wechat-vault.sh");

  const baseTs = 1796518000;
  const mockSessions = JSON.stringify([
    {
      username: "wxid_pan_partner",
      chat: "潘立锋",
      is_group: false,
      timestamp: baseTs + 3600,
    },
  ]);
  const mockHistory = JSON.stringify({
    username: "wxid_pan_partner",
    chat: "潘立锋",
    messages: [
      {
        local_id: 101,
        db: "message_0.db",
        local_type: 1,
        sender: "潘立锋",
        sender_username: "wxid_pan_partner",
        content: "范总，看下这个客户官网 http://www.zyjcxs.com/ 做橡胶密封件的",
        timestamp: baseTs + 100,
      },
      {
        local_id: 102,
        db: "message_0.db",
        local_type: 49,
        sender: "潘立锋",
        sender_username: "wxid_pan_partner",
        content: "<title>Grace Qian和潘立锋的聊天记录</title> 中企动力报价49980五年，帮看下怎么打",
        timestamp: baseTs + 180,
      },
      {
        local_id: 103,
        db: "message_0.db",
        local_type: 1,
        sender: "潘立锋",
        sender_username: "wxid_pan_partner",
        content: "还有另一家湖北生物客户 https://www.whdsbio.com/ 也在问出海站",
        timestamp: baseTs + 260,
      },
    ],
  });

  await writeFile(
    mockVaultBin,
    `#!/bin/sh
if [ "$1" = "status" ]; then
  echo '{"exists":true,"databases":[{"path":"message/message_0.db","available":true},{"path":"session/session.db","available":true}]}'
  exit 0
fi
if [ "$1" = "sessions" ]; then
  cat <<'EOF'
${mockSessions}
EOF
  exit 0
fi
if [ "$1" = "history" ]; then
  cat <<'EOF'
${mockHistory}
EOF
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
    // 1. Bootstrap returns built-in triage inbox & initial channels
    const boot = await rpc(baseUrl, "bootstrap", { auto_seed: true });
    assert.equal(boot.ok, true);
    assert.ok(Array.isArray(boot.data.channels));
    assert.ok(
      boot.data.channels.some((c) => c.channel_id === "ch-inbox-triage"),
      "bootstrap must include ch-inbox-triage",
    );

    // Enable a whitelisted family session so ch-family-private is materialized for lock testing
    const wlFam = await rpc(baseUrl, "set_session_whitelist", {
      session_id: "grp-private-03",
      whitelisted: true,
    });
    assert.equal(wlFam.ok, true);
    const circleFam = await rpc(baseUrl, "set_session_circle", {
      session_id: "grp-private-03",
      circle: "family_inner",
    });
    assert.equal(circleFam.ok, true);
    assert.ok(
      circleFam.data.channels.some((c) => c.channel_id === "ch-family-private"),
      "whitelisted family_inner session must create ch-family-private",
    );

    // 2. Import multiplexed partner session, mark partner role, sync messages
    const syncSess = await rpc(baseUrl, "sync_vault_sessions", { limit: 20 });
    assert.equal(syncSess.ok, true);

    const markPartner = await rpc(baseUrl, "upsert_contact", {
      contact_id: "wxid_pan_partner",
      display_name: "潘立锋",
      role_hint: "销售渠道合作伙伴",
      ensure_partner_session: true,
      whitelisted: true,
    });
    assert.equal(markPartner.ok, true);

    const syncHist = await rpc(baseUrl, "sync_vault_history", {
      session_id: "wxid_pan_partner",
      limit: 50,
    });
    assert.equal(syncHist.ok, true);

    // 3. Decision 2.B: zyjcxs.com & whdsbio.com must NOT silently create channels;
    //    instead they land in ch-inbox-triage with proposed_channel drafts
    const listBefore = await rpc(baseUrl, "list_channels", {});
    assert.equal(listBefore.ok, true);
    assert.equal(
      listBefore.data.channels.some((c) => c.primary_domain === "zyjcxs.com"),
      false,
      "unregistered domain must not silently auto-create a channel",
    );

    const triageRes = await rpc(baseUrl, "select_channel", { channel_id: "ch-inbox-triage" });
    assert.equal(triageRes.ok, true);
    const zySpan = triageRes.data.spans.find((s) => s.proposed_channel?.primary_domain === "zyjcxs.com");
    const dsSpan = triageRes.data.spans.find((s) => s.proposed_channel?.primary_domain === "whdsbio.com");
    assert.ok(zySpan, "expected zyjcxs.com proposed channel span in triage inbox");
    assert.ok(dsSpan, "expected whdsbio.com proposed channel span in triage inbox");
    assert.ok(
      zySpan.proposed_channel.candidate_people.includes("Grace Qian"),
      "expected Grace Qian as candidate person on zyjcxs.com span",
    );
    assert.equal(zySpan.message_count, 2, "zyjcxs.com span should contain both 101 and 102");

    // 4. Confirm Decision 2.B proposal -> creates #枣阳军创, binds domain + Grace Qian
    const confirmRes = await rpc(baseUrl, "confirm_proposed_channel", {
      span_id: zySpan.span_id,
      display_name: "枣阳军创",
      primary_domain: "zyjcxs.com",
      bind_people: ["Grace Qian"],
    });
    assert.equal(confirmRes.ok, true);
    const zyChannelId = confirmRes.data.channel.channel_id;
    assert.equal(confirmRes.data.channel.display_name, "枣阳军创");
    assert.equal(confirmRes.data.channel.primary_domain, "zyjcxs.com");
    assert.equal(confirmRes.data.spans.length, 1);

    // 5. Channel-scoped hybrid_search only returns messages inside #枣阳军创
    const scopedSearch = await rpc(baseUrl, "hybrid_search", {
      query: "中企动力 49980",
      channel_id: zyChannelId,
      top_k: 5,
    });
    assert.equal(scopedSearch.ok, true);
    assert.ok(scopedSearch.data.hits.length >= 1, "expected hit inside #枣阳军创");
    assert.ok(
      scopedSearch.data.hits.every((h) => !h.message.display_text.includes("whdsbio")),
      "channel-scoped search must exclude other channels",
    );

    // 6. Split multi-message span at 2nd message, then assign tail, then undo
    const splitTargetMsgId = confirmRes.data.spans[0].message_ids[1];
    const splitRes = await rpc(baseUrl, "split_message_span", {
      span_id: zySpan.span_id,
      split_at_message_id: splitTargetMsgId,
      target_channel_id: "ch-inbox-triage",
    });
    assert.equal(splitRes.ok, true);
    assert.equal(splitRes.data.head_span.message_count, 1);
    assert.equal(splitRes.data.tail_span.message_count, 1);
    assert.equal(splitRes.data.tail_span.channel_id, "ch-inbox-triage");

    const createManual = await rpc(baseUrl, "create_channel", {
      display_name: "湖北新德晟",
      primary_domain: "whdsbio.com",
    });
    assert.equal(createManual.ok, true);
    const dsChannelId = createManual.data.channel.channel_id;

    // 7. Family hard isolation: business span cannot be assigned to ch-family-private
    const illegalBind = await rpc(baseUrl, "assign_span_channel", {
      span_id: splitRes.data.tail_span.span_id,
      target_channel_id: "ch-family-private",
    });
    assert.equal(illegalBind.ok, false, "business span must be blocked from family_private channel");

    // 8. Legal assign + 1-click Undo restores previous channel
    const assignRes = await rpc(baseUrl, "assign_span_channel", {
      span_id: splitRes.data.tail_span.span_id,
      target_channel_id: dsChannelId,
    });
    assert.equal(assignRes.ok, true);
    assert.equal(assignRes.data.span.channel_id, dsChannelId);

    const undoRes = await rpc(baseUrl, "undo_channel_op", { op_id: assignRes.data.op.op_id });
    assert.equal(undoRes.ok, true);
    assert.equal(undoRes.data.undone_op.prev_channel_id, "ch-inbox-triage");

    // 9. Anchor add & delete
    const addAnc = await rpc(baseUrl, "upsert_channel_anchor", {
      channel_id: zyChannelId,
      anchor_type: "company_name",
      anchor_value: "军创橡塑",
    });
    assert.equal(addAnc.ok, true);
    const delAnc = await rpc(baseUrl, "delete_channel_anchor", {
      anchor_id: addAnc.data.anchor.anchor_id,
    });
    assert.equal(delAnc.ok, true);
    assert.equal(delAnc.data.deleted, true);
  } finally {
    server.close();
    if (prevVaultBin === undefined) delete process.env.WESLACK_VAULT_BIN;
    else process.env.WESLACK_VAULT_BIN = prevVaultBin;
    if (prevCfgPath === undefined) delete process.env.WESLACK_CONFIG;
    else process.env.WESLACK_CONFIG = prevCfgPath;
    if (prevNoOsa === undefined) delete process.env.WESLACK_NO_OSASCRIPT;
    else process.env.WESLACK_NO_OSASCRIPT = prevNoOsa;
    await rm(tempDir, { recursive: true, force: true });
  }
});
