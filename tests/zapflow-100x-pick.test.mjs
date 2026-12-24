import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { createServer } from "vite";
import {
  DRAFTS_STORAGE_KEY,
  MAX_PERSISTED_DRAFTS,
  afterSendDraft,
  createSendLock,
  loadPersistedDrafts,
  savePersistedDrafts,
  switchChatDraft,
} from "../src/lib/composerDrafts.ts";
import { buildDossierHtml, escapeHtml } from "../src/lib/dossierExport.ts";
import { emitLiveSync, subscribeLiveSync } from "../src/lib/liveSync.ts";
import { createRpcBridge, resolveCliBin } from "../scripts/preview-server.mjs";

function createMemoryStorage() {
  const map = new Map();
  return {
    getItem(k) {
      return map.has(k) ? map.get(k) : null;
    },
    setItem(k, v) {
      map.set(k, String(v));
    },
    removeItem(k) {
      map.delete(k);
    },
    dump() {
      return Object.fromEntries(map.entries());
    },
  };
}

test("composerDrafts enforces per-chat isolation, race safety, double-send lock, and family exclusion", () => {
  // 1. Switch isolates drafts cleanly
  let drafts = {};
  const s1 = switchChatDraft(drafts, "chat-a", "发给老陈的报价说明", "chat-b");
  assert.equal(s1.nextText, "");
  assert.equal(s1.nextDrafts["chat-a"], "发给老陈的报价说明");

  const s2 = switchChatDraft(s1.nextDrafts, "chat-b", "问候王总", "chat-a");
  assert.equal(s2.nextText, "发给老陈的报价说明");
  assert.equal(s2.nextDrafts["chat-b"], "问候王总");
  assert.equal("chat-a" in s2.nextDrafts, false);

  // 2. afterSendDraft race safety: keeps newer draft typed while request was in-flight
  const sameChatNewText = afterSendDraft("chat-a", "chat-a", "又补了一句", "发给老陈的报价说明", s2.nextDrafts);
  assert.equal(sameChatNewText.clearInput, false);

  const sameChatExact = afterSendDraft("chat-a", "chat-a", "发给老陈的报价说明", "发给老陈的报价说明", s2.nextDrafts);
  assert.equal(sameChatExact.clearInput, true);

  const switchedMidFlight = afterSendDraft(
    "chat-b",
    "chat-a",
    "正在编辑 B",
    "发给老陈的报价说明",
    { "chat-a": "发给老陈的报价说明", "chat-b": "正在编辑 B" },
  );
  assert.equal(switchedMidFlight.clearInput, false);
  assert.equal("chat-a" in switchedMidFlight.nextDrafts, false);
  assert.equal(switchedMidFlight.nextDrafts["chat-b"], "正在编辑 B");

  // 3. Double-send lock
  const lock = createSendLock();
  assert.equal(lock.tryAcquire("chat-a"), true);
  assert.equal(lock.tryAcquire("chat-a"), false);
  assert.equal(lock.tryAcquire("chat-b"), true);
  lock.release("chat-a");
  assert.equal(lock.tryAcquire("chat-a"), true);

  // 4. Persistence skips family_inner sessions & caps at MAX_PERSISTED_DRAFTS
  const storage = createMemoryStorage();
  const many = {
    family_inner_home: "私密家庭对话",
    "sess-mom": "妈妈生日礼物",
  };
  for (let i = 0; i < MAX_PERSISTED_DRAFTS + 5; i += 1) {
    many[`chat-${i}`] = `待发内容-${i}`;
  }
  savePersistedDrafts(many, new Set(["sess-mom"]), storage);
  const raw = JSON.parse(storage.getItem(DRAFTS_STORAGE_KEY) || "{}");
  assert.equal("family_inner_home" in raw, false);
  assert.equal("sess-mom" in raw, false);
  assert.ok(Object.keys(raw).length <= MAX_PERSISTED_DRAFTS);

  const loaded = loadPersistedDrafts(storage);
  assert.equal("family_inner_home" in loaded, false);
  assert.equal(Object.keys(loaded).length, Object.keys(raw).length);
});

test("liveSync deduplicates domains, unsubscribes cleanly, and isolates listener errors", () => {
  const received = [];
  const origWarn = console.warn;
  let warnCount = 0;
  console.warn = () => {
    warnCount += 1;
  };
  const unsubBad = subscribeLiveSync(() => {
    throw new Error("boom");
  });
  const unsubGood = subscribeLiveSync((domains) => {
    received.push(domains);
  });
  try {
    emitLiveSync(["proactive", "proactive", "tasks"]);
    assert.deepEqual(received, [["proactive", "tasks"]]);
    assert.equal(warnCount, 1);

    unsubGood();
    emitLiveSync(["memory"]);
    assert.equal(received.length, 1);
  } finally {
    unsubBad();
    unsubGood();
    console.warn = origWarn;
  }
});

test("dossierExport escapes HTML/XSS and contains zero external fonts, scripts, or banned words", () => {
  const xss = `<script>alert("x")</script><img src=x onerror='bad'>&`;
  assert.equal(
    escapeHtml(xss),
    "&lt;script&gt;alert(&quot;x&quot;)&lt;/script&gt;&lt;img src=x onerror=&#39;bad&#39;&gt;&amp;",
  );
  const html = buildDossierHtml({
    title: `客户档案 ${xss}`,
    subtitle: "外部协作",
    circle: "客户接单",
    generatedAt: "2026-12-24 11:30",
    summary: `摘要 ${xss}`,
    facts: ["已确认交付周期"],
    commitments: ["周三前提交清单"],
    timeline: [{ when: "今天 10:00", label: "沟通", detail: xss }],
  });
  assert.equal(html.includes("<script"), false);
  assert.equal(html.includes("fonts.googleapis"), false);
  assert.equal(html.includes("<link"), false);
  assert.equal(html.includes("<img src=x"), false);
  assert.equal(html.includes("&lt;script&gt;alert(&quot;x&quot;)&lt;/script&gt;"), true);
  assert.equal(/(现行|归档|草稿|P0\/P1|FDE|BM25|RRF|ADR-|Bearer|Console CRM|推送载荷|狗粮)/.test(html), false);
});

test("buildDailyFocusSummary returns time-aware greeting, summary line, Top 4 cap, and elapsed ages", async () => {
  const vite = await createServer({
    logLevel: "silent",
    server: { middlewareMode: true },
    appType: "custom",
  });
  try {
    const mod = await vite.ssrLoadModule("/src/lib/decisionStream.ts");
    const { buildDailyFocusSummary, isVirtualSessionId } = mod;
    const morningSec = Math.floor(new Date(2026, 11, 24, 9, 15, 0).getTime() / 1000);
    const items = Array.from({ length: 6 }, (_, idx) => ({
      id: `item-${idx}`,
      sourceKind: "proactive",
      tier: idx === 0 ? "urgent" : "followup",
      rank: 100 - idx,
      badgeText: idx === 0 ? "今日必回" : "跟进窗口",
      circleBadge: "客户接单",
      circle: "customer_delivery",
      sessionId: `sess-${idx}`,
      sessionTitle: `客户-${idx}`,
      timestamp: idx === 0 ? morningSec - 5 * 3600 : morningSec - 120 * (idx + 1),
      title: `待处理事项 ${idx}`,
      contextLine: "",
      agentSummary: "",
      suggestedReply: null,
      matchedMaterials: [],
    }));
    const res = buildDailyFocusSummary({
      focusItems: items,
      awaitingReplyCount: 2,
      activeCommitmentsCount: 3,
      pausedSessionsCount: 1,
      ownerName: "Clark",
      nowSec: morningSec,
    });
    assert.equal(res.greeting, "早上好，Clark");
    assert.equal(res.summaryLine.includes("待拍板 6 项"), true);
    assert.equal(res.summaryLine.includes("待回会话 2 个"), true);
    assert.equal(res.summaryLine.includes("生效约定 3 条"), true);
    assert.equal(res.summaryLine.includes("已暂停自动跟进 1 个"), true);
    assert.equal(res.items.length, 4);
    assert.equal(res.items[0].ageLabel, "5 小时前");
    assert.equal(res.items[0].stalled, true);
    assert.equal(res.items[1].stalled, false);
    assert.equal(isVirtualSessionId("company-daemon"), true);
    assert.equal(isVirtualSessionId("filehelper"), true);
    assert.equal(isVirtualSessionId("grp-customer-01"), false);
  } finally {
    await vite.close();
  }
});

test("live weslack-cli RPC roundtrip for Wave 2 ZapFlow 100x picks", async () => {
  const tempDir = await mkdtemp(join(tmpdir(), "weslack-zapflow-rpc-"));
  const dbPath = join(tempDir, "test.db");
  const companyEnv = {
    WESLACK_COMPANY_AUTO_QUEUE_DIR: join(tempDir, "company-queue"),
    COMPANY_RUNTIME_DIR: join(tempDir, "company-runtime"),
    WESLACK_LOCAL_DAEMON_URL: "http://127.0.0.1:1",
    WESLACK_LOCAL_DAEMON_TOKEN: "test-token",
    WESLACK_COMPANY_DAEMON_SCRIPT: "/usr/bin/true",
  };
  const prevEnv = {};
  for (const [k, v] of Object.entries(companyEnv)) {
    prevEnv[k] = process.env[k];
    process.env[k] = v;
  }

  const cliBin = resolveCliBin();
  const bridge = createRpcBridge({ cliBin, dbPath });
  const rpc = async (method, params = {}) => {
    const resp = await bridge.call(method, params);
    return resp?.result ?? resp;
  };

  try {
    const boot = await rpc("bootstrap", { auto_seed: true });
    assert.equal(boot.ok, true, `bootstrap failed: ${JSON.stringify(boot)}`);
    assert.ok(boot.data.unified_counters, "bootstrap should embed unified_counters");

    const realSession = boot.data.sessions.find(
      (s) => s.whitelisted && !s.blacklisted && s.circle !== "family_inner" && s.session_id !== "filehelper",
    );
    assert.ok(realSession, "expected at least one whitelisted non-family session");
    const sid = realSession.session_id;
    const beforeMsgCount = realSession.message_count;

    // 1. Commitments upsert -> list -> close
    const up = await rpc("commitment_upsert", {
      scope_kind: "session",
      scope_id: sid,
      circle: realSession.circle,
      kind: "agreement",
      text: "每周五同步一次物流单号",
      pinned: true,
    });
    assert.equal(up.ok, true, `commitment_upsert failed: ${JSON.stringify(up)}`);
    const cid = up.data.commitment?.commitment_id ?? up.data.commitment_id;
    assert.ok(cid, "commitment_id must be returned");

    const listed = await rpc("commitments_list", { scope_id: sid, include_family: false });
    assert.equal(listed.ok, true);
    const listArr = Array.isArray(listed.data) ? listed.data : listed.data.commitments;
    assert.ok(listArr.some((c) => c.commitment_id === cid));

    const closed = await rpc("commitment_close", {
      commitment_id: cid,
      status: "closed",
      close_reason: "verified_in_test",
    });
    assert.equal(closed.ok, true);

    // 2. Session pause / resume
    const paused = await rpc("session_agent_pause", {
      session_id: sid,
      hours: 6,
      reason: "owner_test_pause",
    });
    assert.equal(paused.ok, true);
    const resumed = await rpc("session_agent_resume", { session_id: sid });
    assert.equal(resumed.ok, true);

    // 3. Follow-up draft generation MUST be strictly read-only (message count unchanged)
    const draft = await rpc("followup_draft_generate", { session_id: sid, save: false });
    assert.equal(draft.ok, true, `followup_draft_generate failed: ${JSON.stringify(draft)}`);
    const afterBoot = await rpc("bootstrap", { auto_seed: false });
    const afterSess = afterBoot.data.sessions.find((s) => s.session_id === sid);
    assert.equal(afterSess.message_count, beforeMsgCount, "followup_draft_generate must NOT write messages");

    // 4. Audit trail + integrity verification
    const auditList = await rpc("audit_events_list", { limit: 20 });
    assert.equal(auditList.ok, true);
    const auditVerify = await rpc("audit_verify", {});
    assert.equal(auditVerify.ok, true);
    assert.equal(auditVerify.data.ok, true);

    // 5. Agenda availability & conflicts check
    const avail = await rpc("agenda_availability", { date: "2026-12-25", duration_minutes: 30 });
    assert.equal(avail.ok, true);
    const conflicts = await rpc("agenda_conflicts_check", {
      start_ts: Math.floor(Date.now() / 1000) + 3600,
      duration_minutes: 30,
    });
    assert.equal(conflicts.ok, true);

    // 6. Unified counters & atomic snapshot
    const counters = await rpc("unified_counters", {});
    assert.equal(counters.ok, true);
    assert.equal(typeof counters.data.proactive_actionable, "number");

    const snap = await rpc("snapshot_create", { kind: "manual" });
    assert.equal(snap.ok, true, `snapshot_create failed: ${JSON.stringify(snap)}`);
    assert.equal(snap.data.integrity_ok, true);

    // 7. Entity journey, graph neighbors, chief investigate, AI usage summary
    const journey = await rpc("get_entity_journey", { session_id: sid, include_family: false });
    assert.equal(journey.ok, true);
    const graph = await rpc("get_graph_neighbors", {
      query: realSession.title,
      hops: 1,
      include_family: false,
      limit: 12,
    });
    assert.equal(graph.ok, true);
    const inv = await rpc("chief_investigate", {
      query: "最近有哪些未办妥事项",
      max_rounds: 2,
      include_family: false,
    });
    assert.equal(inv.ok, true);
    const usage = await rpc("get_ai_usage_summary", { days: 7 });
    assert.equal(usage.ok, true);
  } finally {
    bridge.close();
    for (const [k, v] of Object.entries(prevEnv)) {
      if (v === undefined) delete process.env[k];
      else process.env[k] = v;
    }
    await rm(tempDir, { recursive: true, force: true });
  }
});
