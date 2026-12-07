# WeSlack Desktop & Sidecar Prototype Validation Findings (OpenDesign + Stitch Synthesis)

- **Date:** 2026-12-07
- **Benchmarks:** Linear (recessed sidebar + keyboard-first `⌘K`/`⌘1..7`), Raycast (compact trust pill + single-focus command header), Apple macOS Sequoia HIG (recessed navigation surface vs elevated detail canvas, zero decorative gradients).
- **Validated Improvements:**
  1. **Header Vertical Compression (~180px -> ~92px):** Replaced the 3-tier stacked boxes (topbar + gray data-destination banner + 7-col pill box) with a single-row macOS command bar (custom geometric brand emblem + status pill + inline local-privacy trust pill + `⌘K` search button) above a sleek hairline tab strip.
  2. **Depth Separation:** Left channel rail uses recessed `--color-surface-subtle` background with inline quick channel filter (`筛选 #频道...`), contrasting cleanly against elevated `--color-surface` conversation spans.
  3. **Above-the-Fold Deal Timeline:** Collapsed the 3-control "+ 添加锚点" form behind an inline dashed `+ 添加锚点` toggle chip so the actual client conversations & Decision 2.B triage cards appear immediately above the fold on 1440×900, 1180×820, 1024×768, and 390×844.
  4. **Anti-Slop Guard:** Adopted Stitch's crisp structural layout while rejecting its default purple/indigo `#4f46e5` accent in favor of WeSlack's calibrated single-accent WeChat Emerald (`#058843` / `#22d376`) from `design/tokens.css`.
