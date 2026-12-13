import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import {
  buildLandingSite,
  GITHUB_REPO_URL,
  SITE_ORIGIN,
} from "../scripts/build-landing-site.mjs";

const REPO_ROOT = resolve(fileURLToPath(new URL("..", import.meta.url)));

test("weslack.paibaowork.com landing page builds from plans.json SSoT with 4 pillars and bidirectional GitHub flow", () => {
  const built = buildLandingSite();
  assert.ok(built.planCount >= 4, "must render all plans from src/catalog/plans.json");

  const indexPath = join(REPO_ROOT, "docs/site/public/index.html");
  const cssPath = join(REPO_ROOT, "docs/site/public/styles.css");
  const tokensPath = join(REPO_ROOT, "docs/site/public/tokens.css");
  const llmsPath = join(REPO_ROOT, "docs/site/public/llms.txt");
  const readmePath = join(REPO_ROOT, "README.md");

  for (const p of [indexPath, cssPath, tokensPath, llmsPath]) {
    assert.ok(existsSync(p), `landing artifact must exist: ${p}`);
  }

  const html = readFileSync(indexPath, "utf8");
  const css = readFileSync(cssPath, "utf8");
  const readme = readFileSync(readmePath, "utf8");
  const plans = JSON.parse(readFileSync(join(REPO_ROOT, "src/catalog/plans.json"), "utf8"));

  // 1. All 4 narrative pillars (痛点 / 特性 / 优势 / 价值与方案) present
  for (const anchor of ['id="pain"', 'id="features"', 'id="advantages"', 'id="value"']) {
    assert.ok(html.includes(anchor), `landing page missing section ${anchor}`);
  }

  // 2. Bidirectional GitHub <-> weslack.paibaowork.com flow
  assert.ok(html.includes(GITHUB_REPO_URL), "landing page must link to GitHub repository");
  assert.ok(html.includes('href="/download/macos"'), "landing page must expose direct macOS download CTA");
  assert.ok(readme.includes(SITE_ORIGIN), "README.md must link back to weslack.paibaowork.com");

  // 3. Pricing dynamically sourced from plans.json SSoT
  for (const plan of plans.plans) {
    assert.ok(html.includes(plan.name), `missing plan name ${plan.name}`);
    assert.ok(html.includes(plan.price_label), `missing plan price ${plan.price_label}`);
  }

  // 4. Token purity & anti-slop hygiene (every referenced var(--*) MUST exist in tokens.css)
  const tokensCss = readFileSync(tokensPath, "utf8");
  const definedTokens = new Set([...tokensCss.matchAll(/(--[a-z0-9-]+)\s*:/g)].map((m) => m[1]));
  const undefinedVars = [...css.matchAll(/var\((--[a-z0-9-]+)\)/g)]
    .map((m) => m[1])
    .filter((name) => !definedTokens.has(name));
  assert.deepEqual(
    [...new Set(undefinedVars)],
    [],
    `styles.css references undefined CSS tokens: ${[...new Set(undefinedVars)].join(", ")}`,
  );
  assert.doesNotMatch(css, /#[0-9a-fA-F]{3,8}\b/, "styles.css must not contain raw hex colors");
  assert.doesNotMatch(css, /gradient\(/i, "styles.css must not contain gradients");
  assert.doesNotMatch(html, /高维语义向量|\bVPC\b/, "landing page must not leak infra jargon");
  assert.doesNotMatch(
    html,
    /[\p{Extended_Pictographic}\p{Regional_Indicator}\u20E3]/gu,
    "landing page must contain zero visible Emoji",
  );
  assert.doesNotMatch(
    html,
    /\b(seamless|powerful|revolutionary|next-gen|cutting-edge|unlock|supercharge|streamline|empower)\b/i,
    "landing page must contain zero banned marketing buzzwords",
  );

  // 5. Buyer-value copy gate (when available on host)
  const verifier = "/Users/clarkfan/Dev/ai-native-core/scripts/verify-buyer-value-copy.mjs";
  if (existsSync(verifier)) {
    const out = execFileSync(process.execPath, [verifier, "--files", indexPath], {
      cwd: REPO_ROOT,
      encoding: "utf8",
    });
    assert.match(out, /PASS/);
  }
});
