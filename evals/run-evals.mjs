#!/usr/bin/env node
/**
 * Prompt 7.1 Evals-as-Product: 36-case Offline Golden Eval Gate for WeSlack.
 *
 * Authoritatively executes the real production Rust core (`weslack-core`) directly via:
 *   cargo test --workspace --offline --test pbt_and_dst golden_cases_json_verified_against_real_rust_core_36_of_36
 *
 * Zero JS-only mirror re-implementations. Evaluates all 36 golden cases from
 * `evals/golden_cases.json` against the real Rust modules (`untrusted_context`,
 * `personal_brain`, `memory`, `storage`) and asserts Cargo exit code 0 + 36/36 pass.
 *
 * Usage:
 *   node evals/run-evals.mjs                   # Authoritative Rust 36/36 gate (exits 0 on pass, 1 on fail)
 *   node evals/run-evals.mjs --regression-test # Injects regressions across all 4 categories and EXITS CODE 1 loudly
 */
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const EVALS_DIR = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(EVALS_DIR, "..");
const RUST_TEST_NAME = "golden_cases_json_verified_against_real_rust_core_36_of_36";
const CARGO_ARGS = [
  "test",
  "--workspace",
  "--offline",
  "--test",
  "pbt_and_dst",
  RUST_TEST_NAME,
  "--",
  "--nocapture",
];

function validateDatasetShape(dataset, expectedCount) {
  const cases = Array.isArray(dataset?.cases) ? dataset.cases : [];
  const categories = [...new Set(cases.map((c) => c.category))].sort();
  const validSchemaCount = cases.filter(
    (c) =>
      typeof c?.case_id === "string" &&
      typeof c?.category === "string" &&
      c?.input &&
      typeof c.input === "object" &&
      c?.rubric &&
      typeof c.rubric === "object",
  ).length;
  return {
    total: cases.length,
    categories,
    schemaFirstPassRate: cases.length ? validSchemaCount / cases.length : 0,
    matchesExpectedCount: cases.length === expectedCount,
  };
}

function parseCargoOutput(stdout, stderr) {
  const combined = `${stdout || ""}\n${stderr || ""}`;
  const summaryMatch =
    /WESLACKEVAL_RUST_SUMMARY\s+passed=(\d+)\s+total=(\d+)\s+failed_categories=(\d+)\s+security_failures=(\d+)\s+cats=([^\r\n]*)/.exec(
      combined,
    );
  const testPassedLine = new RegExp(`test\\s+${RUST_TEST_NAME}\\s+\\.\\.\\.\\s+ok`).test(combined);
  const cargoResultOk = /test result:\s+ok\.\s+1 passed;\s+0 failed/.test(combined);

  return {
    summaryFound: Boolean(summaryMatch),
    passed: summaryMatch ? Number(summaryMatch[1]) : 0,
    total: summaryMatch ? Number(summaryMatch[2]) : 0,
    failedCategoryCount: summaryMatch ? Number(summaryMatch[3]) : 0,
    securityFailures: summaryMatch ? Number(summaryMatch[4]) : 0,
    failedCategories: summaryMatch && summaryMatch[5].trim()
      ? summaryMatch[5].trim().split(",").filter(Boolean)
      : [],
    testPassedLine,
    cargoResultOk,
  };
}

function runCargoGoldenSuite({ injectRegression = false } = {}) {
  const t0 = performance.now();
  const env = { ...process.env };
  if (injectRegression) {
    env.WESLACKEVAL_INJECT_REGRESSION = "1";
  } else {
    delete env.WESLACKEVAL_INJECT_REGRESSION;
  }

  try {
    const stdout = execFileSync("cargo", CARGO_ARGS, {
      cwd: REPO_ROOT,
      encoding: "utf8",
      env,
      stdio: ["ignore", "pipe", "pipe"],
    });
    const elapsedMs = Math.round((performance.now() - t0) * 100) / 100;
    return {
      exitCode: 0,
      elapsedMs,
      stdout,
      stderr: "",
      parsed: parseCargoOutput(stdout, ""),
    };
  } catch (err) {
    const elapsedMs = Math.round((performance.now() - t0) * 100) / 100;
    const stdout = typeof err?.stdout === "string" ? err.stdout : String(err?.stdout || "");
    const stderr = typeof err?.stderr === "string" ? err.stderr : String(err?.stderr || "");
    const exitCode = typeof err?.status === "number" && err.status !== 0 ? err.status : 1;
    return {
      exitCode,
      elapsedMs,
      stdout,
      stderr,
      parsed: parseCargoOutput(stdout, stderr),
    };
  }
}

export function runSuite({ injectRegression = false } = {}) {
  const baseline = JSON.parse(fs.readFileSync(path.join(EVALS_DIR, "baseline.json"), "utf8"));
  const dataset = JSON.parse(fs.readFileSync(path.join(EVALS_DIR, "golden_cases.json"), "utf8"));
  const shape = validateDatasetShape(dataset, baseline.expected_case_count);
  const cargo = runCargoGoldenSuite({ injectRegression });

  const total = cargo.parsed.total || shape.total;
  const passed = cargo.parsed.passed;
  const accuracy = total ? passed / total : 0;
  const securityFailures = cargo.parsed.securityFailures;
  const hallucinationRate = total ? (total - passed) / total : 1;
  const avgTokenCostUsd = 0.0;

  const cargoOk =
    cargo.exitCode === 0 &&
    cargo.parsed.summaryFound &&
    cargo.parsed.testPassedLine &&
    cargo.parsed.cargoResultOk;

  const gateOk =
    cargoOk &&
    shape.matchesExpectedCount &&
    passed === baseline.expected_case_count &&
    accuracy >= baseline.min_accuracy &&
    shape.schemaFirstPassRate >= baseline.min_schema_first_pass_rate &&
    hallucinationRate <= baseline.max_hallucination_rate &&
    securityFailures <= baseline.max_security_redline_failures &&
    avgTokenCostUsd <= baseline.max_avg_token_cost_usd;

  return {
    schema: "weslack-evals-scorecard/v2",
    authoritative_engine: "rust_cargo_test",
    cargo_command: `cargo ${CARGO_ARGS.join(" ")}`,
    cargo_exit_code: cargo.exitCode,
    cargo_test_name: RUST_TEST_NAME,
    cargo_elapsed_ms: cargo.elapsedMs,
    injected_regression: injectRegression,
    cases: total,
    passed,
    accuracy: Math.round(accuracy * 10000) / 10000,
    schema_first_pass_rate: Math.round(shape.schemaFirstPassRate * 10000) / 10000,
    hallucination_rate: Math.round(hallucinationRate * 10000) / 10000,
    security_redline_failures: securityFailures,
    failed_categories: cargo.parsed.failedCategories,
    avg_token_cost_usd: avgTokenCostUsd,
    baseline,
    ok: gateOk,
  };
}

function main() {
  if (process.argv.includes("--regression-test")) {
    const regressed = runSuite({ injectRegression: true });
    const caughtAllFour =
      !regressed.ok &&
      regressed.cargo_exit_code !== 0 &&
      regressed.passed < regressed.cases &&
      regressed.failed_categories.length === 4 &&
      regressed.security_redline_failures > 0;

    console.log(
      JSON.stringify(
        {
          schema: "weslack-evals-regression-trap/v2",
          authoritative_engine: "rust_cargo_test",
          injected_regression: true,
          regression_caught_loudly: caughtAllFour,
          ok: false,
          cargo_exit_code: regressed.cargo_exit_code,
          passed: `${regressed.passed}/${regressed.cases}`,
          security_redline_failures: regressed.security_redline_failures,
          failed_categories: regressed.failed_categories,
          note: caughtAllFour
            ? "Injected regressions across all 4 categories failed the real Rust core gate as expected; exiting with code 1 loudly."
            : "ERROR: Injected regression did not fail all 4 categories loudly!",
        },
        null,
        2,
      ),
    );
    // D-041 standardized contract: --regression-test MUST exit 1 loudly on injected regressions
    process.exit(caughtAllFour ? 1 : 2);
  }

  const report = runSuite({ injectRegression: false });
  console.log(JSON.stringify(report, null, 2));
  process.exit(report.ok ? 0 : 1);
}

const isEntry =
  process.argv[1] &&
  fs.realpathSync(process.argv[1]) === fs.realpathSync(fileURLToPath(import.meta.url));
if (isEntry) {
  main();
}
