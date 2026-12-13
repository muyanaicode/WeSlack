import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import {
  checkRpcContractParity,
  checkTokensAndStyles,
  checkUxFactoryBudgets,
} from "../scripts/lint-invariants.mjs";

const REPO_ROOT = resolve(fileURLToPath(new URL("..", import.meta.url)));

test("Factory UX invariants pass cleanly on live repository and catch all 6 new mutations", () => {
  const out = execFileSync(process.execPath, [join(REPO_ROOT, "scripts/lint-invariants.mjs")], {
    cwd: REPO_ROOT,
    encoding: "utf8",
  });
  assert.match(out, /PASS: 0 invariant violations/);

  const selfOut = execFileSync(
    process.execPath,
    [join(REPO_ROOT, "scripts/lint-invariants.mjs"), "--selftest"],
    { cwd: REPO_ROOT, encoding: "utf8" },
  );
  assert.match(selfOut, /PASS: all \d+\/\d+ injected violations caught/);

  // 1. RPC contract parity catches ghost RPC calls
  const rpcRs = readFileSync(join(REPO_ROOT, "crates/weslack-core/src/rpc.rs"), "utf8");
  const rpcViolations = checkRpcContractParity(
    [{ rel: "src/features/FakeView.tsx", content: `await callBackendRpc<void>("ghost_rpc_method");` }],
    rpcRs,
  );
  assert.ok(rpcViolations.some((v) => v.includes("[RPC_CONTRACT_PARITY]")));

  // 2. Blocking browser dialogs are forbidden
  const dialogViolations = checkUxFactoryBudgets([
    { rel: "src/features/FakeView.tsx", content: `if (window.confirm("ok?")) {}` },
  ]);
  assert.ok(dialogViolations.some((v) => v.includes("[NO_BLOCKING_BROWSER_DIALOG]")));

  // 3. Raw <pre> digests in product views are forbidden
  const preViolations = checkUxFactoryBudgets([
    { rel: "src/features/FakeView.tsx", content: `<pre>{digest.markdown}</pre>` },
  ]);
  assert.ok(preViolations.some((v) => v.includes("[NO_RAW_PRE_DIGEST]")));

  // 4. Component line budgets enforce modular decomposition
  const bloatViolations = checkUxFactoryBudgets([
    { rel: "src/App.tsx", content: "const x = 1;\n".repeat(1205) },
    { rel: "src/features/BloatView.tsx", content: "const y = 2;\n".repeat(860) },
  ]);
  assert.equal(bloatViolations.filter((v) => v.includes("[COMPONENT_LINE_BUDGET]")).length, 2);

  // 5. Card footer action budget enforces <= 3 direct buttons
  const footerViolations = checkUxFactoryBudgets([
    {
      rel: "src/features/CrowdedCard.tsx",
      content: `<div className="card-footer"><button>A</button><button>B</button><button>C</button><button>D</button></div>`,
    },
  ]);
  assert.ok(footerViolations.some((v) => v.includes("[CARD_FOOTER_ACTION_BUDGET]")));

  // 6. Buyer copy purity catches internal/engineering jargon leaks
  const tokensCss = readFileSync(join(REPO_ROOT, "design/tokens.css"), "utf8");
  const enhTs = readFileSync(join(REPO_ROOT, "src/lib/modernWebEnhancements.ts"), "utf8");
  const leakViolations = checkTokensAndStyles(
    tokensCss,
    [],
    [{ rel: "src/features/LeakyView.tsx", content: `<p>通过 RRF 融合与 BM25 检索完成推送载荷</p>` }],
    enhTs,
  );
  assert.ok(leakViolations.some((v) => v.includes("[NO_INTERNAL_LEAK]")));
});

test("Frontend modular architecture satisfies commercial-grade line budgets and key UX primitives", () => {
  const appLines = readFileSync(join(REPO_ROOT, "src/App.tsx"), "utf8").split("\n").length;
  assert.ok(appLines <= 1200, `src/App.tsx has ${appLines} lines (budget <= 1200)`);

  for (const dirRel of ["src/features", "src/ui"]) {
    const dirAbs = join(REPO_ROOT, dirRel);
    assert.ok(existsSync(dirAbs), `${dirRel} must exist`);
    const tsxFiles = readdirSync(dirAbs).filter((name) => name.endsWith(".tsx"));
    assert.ok(tsxFiles.length > 0, `${dirRel} must contain modular .tsx components`);
    for (const file of tsxFiles) {
      const lines = readFileSync(join(dirAbs, file), "utf8").split("\n").length;
      assert.ok(lines <= 850, `${dirRel}/${file} has ${lines} lines (budget <= 850)`);
    }
  }

  const requiredCommercialModules = [
    "src/lib/decisionStream.ts",
    "src/lib/frictionTelemetry.ts",
    "src/ui/Primitives.tsx",
    "src/features/CommandPaletteDialog.tsx",
    "src/features/AgentInboxView.tsx",
    "src/features/OnboardingOverlay.tsx",
  ];
  for (const rel of requiredCommercialModules) {
    assert.ok(existsSync(join(REPO_ROOT, rel)), `Missing required commercial UX module: ${rel}`);
  }

  // Dual-mode shell & command palette wiring in App.tsx
  const appSrc = readFileSync(join(REPO_ROOT, "src/App.tsx"), "utf8");
  assert.ok(appSrc.includes("CommandPaletteDialog"), "App.tsx must mount global CommandPaletteDialog");
  assert.ok(appSrc.includes("UndoToastRegion"), "App.tsx must mount non-blocking UndoToastRegion");
  assert.ok(appSrc.includes("ConfirmActionDialog"), "App.tsx must mount ConfirmActionDialog");
  assert.ok(appSrc.includes("toggle-shell-mode-btn"), "App.tsx must expose sidecar/studio shell toggle");
});

test("Commercial catalog plans.json stays buyer-pure and free of internal engineering terms", () => {
  const plansPath = join(REPO_ROOT, "src/catalog/plans.json");
  const raw = readFileSync(plansPath, "utf8");
  const parsed = JSON.parse(raw);
  assert.ok(Array.isArray(parsed.plans) && parsed.plans.length >= 2, "plans.json must define plans");
  assert.doesNotMatch(
    raw,
    /(onto_products|catalog_plans|先不打折|硬成本|赛马|狗粮|BrandBrain|\bFDE\b|\bADR-\d+)/,
  );

  const sharedVerifier = "/Users/clarkfan/Dev/ai-native-core/scripts/verify-buyer-value-copy.mjs";
  if (existsSync(sharedVerifier)) {
    const out = execFileSync(process.execPath, [sharedVerifier, "--files", plansPath], {
      cwd: REPO_ROOT,
      encoding: "utf8",
    });
    assert.ok(typeof out === "string");
  }
});
