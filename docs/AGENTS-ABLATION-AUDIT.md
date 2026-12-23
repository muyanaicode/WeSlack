# WeSlack `AGENTS.md` Ablation & Codeification Audit (D-041 Prompt 7.2 / 7.3)

> **Audit Date**: 2026-12-23
> **Authority**: Company Decision `D-041` (`~/Dev/ai-native-core/contracts/silicon-valley-engineering-standard.v1.md`)
> **Repository**: `/Users/clarkfan/WeSlack`
> **Prior Empirical Ablation Baseline**: 9-run blinded 3-condition ablation recorded in `AGENTS.md` (Condition C pruned `90.0%` of agent-facing prose while preserving score `10.0 vs 10.0`, reducing input tokens by `20.1%` and cache reads by `27.2%`, with `0/3` opens across 10 internal specs).

---

## 1. Exact Byte Inventory of WeSlack Instruction & Governance Files

All byte counts measured directly from disk on `main` prior to D-041 additions:

| File Path | Bytes | Lines | Loaded Every Turn? | Budget / Status | 3-Way Classification |
| :--- | ---: | ---: | :--- | :--- | :--- |
| `AGENTS.md` | **4,347** | 36 | Yes (repo entrypoint) | `<= 12,288 B` (**35.4%**) · PASS | **Keep** (847 B core + 598 B design-workflow pointer) + **Prune/Watch** (2,902 B auto-injected EGC block) |
| `CLAUDE.md` | **227** | 4 | Yes (Claude bridge) | `<= 800 B` (**28.4%**) · PASS | **Keep** (thin `@AGENTS.md` pointer; previously pruned from 2.9 KB) |
| `design/README.md` | **149** | 3 | On-demand (UI work) | Pointer-only · PASS | **Keep** (pruned pointer to `tokens.css` / `*.op` / `design doctor`) |
| `.design-workflow/rules/design-workflow.md` | **147** | 3 | On-demand (UI work) | Pointer-only · PASS | **Keep** (pruned pointer; rules compiled into `design doctor` + `lint-invariants.mjs`) |
| `docs/ADR/ADR-001-to-005.md` | **487** | 4 | On-demand | Pruned rationale · PASS | **Codeified** (all mechanical red lines enforced in `lint-invariants.mjs` & `invariants.rs`) |
| `design/DESIGN.md` | **3,002** | 32 | On-demand (UI work) | Compact system doc · PASS | **Keep** (high-level aesthetic trade-offs) + **Codeified** (tokens/colors/units/emojis enforced in `lint-invariants.mjs`) |
| `docs/ADR/ADR-006-personal-agent.md` | **4,666** | 29 | On-demand | Architectural ADR · PASS | **Keep** (Perceive/Remember/Act/Handoff architectural rationale) |
| `factory/task-spec.json` | **1,718** | 44 | Machine-consumed | Factory scope contract | **Codeified** (consumed by `factory-guard.py`; FM-005..FM-028 mapped to linters) |
| `docs/help/zh/README.md` | **4,180** | 26 | End-user doc | Checked by `lint-invariants.mjs` | **Keep** (end-user Simplified Chinese handbook; error-code parity enforced mechanically) |
| `docs/help/en/README.md` | **4,099** | 26 | End-user doc | Checked by `lint-invariants.mjs` | **Keep** (end-user English handbook; zh/en error-code parity enforced mechanically) |
| `README.md` | **13,249** | 195 | External human/GEO | Checked by `landing-page-gate` | **Keep** (public GitHub README; not auto-injected into coding agent prompts) |
| `docs/HANDOFF.md` | **76,648** | 304 | Top section on-demand | Append-only ledger | **Prune / Archive Candidate** (archive pre-2026-12 entries into `docs/archive/` once >100 KB; never auto-load full file) |

### `AGENTS.md` Internal Byte Breakdown (`4,347 B` total)

1. **Core product contract & 3 executable gate commands**: `847 B` (`19.5%`) — **Keep**
2. **Managed `BEGIN:DESIGN-WORKFLOW` block**: `598 B` (`13.8%`) — **Keep** (managed by `design init`)
3. **Machine-generated `<!-- egc:start --> ... <!-- egc:end -->` memory block**: `2,902 B` (`66.8%`) — **Prune / Watch** (keep capped under `4 KB` so total `AGENTS.md` stays well below `12,288 B`; older completed session decisions can be compacted during EGC refresh)

---

## 2. Three-Way Classification Summary & Codeification Matrix (Prompt 7.2 & 7.3)

### A. Codeified — All 19 Self-Healing Invariant Rules in `scripts/lint-invariants.mjs`

Every mechanical rule previously written as prose in `AGENTS.md`, `design/DESIGN.md`, `docs/PRD.md`, `docs/BUSINESS-MODEL.md`, and `factory/task-spec.json` is compiled into executable, self-teaching checks in `scripts/lint-invariants.mjs` and verified via mutation negative controls (`node scripts/lint-invariants.mjs --selftest`, **19/19** injected violations caught):

| # | Rule ID / Self-Test Case | Enforced Function in `scripts/lint-invariants.mjs` | Self-Teaching Error Guidance |
| :-: | :--- | :--- | :--- |
| 1 | `RL1_SIMULATED_WRITE` / `RL1_APPLESCRIPT_KEYSTROKE` / `RL1_AUTOMATION_CRATE` | `checkCodeRedlines` | Blocks `CGEventPost`, `SendInput`, `keystroke`, `enigo`, `robotjs` across Rust/TS/JS |
| 2 | `RL2_MEMORY_INJECTION` / `RL2_PTRACE_WCDB` | `checkCodeRedlines` | Blocks `ReadProcessMemory`, `ptrace`, `sqlcipher`, `PRAGMA key` |
| 3 | `NO_LOCAL_OLLAMA_SPAWN` | `checkCodeRedlines` | Blocks `Command::new("ollama")` and `ollama pull/serve/run` |
| 4 | `CATALOG_SOT` | `checkCatalogSot` | Blocks hardcoded commercial prices/quotas; directs to `src/catalog/plans.json` |
| 5 | `NO_RAW_UNIT` | `checkTokensAndStyles` | Blocks raw `px`/`rem`/`ms` in `src/styles/*.css`; directs to `design/tokens.css` variables |
| 6 | `NO_RAW_COLOR` / `NO_GRADIENT` | `checkTokensAndStyles` | Blocks hex/`rgba`/`oklch` literals and `gradient()`; enforces `var(--color-*)` |
| 7 | `NO_INLINE_STYLE` | `checkTokensAndStyles` | Blocks React `style={{...}}` in `src/**/*.{ts,tsx}` |
| 8 | `NO_EMOJI` / `NO_BUZZWORD` / `NO_STATUS_WORD` | `checkTokensAndStyles` & `checkErrorCodeAndHelpParity` | Blocks Emoji, AI-slop buzzwords, and internal status words (`现行`/`归档`/`草稿`) |
| 9 | `PROGRESSIVE_CLOSEDBY` / `PROGRESSIVE_LIGHT_DARK` / `PROGRESSIVE_ACCENT_COLOR` | `checkTokensAndStyles` | Enforces Baseline progressive enhancement guards (`@supports`, `closedBy` feature detect) |
| 10 | `HELP_PARITY` / `ERROR_DRIFT` | `checkErrorCodeAndHelpParity` | Enforces 1:1 `ERR_*` parity across `error.rs`, `helpContent.ts` (zh/en), and `docs/help/*` |
| 11 | `NO_PROD_UNWRAP` | `checkErrorHandlingHygiene` | Blocks `.unwrap()` in production Rust (`crates/weslack-core/src/`, `src-tauri/src/`) |
| 12 | `NO_EMPTY_CATCH` | `checkErrorHandlingHygiene` | Blocks silent empty `catch {}` blocks in `src/**/*.{ts,tsx}` |
| 13 | `NO_INTERNAL_LEAK` (architecture jargon) | `checkTokensAndStyles` | Blocks `onto_products`, `Console CRM`, `0600 权限`, `FDE`, `ADR-*`, `RRF`, `BM25` in UI/help |
| 14 | `NO_INTERNAL_LEAK` (ops/buyer jargon) | `checkTokensAndStyles` | Blocks `P0/P1`, `推送载荷`, internal growth jargon from buyer-facing surfaces |
| 15 | `RPC_CONTRACT_PARITY` | `checkRpcContractParity` | Verifies every `callBackendRpc("<name>")` exists in `crates/weslack-core/src/rpc.rs` |
| 16 | `NO_BLOCKING_BROWSER_DIALOG` | `checkUxFactoryBudgets` | Blocks `window.confirm/alert/prompt`; directs to `<ConfirmActionDialog>` / `<UndoToastRegion>` |
| 17 | `NO_RAW_PRE_DIGEST` | `checkUxFactoryBudgets` | Blocks raw `<pre>` dumps in `src/App.tsx` and `src/features/` |
| 18 | `COMPONENT_LINE_BUDGET` | `checkUxFactoryBudgets` | Enforces `src/App.tsx <= 1200` lines and `src/{features,ui}/*.tsx <= 850` lines |
| 19 | `CARD_FOOTER_ACTION_BUDGET` (+ `SINGLE_CHEVRON`, `FM010_AUTOFIT_MIN`, token tier budgets) | `checkUxFactoryBudgets` & `checkTokensAndStyles` | Caps direct card footer `<button>` count at `<= 3` (overflow to `<ActionOverflowMenu>`) |

### B. Additional Executable Gates (Rust + Offline Evals + Company Standard)

| Gate | Location | What It Proves Mechanically |
| :--- | :--- | :--- |
| Type & storage privacy red lines | `crates/weslack-core/tests/invariants.rs` | Public settings omit secrets, CRM/Cloud DTOs omit raw chat, unwhitelisted fail-closed, `FamilyInner` blocks exports |
| D-033 zero-trust & OpenWaka isolation | `crates/weslack-core/tests/{d033_zero_trust_and_routing,openwaka_memory_isolation}.rs` | `untrusted-context/v1` escaping, `filehelper` routing, 4-scope isolation, audience-change note reset |
| **D-041 PBT + 500-Seed DST** | `crates/weslack-core/tests/pbt_and_dst.rs` | 2,000-trial PBT × 3 properties + delta-debugging shrinker negative control + 500-seed bit-identical DST + 36/36 live Rust eval parity |
| **D-041 Offline Golden Evals** | `evals/{golden_cases.json,baseline.json,run-evals.mjs}` | 36 golden cases graded in fresh-context rubric grader + `--regression-test` negative control |
| **D-041 GEO v2 Stack** | `scripts/build-landing-site.mjs` + `verify-geo-stack.mjs --strict` | `<=10KB` curated `/llms.txt` (14 HTTPS links, `## Optional`), explicit `OAI-SearchBot`/`PerplexityBot`/`ClaudeBot` `robots.txt` split |
| **D-041 Engineering Standard Gate** | `~/Dev/ai-native-core/scripts/verify-engineering-standard.py --repo /Users/clarkfan/WeSlack` | Zero blocking DDL, zero excuse/slop comments or tautological assertions, zero unsafe `shell=True`/`eval`, `AGENTS.md <= 12KB`, `CLAUDE.md <= 800B` |
| Design system gate | `.design-workflow/bin/design doctor --strict` | Token/screen/export contract integrity |

### C. Keep (High-Level Non-Automatable Judgment Only)

- Core product identity and architectural framing in `AGENTS.md` (`847 B`), `design/DESIGN.md` aesthetic principles, and `docs/ADR/ADR-006-personal-agent.md`.
- Thin bridges (`CLAUDE.md` `227 B`, `design/README.md` `149 B`, `.design-workflow/rules/design-workflow.md` `147 B`).

### D. Prune / Watchlist (Actionable Hygiene Triggers)

1. **`AGENTS.md` EGC Memory Block (`2,902 B`)**: Currently healthy (`4,347 / 12,288 B` total), but represents `66.8%` of `AGENTS.md`. If total `AGENTS.md` ever exceeds `8,000 B`, compact oldest EGC decision bullets rather than expanding prose.
2. **`docs/HANDOFF.md` (`76,648 B`)**: Never auto-load in full; read only the top active section. When size crosses `100 KB`, archive older completed milestones into `docs/archive/HANDOFF-2026.md` keeping the active file concise.
3. **Zero Uncompiled Prose Drift**: Any future bug fix in WeSlack MUST add a deterministic check in `scripts/lint-invariants.mjs` (with a `--selftest` mutation case) or a Rust property/regression test in `crates/weslack-core/tests/` instead of appending reminder prose to `AGENTS.md`.
