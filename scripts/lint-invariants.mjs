#!/usr/bin/env node
/**
 * WeSlack Executable Architecture & UI Invariants Linter (zero external deps).
 * Replaces prose rules from AGENTS.md, design/DESIGN.md, docs/PRD.md, docs/BUSINESS-MODEL.md,
 * and factory/task-spec.json with deterministic CI-enforced checks.
 *
 * Usage:
 *   node scripts/lint-invariants.mjs             # Check repository invariants
 *   node scripts/lint-invariants.mjs --selftest  # Mutation test: prove every rule fails on violation
 */
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { extname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const REPO_ROOT = resolve(fileURLToPath(new URL("..", import.meta.url)));

const FORBIDDEN_REDLINE_PATTERNS = [
  { id: "RL1_SIMULATED_WRITE", re: /\b(CGEventCreateKeyboardEvent|CGEventPost|SendInput|keybd_event|mouse_event)\b/g, msg: "Red Line #1: forbidden simulated input API" },
  { id: "RL1_APPLESCRIPT_KEYSTROKE", re: /\bkeystroke\b/g, msg: "Red Line #1: forbidden AppleScript keystroke automation" },
  { id: "RL1_AUTOMATION_CRATE", re: /\b(enigo|robotjs)\b/g, msg: "Red Line #1: forbidden UI automation dependency" },
  { id: "RL2_MEMORY_INJECTION", re: /\b(ReadProcessMemory|WriteProcessMemory|CreateRemoteThread|VirtualAllocEx|SetWindowsHookEx|task_for_pid)\b/g, msg: "Red Line #2: forbidden process memory/injection API" },
  { id: "RL2_PTRACE_WCDB", re: /\b(ptrace|sqlcipher)\b|PRAGMA\s+key\b/gi, msg: "Red Line #2: forbidden debugger attach or WCDB key extraction" },
  { id: "NO_LOCAL_OLLAMA_SPAWN", re: /Command::new\(\s*"ollama"\s*\)|\bollama\s+(pull|serve|run)\b/g, msg: "Dev/CI policy: forbidden local Ollama spawn or pull" },
];

const BANNED_FONTS_RE = /\b(Inter|Roboto|Open Sans|Poppins|Instrument Serif|Space Grotesk|Bricolage Grotesque)\b/i;
const BUZZWORDS_RE = /\b(seamless|powerful|revolutionary|next-gen|cutting-edge|unlock|supercharge|streamline|empower)\b/ig;
const EMOJI_RE = /[\p{Extended_Pictographic}\p{Regional_Indicator}\u20E3]/gu;
const STATUS_WORDS_RE = /(现行|归档|草稿)/g;
const INTERNAL_LEAK_RE = /(?:onto_products|catalog_plans|先不打折|硬成本|赛马(?:测投|调仓|操盘|数据|结果|报告)?|三证验真|双周三证|一核三态|狗粮|BrandBrain|0600\s*(?:权限|本机)|Console\s+CRM|\bBearer\b|\bFDE\b|\bADR-\d+|\bP0\/P1\b|推送载荷|\bRRF\b|\bBM25\b|综合分\s*\{)/g;
const RAW_COLOR_RE = /#[0-9a-fA-F]{3,8}\b|\b(?:rgba?|hsla?|oklch|oklab)\s*\(/g;

function walkFiles(dir, exts, skipNames = new Set(["node_modules", "target", "dist", ".git", ".agos", ".design-workflow"])) {
  const out = [];
  if (!existsSync(dir)) return out;
  for (const name of readdirSync(dir)) {
    if (skipNames.has(name)) continue;
    const full = join(dir, name);
    const st = statSync(full);
    if (st.isDirectory()) {
      out.push(...walkFiles(full, exts, skipNames));
    } else if (exts.includes(extname(name))) {
      out.push(full);
    }
  }
  return out;
}

function stripCssComments(css) {
  return css.replace(/\/\*[\s\S]*?\*\//g, "");
}

function stripJsComments(code) {
  return code.replace(/\/\*[\s\S]*?\*\//g, "").replace(/(^|\s)\/\/.*$/gm, "$1");
}

function stripRustComments(code) {
  return code.replace(/\/\*[\s\S]*?\*\//g, "").replace(/\/\/.*$/gm, "");
}

export function checkCodeRedlines(files) {
  const violations = [];
  for (const { rel, content } of files) {
    if (rel === "scripts/lint-invariants.mjs") continue;
    const cleaned = rel.endsWith(".rs") ? stripRustComments(content) : stripJsComments(content);
    for (const rule of FORBIDDEN_REDLINE_PATTERNS) {
      rule.re.lastIndex = 0;
      const m = rule.re.exec(cleaned);
      if (m) {
        violations.push(`${rel}: [${rule.id}] ${rule.msg} (matched "${m[0]}")`);
      }
    }
  }
  return violations;
}

export function checkCatalogSot(plansJsonText, srcTsxFiles) {
  const violations = [];
  let catalog;
  try {
    catalog = JSON.parse(plansJsonText);
  } catch (err) {
    return [`src/catalog/plans.json: invalid JSON (${err.message})`];
  }
  const literals = new Set();
  for (const plan of catalog.plans || []) {
    if (plan.price_label && /[1-9]/.test(plan.price_label)) {
      literals.add(plan.price_label.trim());
    }
    const text = `${plan.annual_note || ""} ${plan.quota_note || ""}`;
    for (const m of text.matchAll(/(?:¥\s?\d[\d,]*|\d+\s*天|\d{1,3},\d{3})/g)) {
      literals.add(m[0].trim());
    }
  }
  for (const { rel, content } of srcTsxFiles) {
    const cleaned = stripJsComments(content);
    for (const lit of literals) {
      if (cleaned.includes(lit)) {
        violations.push(`${rel}: [CATALOG_SOT] hardcoded commercial value "${lit}" — read from src/catalog/plans.json instead`);
      }
    }
  }
  return violations;
}

export function checkTokensAndStyles(tokensCss, styleCssFiles, tsxFiles, enhancementsTs) {
  const violations = [];
  const cleanTokens = stripCssComments(tokensCss);

  // 1. Token budgets in design/tokens.css
  const fontSizeTokens = [...cleanTokens.matchAll(/--font-size-[a-z0-9-]+\s*:\s*([0-9.]+)(rem|px)/g)];
  if (fontSizeTokens.length === 0 || fontSizeTokens.length > 4) {
    violations.push(`design/tokens.css: [TOKEN_FONT_TIERS] expected 1..4 --font-size-* tokens, found ${fontSizeTokens.length}`);
  }
  for (const m of fontSizeTokens) {
    const px = m[2] === "rem" ? parseFloat(m[1]) * 16 : parseFloat(m[1]);
    if (px < 12) {
      violations.push(`design/tokens.css: [TOKEN_MIN_FONT] font size ${m[0]} is below 12px`);
    }
  }

  const fontFamilies = [...cleanTokens.matchAll(/--font-(?!size|weight)[a-z0-9-]+\s*:/g)];
  if (fontFamilies.length > 2) {
    violations.push(`design/tokens.css: [TOKEN_FONT_FAMILIES] expected <= 2 font family tokens, found ${fontFamilies.length}`);
  }
  const bannedFont = cleanTokens.match(BANNED_FONTS_RE);
  if (bannedFont) {
    violations.push(`design/tokens.css: [TOKEN_BANNED_FONT] banned font family "${bannedFont[0]}"`);
  }

  const radiusTokens = [...cleanTokens.matchAll(/--radius-[a-z0-9-]+\s*:/g)];
  if (radiusTokens.length > 3) {
    violations.push(`design/tokens.css: [TOKEN_RADIUS_TIERS] expected <= 3 --radius-* tiers, found ${radiusTokens.length}`);
  }

  if (/gradient\(/i.test(cleanTokens)) {
    violations.push("design/tokens.css: [NO_GRADIENT] gradients are forbidden");
  }

  // light-dark() must be guarded by @supports
  if (cleanTokens.includes("light-dark(") && !/@supports\s*\(\s*color\s*:\s*light-dark\(/i.test(cleanTokens)) {
    violations.push("design/tokens.css: [PROGRESSIVE_LIGHT_DARK] light-dark() must be wrapped in @supports (color: light-dark(...))");
  }

  // 2. Style purity in src/styles/*.css
  let combinedAppCss = "";
  for (const { rel, content } of styleCssFiles) {
    const clean = stripCssComments(content);
    combinedAppCss += "\n" + clean;
    if (/gradient\(/i.test(clean)) {
      violations.push(`${rel}: [NO_GRADIENT] gradients are forbidden`);
    }
    RAW_COLOR_RE.lastIndex = 0;
    const rawColor = RAW_COLOR_RE.exec(clean);
    if (rawColor) {
      violations.push(`${rel}: [NO_RAW_COLOR] raw color literal "${rawColor[0]}" — use design/tokens.css var(--color-*)`);
    }
    if (/auto-fit\s*,\s*minmax\((?!\s*min\(\s*100%)/i.test(clean)) {
      violations.push(`${rel}: [FM010_AUTOFIT_MIN] auto-fit minmax() must wrap lower bound in min(100%, ...)`);
    }
    // Check raw px / rem / ms outside @media queries
    const lines = clean.split("\n");
    for (let i = 0; i < lines.length; i++) {
      const line = lines[i].trim();
      if (!line || line.startsWith("@media") || line.startsWith("@import") || line.startsWith("@supports")) {
        continue;
      }
      const rawUnit = line.match(/:\s*[^;]*\b[1-9][0-9.]*(?:px|rem|ms)\b/);
      if (rawUnit) {
        violations.push(`${rel}:${i + 1}: [NO_RAW_UNIT] hardcoded unit in "${line}" — use design/tokens.css variable`);
      }
    }
  }

  // Progressive enhancement: accent-color fallback
  if (cleanTokens.includes("accent-color:")) {
    if (!/@supports\s+not\s*\(\s*accent-color\s*:\s*auto\s*\)/i.test(combinedAppCss)) {
      violations.push("src/styles/app.css: [PROGRESSIVE_ACCENT_COLOR] missing @supports not (accent-color: auto) fallback");
    }
    if (!/\.checkbox-input\b/.test(combinedAppCss) || !/\.radio-input\b/.test(combinedAppCss)) {
      violations.push("src/styles/app.css: [PROGRESSIVE_ACCENT_COLOR] fallback must cover both checkbox and radio inputs");
    }
  }

  // 3. TSX UI invariants: zero inline styles, single chevron, closedby fallback, zero emoji/buzzwords/status-words
  let usesClosedBy = false;
  for (const { rel, content } of tsxFiles) {
    const clean = stripJsComments(content);
    if (/\bstyle\s*=\s*\{/.test(clean)) {
      violations.push(`${rel}: [NO_INLINE_STYLE] inline style={{...}} is forbidden — use design/tokens.css classes`);
    }
    if (/closedby\s*=/.test(clean)) {
      usesClosedBy = true;
    }
    if (/[▾▼]/.test(clean)) {
      violations.push(`${rel}: [SINGLE_CHEVRON] text triangle chevron ▾/▼ is forbidden — use IconChevronDown inside .select-wrap`);
    }
    for (const m of clean.matchAll(/<select\b([^>]*)>/gs)) {
      if (!/select-control/.test(m[1])) {
        violations.push(`${rel}: [SINGLE_CHEVRON] <select> must use className="select-control" (appearance: none)`);
      }
    }
    EMOJI_RE.lastIndex = 0;
    const em = EMOJI_RE.exec(clean);
    if (em) {
      violations.push(`${rel}: [NO_EMOJI] visible Emoji "${em[0]}" is forbidden`);
    }
    BUZZWORDS_RE.lastIndex = 0;
    const bz = BUZZWORDS_RE.exec(clean);
    if (bz) {
      violations.push(`${rel}: [NO_BUZZWORD] marketing buzzword "${bz[0]}" is forbidden`);
    }
    STATUS_WORDS_RE.lastIndex = 0;
    const sw = STATUS_WORDS_RE.exec(clean);
    if (sw) {
      violations.push(`${rel}: [NO_STATUS_WORD] internal status word "${sw[0]}" leaked into UI copy`);
    }
    INTERNAL_LEAK_RE.lastIndex = 0;
    const il = INTERNAL_LEAK_RE.exec(clean);
    if (il) {
      violations.push(`${rel}: [NO_INTERNAL_LEAK] internal/engineering jargon "${il[0]}" leaked into UI copy`);
    }
  }

  if (usesClosedBy && !enhancementsTs.includes('"closedBy" in HTMLDialogElement.prototype')) {
    violations.push("src/lib/modernWebEnhancements.ts: [PROGRESSIVE_CLOSEDBY] <dialog closedby> requires feature-detected fallback");
  }

  return violations;
}

export function checkErrorCodeAndHelpParity(errorRs, helpContentTs, helpDocs) {
  const violations = [];
  const definedCodes = new Set([...errorRs.matchAll(/"(ERR_[A-Z0-9_]+)"/g)].map((m) => m[1]));
  if (definedCodes.size === 0) {
    return ["crates/weslack-core/src/error.rs: no ERR_* error codes found"];
  }

  // Split helpContentTs into zh and en sections
  const enIdx = helpContentTs.indexOf("\n  en:");
  const zhPart = enIdx > 0 ? helpContentTs.slice(0, enIdx) : helpContentTs;
  const enPart = enIdx > 0 ? helpContentTs.slice(enIdx) : "";
  const zhCodes = new Set([...zhPart.matchAll(/"(ERR_[A-Z0-9_]+)"/g)].map((m) => m[1]));
  const enCodes = new Set([...enPart.matchAll(/"(ERR_[A-Z0-9_]+)"/g)].map((m) => m[1]));

  for (const c of zhCodes) {
    if (!enCodes.has(c)) violations.push(`src/i18n/helpContent.ts: [HELP_PARITY] ${c} present in zh but missing in en`);
    if (!definedCodes.has(c)) violations.push(`src/i18n/helpContent.ts: [ERROR_DRIFT] ${c} not defined in error.rs`);
  }
  for (const c of enCodes) {
    if (!zhCodes.has(c)) violations.push(`src/i18n/helpContent.ts: [HELP_PARITY] ${c} present in en but missing in zh`);
    if (!definedCodes.has(c)) violations.push(`src/i18n/helpContent.ts: [ERROR_DRIFT] ${c} not defined in error.rs`);
  }

  for (const { rel, content } of helpDocs) {
    for (const m of content.matchAll(/\b(ERR_[A-Z0-9_]+)\b/g)) {
      if (!definedCodes.has(m[1])) {
        violations.push(`${rel}: [ERROR_DRIFT] documented ${m[1]} does not exist in error.rs`);
      }
    }
    EMOJI_RE.lastIndex = 0;
    if (EMOJI_RE.test(content)) violations.push(`${rel}: [NO_EMOJI] Emoji forbidden in help docs`);
    BUZZWORDS_RE.lastIndex = 0;
    const bz = BUZZWORDS_RE.exec(content);
    if (bz) violations.push(`${rel}: [NO_BUZZWORD] buzzword "${bz[0]}" forbidden in help docs`);
    STATUS_WORDS_RE.lastIndex = 0;
    const sw = STATUS_WORDS_RE.exec(content);
    if (sw) violations.push(`${rel}: [NO_STATUS_WORD] internal status word "${sw[0]}" in help docs`);
    INTERNAL_LEAK_RE.lastIndex = 0;
    const il = INTERNAL_LEAK_RE.exec(content);
    if (il) violations.push(`${rel}: [NO_INTERNAL_LEAK] internal/engineering jargon "${il[0]}" in help docs`);
  }
  return violations;
}

export function checkErrorHandlingHygiene(codeFiles) {
  const violations = [];
  for (const { rel, content } of codeFiles) {
    if ((rel.startsWith("crates/weslack-core/src/") || rel.startsWith("src-tauri/src/")) && rel.endsWith(".rs")) {
      const prodPart = content.split("#[cfg(test)]")[0];
      if (/\.unwrap\(\)/.test(prodPart)) {
        violations.push(`${rel}: [NO_PROD_UNWRAP] avoid .unwrap() in production Rust code; propagate via WeSlackError`);
      }
    }
    if (rel.startsWith("src/") && (rel.endsWith(".ts") || rel.endsWith(".tsx"))) {
      if (/\bcatch\s*(?:\([^)]*\))?\s*\{\s*\}/.test(content)) {
        violations.push(`${rel}: [NO_EMPTY_CATCH] silent empty catch block forbidden in UI code`);
      }
    }
  }
  return violations;
}

export function checkRpcContractParity(tsxFiles, rpcRs) {
  const violations = [];
  const definedMethods = new Set([...rpcRs.matchAll(/"([a-z][a-z0-9_]+)"\s*=>/g)].map((m) => m[1]));
  if (definedMethods.size === 0) {
    return ["crates/weslack-core/src/rpc.rs: [RPC_CONTRACT_PARITY] no RPC dispatch arms found"];
  }
  for (const { rel, content } of tsxFiles) {
    const cleaned = stripJsComments(content);
    let idx = 0;
    while ((idx = cleaned.indexOf("callBackendRpc", idx)) !== -1) {
      let pos = idx + "callBackendRpc".length;
      while (pos < cleaned.length && /\s/.test(cleaned[pos])) pos += 1;
      if (cleaned[pos] === "<") {
        let depth = 0;
        while (pos < cleaned.length) {
          if (cleaned[pos] === "<") depth += 1;
          else if (cleaned[pos] === ">") {
            depth -= 1;
            if (depth === 0) {
              pos += 1;
              break;
            }
          }
          pos += 1;
        }
      }
      while (pos < cleaned.length && /\s/.test(cleaned[pos])) pos += 1;
      if (cleaned[pos] === "(") {
        pos += 1;
        while (pos < cleaned.length && /\s/.test(cleaned[pos])) pos += 1;
        const m = cleaned.slice(pos).match(/^"([a-z][a-z0-9_]+)"/);
        if (m && !definedMethods.has(m[1])) {
          violations.push(`${rel}: [RPC_CONTRACT_PARITY] unknown backend RPC "${m[1]}" — not registered in crates/weslack-core/src/rpc.rs`);
        }
      }
      idx += "callBackendRpc".length;
    }
  }
  return violations;
}

export function checkUxFactoryBudgets(tsxFiles) {
  const violations = [];
  for (const { rel, content } of tsxFiles) {
    const cleaned = stripJsComments(content);
    const blockingMatch = cleaned.match(/\bwindow\.(confirm|alert|prompt)\s*\(/);
    if (blockingMatch) {
      violations.push(`${rel}: [NO_BLOCKING_BROWSER_DIALOG] forbidden window.${blockingMatch[1]}() — use <ConfirmActionDialog> or <UndoToastRegion>`);
    }
    if ((rel === "src/App.tsx" || rel.startsWith("src/features/")) && /<pre\b/.test(cleaned)) {
      violations.push(`${rel}: [NO_RAW_PRE_DIGEST] raw <pre> block forbidden in product views — render structured typography instead`);
    }
    const lineCount = content.split("\n").length;
    if (rel === "src/App.tsx" && lineCount > 1200) {
      violations.push(`${rel}: [COMPONENT_LINE_BUDGET] src/App.tsx has ${lineCount} lines (budget <= 1200) — extract views into src/features/ or src/ui/`);
    }
    if ((rel.startsWith("src/features/") || rel.startsWith("src/ui/")) && rel.endsWith(".tsx") && lineCount > 850) {
      violations.push(`${rel}: [COMPONENT_LINE_BUDGET] ${rel} has ${lineCount} lines (budget <= 850) — keep components focused`);
    }
    if (rel.endsWith(".tsx")) {
      const footerRe = /<div\s+className="[^"]*\b(?:card-footer|decision-card-actions)\b[^"]*"[^>]*>/g;
      let match;
      while ((match = footerRe.exec(cleaned)) !== null) {
        let pos = match.index + match[0].length;
        let depth = 1;
        while (pos < cleaned.length && depth > 0) {
          const nextOpen = cleaned.indexOf("<div", pos);
          const nextClose = cleaned.indexOf("</div>", pos);
          if (nextClose === -1) break;
          if (nextOpen !== -1 && nextOpen < nextClose && /[\s>]/.test(cleaned[nextOpen + 4] || "")) {
            depth += 1;
            pos = nextOpen + 4;
          } else {
            depth -= 1;
            pos = nextClose + 6;
          }
        }
        const block = cleaned.slice(match.index + match[0].length, pos);
        const withoutMenus = block.replace(/<ActionOverflowMenu[\s\S]*?\/>/g, "");
        const buttonCount = (withoutMenus.match(/<button\b/g) || []).length;
        if (buttonCount > 3) {
          violations.push(`${rel}: [CARD_FOOTER_ACTION_BUDGET] card action bar has ${buttonCount} direct <button> items (budget <= 3) — move secondary actions into <ActionOverflowMenu>`);
        }
      }
    }
  }
  return violations;
}

export function checkWorkspaceInvariants(rootDir = REPO_ROOT) {
  const codeFiles = [
    ...walkFiles(join(rootDir, "crates"), [".rs"]),
    ...walkFiles(join(rootDir, "src-tauri", "src"), [".rs"]),
    ...walkFiles(join(rootDir, "src"), [".ts", ".tsx"]),
    ...walkFiles(join(rootDir, "scripts"), [".mjs", ".js"]),
  ].map((full) => ({ rel: relative(rootDir, full).replace(/\\/g, "/"), content: readFileSync(full, "utf8") }));

  const tsxFiles = walkFiles(join(rootDir, "src"), [".ts", ".tsx"]).map((full) => ({
    rel: relative(rootDir, full).replace(/\\/g, "/"),
    content: readFileSync(full, "utf8"),
  }));
  const styleCssFiles = walkFiles(join(rootDir, "src", "styles"), [".css"]).map((full) => ({
    rel: relative(rootDir, full).replace(/\\/g, "/"),
    content: readFileSync(full, "utf8"),
  }));
  const helpDocs = walkFiles(join(rootDir, "docs", "help"), [".md"]).map((full) => ({
    rel: relative(rootDir, full).replace(/\\/g, "/"),
    content: readFileSync(full, "utf8"),
  }));

  const plansJson = readFileSync(join(rootDir, "src", "catalog", "plans.json"), "utf8");
  const tokensCss = readFileSync(join(rootDir, "design", "tokens.css"), "utf8");
  const enhancementsTs = readFileSync(join(rootDir, "src", "lib", "modernWebEnhancements.ts"), "utf8");
  const errorRs = readFileSync(join(rootDir, "crates", "weslack-core", "src", "error.rs"), "utf8");
  const rpcRs = readFileSync(join(rootDir, "crates", "weslack-core", "src", "rpc.rs"), "utf8");
  const helpContentTs = readFileSync(join(rootDir, "src", "i18n", "helpContent.ts"), "utf8");

  return [
    ...checkCodeRedlines(codeFiles),
    ...checkErrorHandlingHygiene(codeFiles),
    ...checkCatalogSot(plansJson, tsxFiles),
    ...checkTokensAndStyles(tokensCss, styleCssFiles, tsxFiles, enhancementsTs),
    ...checkErrorCodeAndHelpParity(errorRs, helpContentTs, helpDocs),
    ...checkRpcContractParity(tsxFiles, rpcRs),
    ...checkUxFactoryBudgets(tsxFiles),
  ];
}

function runSelftest() {
  const validTokens = `:root { --font-sans: "PingFang SC"; --font-mono: monospace; --font-size-xs: 0.75rem; --font-size-sm: 0.8125rem; --radius-sm: 4px; accent-color: var(--color-accent); } @supports (color: light-dark(white, black)) { :root { --color-bg: light-dark(#fff, #000); } }`;
  const validCss = `.checkbox-input {} .radio-input {} @supports not (accent-color: auto) { .checkbox-input {} .radio-input {} }`;
  const validEnh = `if (!("closedBy" in HTMLDialogElement.prototype)) {}`;
  const validPlans = JSON.stringify({ plans: [{ price_label: "¥49", annual_note: "14 天", quota_note: "3,000" }] });

  const cases = [
    ["RL1 simulated write", () => checkCodeRedlines([{ rel: "crates/x.rs", content: "CGEventPost(kCGHIDEventTap, ev);" }])],
    ["RL2 memory scan", () => checkCodeRedlines([{ rel: "crates/x.rs", content: "ReadProcessMemory(h, addr, buf, n, out);" }])],
    ["No local Ollama spawn", () => checkCodeRedlines([{ rel: "crates/x.rs", content: 'Command::new("ollama").arg("pull");' }])],
    ["Catalog hardcoded price", () => checkCatalogSot(validPlans, [{ rel: "src/App.tsx", content: "<span>¥49</span>" }])],
    ["Raw CSS unit", () => checkTokensAndStyles(validTokens, [{ rel: "src/styles/app.css", content: validCss + "\n.x { padding: 12px; }" }], [], validEnh)],
    ["Raw CSS color", () => checkTokensAndStyles(validTokens, [{ rel: "src/styles/app.css", content: validCss + "\n.x { color: rgba(0,0,0,0.5); }" }], [], validEnh)],
    ["Inline style in TSX", () => checkTokensAndStyles(validTokens, [{ rel: "src/styles/app.css", content: validCss }], [{ rel: "src/App.tsx", content: '<div style={{ margin: 4 }} />' }], validEnh)],
    ["Emoji in TSX", () => checkTokensAndStyles(validTokens, [{ rel: "src/styles/app.css", content: validCss }], [{ rel: "src/App.tsx", content: "<span>🚀</span>" }], validEnh)],
    ["Missing closedby fallback", () => checkTokensAndStyles(validTokens, [{ rel: "src/styles/app.css", content: validCss }], [{ rel: "src/App.tsx", content: '<dialog closedby="any" />' }], "// none")],
    ["Help zh/en parity drift", () => checkErrorCodeAndHelpParity('"ERR_A"', 'zh: { code: "ERR_A" }\n  en: { code: "ERR_B" }', [])],
    ["Prod Rust unwrap()", () => checkErrorHandlingHygiene([{ rel: "crates/weslack-core/src/x.rs", content: "pub fn f(x: Option<i32>) -> i32 { x.unwrap() }" }])],
    ["Silent empty catch in UI", () => checkErrorHandlingHygiene([{ rel: "src/App.tsx", content: "try { foo(); } catch (e) { }" }])],
    ["Internal/engineering jargon leak in UI", () => checkTokensAndStyles(validTokens, [{ rel: "src/styles/app.css", content: validCss }], [{ rel: "src/App.tsx", content: "<span>驱动 Console CRM 按 onto_products 核价，0600 权限</span>" }], validEnh)],
    ["Buyer copy P0/P1 & payload jargon leak", () => checkTokensAndStyles(validTokens, [{ rel: "src/styles/app.css", content: validCss }], [{ rel: "src/App.tsx", content: "<span>过去 24 小时 P0/P1 事件与推送载荷</span>" }], validEnh)],
    ["Unknown frontend-to-backend RPC method", () => checkRpcContractParity([{ rel: "src/App.tsx", content: 'await callBackendRpc<{ ok: boolean }>("nonexistent_rpc_call", {});' }], '"bootstrap" => Ok(json!({})),')],
    ["Blocking window.confirm dialog in UI", () => checkUxFactoryBudgets([{ rel: "src/features/MemoryHubView.tsx", content: 'if (!window.confirm("delete?")) return;' }])],
    ["Raw <pre> digest dump in feature view", () => checkUxFactoryBudgets([{ rel: "src/features/AgentInboxView.tsx", content: '<pre className="raw-pre">{brief}</pre>' }])],
    ["Monolith App.tsx line budget exceeded", () => checkUxFactoryBudgets([{ rel: "src/App.tsx", content: "const x = 1;\n".repeat(1205) }])],
    ["Card footer action button explosion (>3)", () => checkUxFactoryBudgets([{ rel: "src/features/ChannelsView.tsx", content: '<div className="card-footer"><button>1</button><button>2</button><button>3</button><button>4</button></div>' }])],
  ];

  for (const [name, fn] of cases) {
    const res = fn();
    if (res.length === 0) {
      console.error(`[lint-invariants --selftest] FAIL: mutation "${name}" was not caught!`);
      process.exit(1);
    }
  }
  console.log(`[lint-invariants --selftest] PASS: all ${cases.length}/${cases.length} injected violations caught.`);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  if (process.argv.includes("--selftest")) {
    runSelftest();
  } else {
    const violations = checkWorkspaceInvariants(REPO_ROOT);
    if (violations.length > 0) {
      console.error(`[lint-invariants] FAIL (${violations.length} violation(s)):`);
      for (const v of violations) console.error("  - " + v);
      process.exit(1);
    }
    console.log("[lint-invariants] PASS: 0 invariant violations.");
  }
}
