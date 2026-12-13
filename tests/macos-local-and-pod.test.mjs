import assert from "node:assert/strict";
import { chmod, mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { createSidecarPreviewServer } from "../scripts/preview-server.mjs";

test("macOS LocalAgent direct reasoning, local_runtime_status, and Hardware Pod OCR interlock E2E", async () => {
  const tempDir = await mkdtemp(join(tmpdir(), "weslack-local-pod-e2e-"));
  const dbPath = join(tempDir, "test.db");
  const cfgPath = join(tempDir, "provider-config.json");
  const secretPath = join(tempDir, "pod-secret.key");
  const mockClaude = join(tempDir, "mock-claude.sh");
  const mockVault = join(tempDir, "mock-vault.sh");

  await writeFile(
    mockClaude,
    `#!/bin/sh
printf '{"kind":"chat","summary":"本机免云端智能体推理成功","key_points":["锁定客户交期"],"people":[{"name":"周岚","role":"HRBP"}],"problems":[],"decisions":[{"decision":"按标准合同执行","reason":"风控合规"}],"facts":["周二前回复"],"takeaways":[],"risks":[],"todos":[{"task":"发送面试清单","who":"我","due":"今天"}],"drafts":[{"tone":"自然","text":"收到，马上把面试清单发您。"}],"tags":["寻访","本地推理"]}\\n'
`,
    "utf8",
  );
  await chmod(mockClaude, 0o755);

  await writeFile(
    mockVault,
    `#!/bin/sh
if [ "$1" = "status" ]; then
  echo '{"exists":true,"databases":[{"path":"message/message_0.db","available":true}]}'
  exit 0
fi
echo '[]'
`,
    "utf8",
  );
  await chmod(mockVault, 0o755);

  const prevEnv = {
    WESLACK_CONFIG: process.env.WESLACK_CONFIG,
    WESLACK_VAULT_BIN: process.env.WESLACK_VAULT_BIN,
    WESLACK_AGENT_CLAUDE_BIN: process.env.WESLACK_AGENT_CLAUDE_BIN,
    WESLACK_NO_OSASCRIPT: process.env.WESLACK_NO_OSASCRIPT,
    WESLACK_POD_SECRET_PATH: process.env.WESLACK_POD_SECRET_PATH,
    WESLACK_MOCK_WECHAT_WINDOW_TITLE: process.env.WESLACK_MOCK_WECHAT_WINDOW_TITLE,
  };

  process.env.WESLACK_CONFIG = cfgPath;
  process.env.WESLACK_VAULT_BIN = mockVault;
  process.env.WESLACK_AGENT_CLAUDE_BIN = mockClaude;
  process.env.WESLACK_NO_OSASCRIPT = "1";
  process.env.WESLACK_POD_SECRET_PATH = secretPath;
  process.env.WESLACK_MOCK_WECHAT_WINDOW_TITLE = "华东具身智能研发总监寻访群 (16)";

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
    // 1. Bootstrap includes local_runtime, hardware_pod, and local-agent-auto preset
    const boot = await rpc("bootstrap", { auto_seed: true });
    assert.equal(boot.ok, true);
    assert.ok(boot.data.local_runtime, "bootstrap must include local_runtime");
    assert.ok(boot.data.hardware_pod, "bootstrap must include hardware_pod");
    assert.ok(
      boot.data.provider_presets.some((p) => p.preset_id === "local-agent-auto"),
      "bootstrap presets must include local-agent-auto",
    );

    // 2. Switch local slot to local_agent and verify deep analysis runs without cloud key
    const upd = await rpc("save_provider_settings", {
      active: "local",
      providers: {
        local: { type: "local_agent", base_url: "", model: "claude" },
      },
    });
    assert.equal(upd.ok, true);
    assert.equal(upd.data.providers.local.provider_type, "local_agent");

    const analyzed = await rpc("analyze_text", {
      chat: "华东具身智能研发总监寻访群",
      text: "周岚：请今天把薪酬结构与面试清单发给我，手机号 13911112222。",
    });
    assert.equal(analyzed.ok, true);
    assert.match(analyzed.data.entry.summary, /本机免云端智能体推理成功/);

    // 3. local_runtime_status and hardware_pod_status RPCs
    const rt = await rpc("local_runtime_status");
    assert.equal(rt.ok, true);
    assert.equal(typeof rt.data.ready_agent_count, "number");

    const pod = await rpc("hardware_pod_status");
    assert.equal(pod.ok, true);
    assert.equal(pod.data.protocol, "weslack-hid/v1");

    // 4. hardware_pod_rehearse enforces visual window-title interlock
    const matchedSession = boot.data.sessions.find(
      (s) => s.whitelisted && !s.blacklisted && s.title.includes("华东具身智能研发总监寻访群"),
    );
    const otherSession = boot.data.sessions.find(
      (s) =>
        s.whitelisted &&
        !s.blacklisted &&
        s.circle !== "family_inner" &&
        (!matchedSession || s.session_id !== matchedSession.session_id),
    );
    assert.ok(matchedSession, "demo workspace must have matched target work session");
    assert.ok(otherSession, "demo workspace must have another work session for mismatch check");

    const blocked = await rpc("hardware_pod_rehearse", {
      session_id: otherSession.session_id,
      reply_text: "收到，按确认方案发您。",
      stage_clipboard: true,
      activate_wechat: false,
      dispatch_usb: false,
    });
    assert.equal(blocked.ok, true);
    assert.equal(blocked.data.receipt.interlock.passed, false);
    assert.equal(blocked.data.receipt.usb_dispatched, false);

    const passed = await rpc("hardware_pod_rehearse", {
      session_id: matchedSession.session_id,
      reply_text: "收到，按确认方案发您。",
      stage_clipboard: true,
      activate_wechat: false,
      dispatch_usb: false,
    });
    assert.equal(passed.ok, true);
    assert.equal(passed.data.receipt.interlock.passed, true);
    assert.equal(passed.data.receipt.hmac_sha256.length, 64);
    assert.ok(passed.data.receipt.reading_delay_ms >= 1500);
  } finally {
    await new Promise((resolve) => server.close(resolve));
    for (const [k, v] of Object.entries(prevEnv)) {
      if (v === undefined) delete process.env[k];
      else process.env[k] = v;
    }
    await rm(tempDir, { recursive: true, force: true });
  }
});
