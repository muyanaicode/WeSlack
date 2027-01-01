# HANDOFF — WeSlack 跨会话交接索引

> 唯一权威任务交接账本。每次收工或换智能体前更新当前任务段（3–8 行），只提交本任务涉及文件。

## 🟢 2027-01-01 · 原生 macOS 微信磁吸跟随 + 贴边顶部实时双策略话术栏正式交付与签名安装

- **做了什么**：① 彻底替换在微信 4.x 下报 `-1719` 的 `osascript System Events` 方案，新增原生 Objective-C/CoreGraphics 模块（`src-tauri/src/macos_window.m` / `macos_window.rs`），基于 `CGWindowListCopyWindowInfo` + `NSScreen.visibleFrame` + `NSWorkspaceDidActivateApplicationNotification` 实现零辅助功能权限、多显示器半开边界精确定位、`微信输入法`/占位窗过滤、单原子 `AtomicU64 (generation, active)` 260ms 磁吸跟随（仅在微信或 WeSlack 前台时置顶，切换其他应用自动让位，退出时 `Drop` + `Condvar` 回收线程）及菜单栏「磁吸贴紧微信旁（带话术）」与「退回宽屏」`unsnap_sidecar_window` 还原；② 新增 `window_tracker.rs` 自适应磁吸规划与 4 项单测（`crates/weslack-core/tests/magnetic_sidecar_snap.rs`），并修复 `models.rs` 历史配置缺 `snap_to_wechat_right` 默认被置 `false` 的回归；③ 新增纯令牌组件 `src/features/WeChatSidecarReplyDock.tsx` 挂于贴边模式顶部，顶栏升级为一键「磁吸微信 / 退回宽屏」主按钮，打开即展示磁吸状态、最近活跃微信会话切换器、内联 `DualStrategyReplyDeck` 双策略回复（含报价矛盾/承诺风控警告、1 键「复制并切回微信」、防重入「换一版」与「清除话术」）及 3 键快捷栏。
- **验证与盲审**：Rust 全仓 release 测试通过（含 `magnetic_sidecar_snap` 4/4、`p1_1_sidecar_dirs_and_token_cap` 5/5、`personal_agent_100x_ops` 7/7、`perf_100x_budget` 1/1）、`src-tauri` release 构建 0 警告；`npm test`（16/16 E2E + `lint-invariants` 0 违规 + 19/19 自测 + D-041 36/36）、`npm run build`、`design doctor --strict`（0/0）、`verify-modern-web --changed-only`（0 发现）、D-044 `verify-novice-readiness`（`100/100/100`，0 P0/0 P1）、`factory-guard`（exit 0）全绿；跨模型盲审（`auto/claude-haiku-5-5` + `auto/gpt-6-luna` 多轮收敛至 **0 P0 / 0 P1 `VERDICT: PASS`**）。
- **真机实测与桌面交付**：`WeSlack Local Signer` 重签安装 `/Applications/WeSlack.app`（`arm64` v0.4.0，`codesign --verify --deep --strict` PASS）并重启常驻；编译探针实测命中真实微信主窗 `wechat=(196,33,1020x834)`、`screen=(0,33,1470x923)`；`weslack-cli rpc generate_dual_strategy_replies` 在真实 583 会话库返回 2 套双策略回复并自动检出 `#91` vs `#114` 报价冲突；`ego-browser` 420×834 贴边实测一键切换、双卡渲染、0 溢出、清除防死循环与退回宽屏全通过。回滚：`git revert HEAD --no-edit && node scripts/bundle-macos-app.mjs --install`。

## 🟢 2027-01-01 · Sprint100 Track C 正式推送 `origin/main`、签名安装 `/Applications/WeSlack.app` 并通过编译产物实测（`06db544`）

- **交付与验收**：盲审 Critic 双路 `VERDICT: PASS`（`task-2676`、`task-2793`）、全仓 `npm test`（16/16 E2E + 19/19 不变量 + 36/36 D-041）+ Rust 173/173 + `factory-guard` exit 0 + AGOS `RUN-019` `ALLOW` 推至 `github.com/muyanaicode/WeSlack` `main`（`06db544`，`gh` 已恢复 `iPythoning`）；已离线打包并通过 `WeSlack Local Signer` 重签安装 `/Applications/WeSlack.app`（`arm64` v0.4.0，`codesign --verify --deep --strict` PASS）。
- **编译后二进制真机实测**：直接调用 `target/release/weslack-cli rpc` 实测通过：① `export_watermarked_deliverable` 对 128×128 PNG 加水印输出 `5041 B`（`backend=magick`，原图 SHA-256 未变）；② `export_formula_quote_xlsx` 对双页含 `A1*1.2` 公式 `.xlsx` 模板无损追加报价页（`template_sheet_append`，`preserved_sheet_count=3`，原公式与原模板 SHA-256 100% 保持不变）。回滚：`git revert 06db544`。

## 2026-12-31 · Sprint100 Track C · 真实多工作表 `.xlsx` 模板克隆与实时公式自动填充（`[checkpoint]` 本地已提交待集成）

- **做了什么**：① Rust 后端（`sales_deliverables.rs`）：`FormulaQuoteExportRequest` 新增可选 `template_path`，`FormulaQuoteExportReceipt` 扩展 `template_mode` 与 `preserved_sheet_count`；对显式与自动发现模板统一执行符号链接/敏感路径/应用包/`..` 拦截 + `O_NOFOLLOW` 单句柄 `(dev, ino)` 锁定 + 10 MB 上限隔离 `0o700` 暂存；在隔离工作区内以 `python3 -I` 零第三方依赖完成 OOXML 克隆（120 条目 / 24 MB / 50x 压缩比 / XXE `<!DOCTYPE`/`<!ENTITY` / ZIP 路径穿越硬拦截），支持 `template_placeholder_fill`（解析 `sharedStrings` 占位符并扩展明细行、移位公式与合并单元格、保留样式 `s` 与其余工作表逐字节不变）与 `template_sheet_append`（100% 保留原工作表并追加唯一名 `自动算价明细` 实时公式表），无 `python3` 时回退纯 Rust 内置生成器，落盘后复核 `(dev, ino)` + `sha256_before == sha256_after`；② Tauri/前端（`src-tauri/src/lib.rs` / `bridge.ts` / `types.ts` / `FormulaQuoteExportPanel.tsx`）：新增 `/usr/bin/osascript` 显式 argv `.xlsx` 模板选择器 `pick_xlsx_template_file` 与防重入「选择 .xlsx 模板 / 清除」控件，结果卡如实展示保留工作表数与未改动状态。
- **验证结果**：`multisheet_xlsx_template` 3/3 + `last_mile_deliverables` 5/5 + 全仓 Rust 173/173（`TZ=UTC cargo test --workspace --release --offline`，含 `perf_100x_budget` `bootstrap=6.48ms`、`hybrid_search=3.87ms`）PASS，`src-tauri` `cargo check --offline` 0 错 0 警；`npm run build` + `npm test`（`lint-invariants` 0/19 + `--selftest` 19/19、`tsc` 0 错、`node --test` 16/16、`verify:d041` 36/36）+ `design doctor --strict` 0/0 + `verify-modern-web --changed-only` 0 发现 + `verify-novice-readiness` `FormulaQuoteExportPanel.tsx` 100/100/100（0 P0/0 P1）全绿。
- **阻碍与下一步**：本机并发高负载下 unoptimized debug `perf_100x_budget` 存在宿主机抖动，且 `23:40–23:59` 本地跨零点窗口会触及既有 `personal_agent_100x_brain` 当日去重用例；`TZ=UTC` release 全量 173/173 稳定 PASS。仅本地提交未推送、未构建 `.app`，待主控汇合复核。

## 🟢 2026-12-31 · Track 4 最后一公里闭环正式推送 `origin/main` 并签名安装 `/Applications/WeSlack.app`（`c208711`）

- **Round 4 收口与全门禁**：补齐水印原件单句柄 `O_NOFOLLOW` + `(dev, ino)` 同步流式哈希拷贝（50 MB 上限）、PDF 120 页上限、`validate_watermark_text_input` & `xml_escape` 双向控制符拦截、非 macOS 显式报错、报价空单价/税率/汇率校验及 `template_untouched === true` 如实渲染；全仓 Rust 170/170 + `npm test`（16/16 + d041 36/36）+ `design doctor --strict` 0/0 + `verify-modern-web` 0 + D-044 `100/100/100` + `factory-guard` exit 0 + 跨模型盲审双路（Rust + React）`VERDICT: PASS` + AGOS `RUN-018` `ALLOW`。
- **推送与桌面交付**：已推至 `github.com/muyanaicode/WeSlack` `main`（`c2087111f2150844d8221e5201bfab57611e254e`，`gh` 已自动切回 `iPythoning`），离线编译并通过 `WeSlack Local Signer` 重签安装至 `/Applications/WeSlack.app`（`arm64` v0.4.0，`2026-12-31 20:34:30`）。回滚：`git revert c208711 7e642bc 713a199 10cf992`。

## 2026-12-31 · Track 4 · Last-Mile Novice-Visible Loop：原生目录选择 + 原件只读加水印 + 一键公式 `.xlsx` 报价单 + Round 2 盲审全量清零（`[checkpoint]` 本地已提交）

- **做了什么**：① 原生 macOS 文件夹/文件选择与访达定位：`src-tauri/src/lib.rs` 新增显式 argv（零 `sh -c`/零按键模拟）命令 `pick_directory` / `pick_deliverable_file` / `reveal_in_finder`，`src/lib/bridge.ts` 补齐桌面调用与浏览器预览降级，`SalesWorkspaceSettingsSection.tsx` 统一「文件夹」文案并为三目录补齐「选择文件夹」与「打开导出文件夹」（使用 `latestSettingsRef` 防异步覆写）；② Round 2 后端安全加固（`sales_deliverables.rs` + `src-tauri/src/lib.rs`）：全部 `python3` 子进程强制 `-I` 并给所有 `python3`/`magick`/`pdftoppm` 设置隔离 `0o700` `.current_dir`；源图先拷入隔离 `source_input.<ext>` 阻断 ImageMagick `[`/`(` 语法注入且物理隔离原件；校验 `export_dir` 与 `source_path` 非敏感/非 bundle/非软链；文件名拒绝控制字符/双向控制符与错误后缀；改用原子 `hard_link`（遇冲突 `_2`/`_3`，跨卷 `EXDEV` 回退 `create_new`+`copy`）防覆写，且落盘后完整性校验失败立即清理 `dst_path`；`validate_reveal_or_open_path` 与共用 `reveal_validated_export_path_native` 统一展开 `~`、拒绝末段及中间软链、严格限定导出文件夹与交付白名单后缀（`.xlsx`/`.pdf`/`.png`/`.jpg`/`.jpeg`/`.webp`）、`O_NOFOLLOW`+`(dev,ino)` 防 TOCTOU 并统一 `/usr/bin/open -R --` 仅访达高亮绝不执行；③ Round 2 小白体验加固（`SalesDeliverablesDialog.tsx` / `FormulaQuoteExportPanel.tsx` / `SalesWorkspaceSettingsSection.tsx` / `ChiefOfStaffView.tsx`）：`handlePickSourceFile` 增 `pickingSourceRef`/`pickingSource` + `finally` 防重入；水印结果卡据真实字段动态渲染绿/警双态并彻底去除 SHA-256 十六进制与「指纹」黑话；清除「公式报价单/斜铺/资料夹/PI」黑话、移除输入汇总条 `aria-live="polite"` 并在编辑明细时自动清理过期回执。
- **验证结果**：`last_mile_deliverables` 5/5 + 全仓 Rust 170/170 PASS（0 警告，`src-tauri` `cargo check --offline` 0 错 0 警）；`npm run build` 0 错、`npm test`（`lint-invariants` 0/19 + `--selftest` 19/19、`tsc` 0 错、`node --test` 16/16、`verify:d041` 36/36）PASS、`.design-workflow/bin/design doctor --strict`（0 错 0 警）、`verify-modern-web --changed-only`（0 发现）、`verify-novice-readiness`（4 处改动 `.tsx` 全 100/100/100、0 P0/0 P1）、`factory-guard.py audit` PASS。
- **阻碍与下一步**：本轮 Round 2 全部 5 项 P1 与关键 P2 已在 `main` 完成单次干净本地提交（未推送、未打 `.app`），待交接主智能体复核后决定是否推送与打包。

## 2026-12-31 · Wave 2 · P1-1 磁吸跟随 + 三目录只读写拦截 + 防呆设置/Responses/日 Token 熔断 + 快捷三键与预置技能（`[checkpoint]` 本地已提交待集成）

- **做了什么**：① 磁吸真跟随：`window_tracker.rs` 节流降至 `1000ms` 并新增 `<=4px` 防抖判定，`src-tauri/src/lib.rs` 防抖重定位，`bridge.ts`/`useWeSlackState.ts` 接通 `sync_sidecar_bounds`（`1200ms` 节流，非 Tauri 优雅空降级）并在设置新增 `snap_to_wechat_right`；② 三目录物理只读写拦截：`models.rs` 扩展 `product_catalog_dir`/`quote_template_dir`/`export_output_dir`，`agent_acp.rs` 落地逐组件防软链/防 `..` 穿越 `validate_workspace_write_path` 并在 `fs/write_text_file` 与权限请求中 100% fail-closed 拦截只读目录；③ 防呆设置与日 Token 硬熔断：`provider_config.rs`/`deep_analysis.rs` 支持 OpenAI `/v1/responses` 解析与空响应兜底、纯文本模型视觉自动灰置关闭、可选 `usd_cny_rate` 注入报价上下文，`ai_metering.rs`/`local_runtime.rs`/`rpc.rs` 上线自然日 `daily_token_limit`（79% `normal`/80% `amber_80`/100% `blocked_100` 硬熔断降级 Tier 1/0），新增 `TokenMeterBar.tsx` 与 `SalesWorkspaceSettingsSection.tsx`（`App.tsx` `1104<=1200`）；④ 快捷三键与预置技能：`ChiefOfStaffView.tsx`/`personal_agent_loop.rs`/`storage.rs` 落地常驻 `总结`/`回复建议`/`提取订单` + `清空对话` + 双形态纯 SVG 回形针附件入口，`living_brain.rs`/`skills_registry.rs` 预置 `order-to-excel` 与 `pi-template-filler` 技能。
- **验证结果**：新增 `p1_1_sidecar_dirs_and_token_cap` 5/5 + 全仓 Rust 164/164 PASS（release `perf_100x_budget` PASS，`bootstrap=4.76ms`、`src-tauri` 0 错 0 警）；`npm test`（`lint-invariants` 0/19 + `--selftest` 19/19、`tsc` 0 错、`node --test` 16/16、`verify:d041` 36/36）+ `npm run build` + `design doctor --strict`（0 错 0 警）+ `verify-modern-web --changed-only`（0 发现）+ `verify-novice-readiness`（5 组件全 100/100/100、0 P0/0 P1）。
- **阻碍与下一步**：本机高负载下 unoptimized debug `perf_100x_budget` 存在宿主机抖动，release 稳定 PASS（`bootstrap=4.76ms`）；本任务仅本地 `[checkpoint]` 提交未推送，待 Wave 2 汇合验收。

## 2026-12-30 · Wave 1 · P0-1 WeSlack 微信销售回复大脑核心升级（`[checkpoint]` 本地已提交待集成）

- **做了什么**：① 新增 `crates/weslack-core/src/sales_audit.rs` 并接入 `ops_engine.rs`/`agent_acp.rs`/`rpc.rs`，实现会话内 `#1..#N` 连续消息编号、`QuoteCollapsed`/`ImageEncrypted` 等不可见反幻觉透传与 Prompt 硬指令、150 条长窗口 6 维履约欠账扫描（含「本月/尽快」模糊交期纠偏）及确定性软硬承诺词风控审计（`audit_reply_commitments`，纯共情自动标注无承诺）；② 修复 `memory.rs` 金额提取漏检与单次 `find` 限制，支持 `2w`/`4w`/`20万`/`5k`/`1.5万`/`¥`/`$` 全量提取归一化，并上线跨消息报价矛盾检测（`#21` vs `#22`）；③ 在 `models.rs`/`rpc.rs` 扩展向后兼容 `DualStrategyReplyBundle`（保留原 `suggested_reply`、双正交策略卡、外贸「中文意思」、元决策推荐顺序，注册 `generate_dual_strategy_replies`/`session_sales_audit` 且保持 `followup_draft_generate` 向后兼容）；④ 前端新增纯令牌组件 `src/features/DualStrategyReplyDeck.tsx` 并挂载到 `DecisionReplyEditor`/`DailyPulseDeck`（`App.tsx` 行数不变 `1092<=1200`，仅剪贴板+唤微信零自动发信）。
- **验证结果**：`sales_copilot_gap_closure` 5/5 + 全仓 Rust 159/159 PASS（`--release perf_100x_budget` PASS、`src-tauri` `cargo check` 0 错 0 警）；`npm test`（`lint-invariants` 0/19 + `--selftest` 19/19、`tsc` 0 错、`node --test` 16/16、`verify:d041` 36/36）+ `npm run build` + `design doctor --strict`（0 错 0 警）+ `verify-modern-web --changed-only`（0 发现）+ `verify-novice-readiness`（`DualStrategyReplyDeck`/`DailyPulseDeck`/`DecisionReplyEditor` 全绿，三画像 100/100/100、0 P0）。
- **阻碍与下一步**：本机高并发下 unoptimized debug `perf_100x_budget` 存在宿主机负载抖动，release 预算实测稳定 PASS；本任务仅本地 `[checkpoint]` 提交未推送，待 Wave 1 汇合验收。

## 2026-12-29 · WeSlack 真 Personal Agent 范式重建 + 旗舰陶瓷桌面 UI + 官网与首发套件

- **真 Personal Agent 内核（OpenClaw / Letta / Hermes / Pulse 范式）**：新增 `living_brain.rs` 与 `personal_agent_loop.rs`，落地 5 份本地 `0600` 活体 Markdown 大脑（`SOUL/USER/MEMORY/RULES/ROUTINES.md`，`SOUL.md` 硬不可写、`brain_revisions` 版本账本与 1 键撤销）、条件守望者与静默心跳（`agent_watchers` + `HEARTBEAT_OK`）、闲时睡眠反思算力（`run_sleep_time_compute` 14 天口语承诺回填 + 双时态 `kg_edges` 软淘汰 + 4KB 预算内保留 `[你亲口说]` 提纯 `MEMORY.md`）、统一单输入三路由（`nl_config` / `grounded_qa` / `deep_delegate`）与本地 `SKILL.md` 技能配方固化；升级 `local_runtime.rs` 能力模型排序（`>=4B` 优于 `0.8B`）、主理人门禁 MCP 自管理写入工具（默认 19 只读，仅主分身会话 `WESLACK_MCP_OWNER_SESSION=1` 解锁 6 写工具且严守 `SOUL.md`/`FamilyInner` 硬锁）、有限每日精选 Pulse（`build_daily_pulse <= 5` 卡，分离 `company_pending_count` 并保底 `FamilyInner`）、`filehelper` 随身自然语言自配置与平静 macOS Dock/托盘角标，完整注册全部 9 个锁定 RPC。
- **旗舰桌面 UI 与 60 秒 Day-1 Magic**：收敛为平静 3-Tab 外壳（`今日分身 ⌘1` / `分身大脑 ⌘2` / `微信档案 ⌘3`），新增 `DailyPulseDeck`（`<=5` 张高杠杆卡 + 1 键展开 `DecisionReplyEditor`）、`BrainDiffCard`（内联自然语言改大脑回执 + 1 键 `[撤销这次改动]`）、`LivingBrainView`（4 分区大白话透明大脑检查器与守望者管理）及 60 秒零配置 `OnboardingOverlay`；升级 `design/tokens.css`（259 tokens，哑光陶瓷铝 × 悬浮瓷白 × 手术级翡翠绿 × 实体斜角投影，零渐变/零裸色/零裸单位）与 `src/styles/app.css`，Sidecar `440px` 输入栏压至 `57px`。
- **旗舰官网与创始人首发套件**：按同一套 Dieter Rams × 陶瓷铝 Token 重构 `scripts/build-landing-site.mjs`（`docs/site/public/`：浮窗磨砂胶囊导航、拉丝铝 3 场景交互剧场、4×2 微缩能力网格、买方对比表、`plans.json` 同源 4 档方案、深翡翠绿签名页脚），过 6 项门禁（`landing-page-gate` / `verify-geo-stack --strict` / `verify-modern-web` / `verify-novice-readiness 100/100/100`）；新增多平台即发套件 [`docs/launch/weslack-launch-social-kit.md`](file:///Users/clarkfan/WeSlack/docs/launch/weslack-launch-social-kit.md)（X 双语 / 即刻 / 小红书 / 公众号 / Product Hunt / Show HN / 3 条 15 秒录屏分镜）。
- **全门禁验证**：`cargo test --workspace --offline` **154/154 PASS** + `--release perf_100x_budget` **6/6 PASS**（`bootstrap=4.61ms`）+ `cargo check --manifest-path src-tauri/Cargo.toml --offline` 0 错 0 警；`npm test`（`lint-invariants` 0 违例 / `--selftest` 19/19、`tsc` 0 错、`node --test` 16/16、`verify:d041` 36/36、`evals --regression-test` exit 1）、`npm run build`、`design doctor --strict`（0 错 0 警）、`verify-modern-web`（0 发现）、`verify-novice-readiness`（0 P0，全部页面/特性 100/100/100）及实机 `ego-browser` 双视口 QA 全绿。
- **生产库安全备份、重签安装与实库验收**：停机原子备份 `.weslack-data/weslack.db.bak-20261229-pre-pa-v3`（61M, `0600`）后，完成 `/Applications/WeSlack.app`（v0.3.1, arm64, `WeSlack Local Signer`）重签安装（`codesign --verify --deep --strict` PASS）并重启常驻（PID `43212`，RSS `143.7 MB`，`resident_active`）；启动自动完成 `pa_hygiene_v3` + 活体大脑引导（`.weslack-data/brain/{SOUL,USER,MEMORY,RULES,ROUTINES}.md` `0600`）+ 首次睡眠反思与静默心跳（`HEARTBEAT_OK`）：实库 `manual-reminders` `307→1`、总待处理 `524→110`（P0 `351→48`）、双向承诺 `0 active/1 total → 2 active/6 total`、`get_daily_pulse` `5<=5` 卡（0 公司卡、`1` 家人卡、`5/5` 独立拟复、`company_pending_count=41/41`、过滤噪声 `2,901`），macOS Dock 角标由 `99` 降至 `5`。
- **官网上线（`https://weslack.paibaowork.com` 410 排障、部署与实网验收）**：根因定位为 `2026-12-25T11:37Z` 机会成本审计 `01-legal-bombs-shutdown.sh` 向 `weslack-paibaowork` Worker 部署了 Version #5（`d570496c-445e-4c27-9f8c-01bf61f61653`，HTTP 410 `PUBLIC_PAGE_UNPUBLISHED` 占位桩，未动 DNS/Custom Domain）。已重建并通过 `landing-page-gate`，经 Vault 注入 `CLOUDFLARE_API_TOKEN_PAIBAOWORK` 重部署 `weslack-paibaowork`（Deployment `21d76201-2a89-4f10-a191-c4fd815a307b` / Version `8900eb57-f4b0-4f7a-bde5-a554097a1ca4`，100% 流量，零触碰 `paibaowork.com` 裸域灰云 `114.55.210.32` 与 `www`）；实网验证 `/`（200 新旗舰 HTML）、`/api/health`（200 `v0.3.1`）、`/download/macos`（302→GitHub `WeSlack-0.3.1-macos-universal.dmg` 实测 200 `21,492,903 B`）、`paibaowork.com` & `www.paibaowork.com`（双 200 且 DNS 未动）及实机 `ego-browser`（`1440×900` & `390×844` 零报错/零破图/零溢出/3 场景 Tab + 深色切换通过）。秒级回滚锚：`wrangler rollback d570496c-445e-4c27-9f8c-01bf61f61653`（回 410 桩）或 `d0038a65-4b81-4a7e-9f5e-a86eb4147006`（回 12-23 旧版）。
- **v0.4.0 发版打包与 Universal macOS DMG 制品核验（Stage 1 待独立复核）**：统一升版 `0.4.0` / `v0.4.0`（`package.json`、`package-lock.json`、`Cargo.toml`、`Cargo.lock`、`src-tauri/Cargo.toml`、`src-tauri/Cargo.lock`、`docs/site/worker.mjs`、`README.md`、`gemini-extension.json`、`server.json` 及重建 `dist/` 与 `docs/site/public/`）；仅构建制品（严格未执行 `--install`，本机零启动 WeSlack 客户端）。制品 `src-tauri/target/release/bundle/macos/WeSlack-0.4.0-macos-universal.dmg`（`23,769,383` B / 22.7 MiB，SHA-256 `650718cca214b001aa4124591d7d14c95d637844ebc96f196ae50262ab75cf15`）已通过 `lipo -archs`（`x86_64 arm64`）、`codesign --verify --deep --strict`（`WeSlack Local Signer`）、`hdiutil verify`（VALID）与只读挂载核验（`CFBundleShortVersionString = 0.4.0`、`Applications -> /Applications`，已安全卸载）；回滚锚 `v0.3.1`（Worker Version `8900eb57-f4b0-4f7a-bde5-a554097a1ca4`）。
- **下一步**：提交合并至 `main` 后移交 `@release-verifier` 独立复核（Stage 1），绿灯后执行推送 `main`/`v0.4.0`、发布 GitHub Release `v0.4.0` 并重部署 `weslack.paibaowork.com` Worker。

## 2026-12-29 · WeSlack 100x Personal Agent 全链路跃迁（历史阶段）

- **大脑与记忆进化**：修复 `intel_graph`/`intel_reasoner` 承诺列名与 `Persona` 键名回归；上线双向承诺（我答应的 / 别人答应我的）自动提取与 14 天履约消单、拒绝/编辑闭环自学习降噪与否定句防护、`memory_facts` 溯源与替代（supersede）、早晚节律简报，以及 `sanitize` 洪泛清零与已回微信事项自动收口。
- **本地优先 AI、多模态感知与自治执行**：统一 3 层本地优先 AI 路由（`call_tiered_json`）打通 MLX-Serve / llama.cpp 零外泄本地推理；封堵 `local-magpie` / `LocalAgent` 脱敏披露与 `get_contacts` `FamilyInner` 越权、`untrusted-context/v1` 注入等全部隐私/安全缺口；OCR/ASR 引入 `media_perception_attempts` 指数退避防饿死、纯图哨兵与 `[文件]` 附件安全索引；只读 MCP 工具由 10 扩至 19；ACP 新增中文 2/3-gram 技能匹配、Chief-of-Staff 路由与已回微信任务自动消单；打通双向 `filehelper` 移动中枢、IM Webhook 格式化、macOS 原生可交互通知（`复制建议回复`/`30分钟后`/`已办妥`）与菜单栏待办角标。
- **5 秒驾驶舱与 D-044 9–90 岁小白体验**：440px 贴边决策置顶 + 112px 紧凑底部输入条、1180px 无重复工作台、双向承诺雷达（`CommitmentsRadarPanel`）、卡片原地微调 + 人话依据重拟（`DecisionReplyEditor`）+ 1 键 360° 档案（`MemorySheet360Dialog`）、毫秒级带原话引用 `chief_investigate`（`EvidenceAnswerCard`）+ 停止生成 + 原生语音真播放；设置页「常用/高级」分层（`SettingsDialog`/`SettingsAdvancedPanel`）与 `plans.json` 0 P0，新增一键本机安全备份 / 分身轨迹 / AI 预算守护（`TrustAndUsageSection`）。
- **验证与安装**：`cargo test --workspace --offline` 144/144 + `--release perf_100x_budget` 6/6（`bootstrap=11.00ms`）+ `cargo check --manifest-path src-tauri/Cargo.toml --offline` 0 错 0 警；`npm test`（`lint-invariants` 0 违例/自测 19/19、`tsc` 0 错、`node --test` 16/16、`verify:d041` 36/36、`evals --regression-test` exit 1）、`npm run build`、`design doctor --strict`（0 错 0 警）、`verify-modern-web`（0 发现）、`verify-novice-readiness` 全量 `src/` 0 P0 全绿；31,705 条实库一次性副本 Before→After：待处理 `504→227`（-55.1%）、P0 `385→158`（-58.7%）、手工提醒 `315→106`（-66.0%）、日报 `14→1`（-92.9%）、本人已回未闭环 `30→7`（-76.7%）、陈旧任务 `391→139`（-64.7%）、已完成 `9→273`（30.3x）、`kg_nodes/edges` `0/0→2,238/1,746`、`memory_facts` `0→248`、`memory_profiles` `671→853`、热态 `bootstrap` 中位 `45.62ms` / p95 `52.55ms`；`ego-browser` Round 2 双视口（`1180×860` Studio & `440×860` Sidecar）0 错误/0 溢出 PASS；`/Applications/WeSlack.app`（v0.3.1, arm64, `WeSlack Local Signer`）已重签安装并通过 `codesign --verify --deep --strict` 校验、重启常驻（PID `88390`）；改动暂未提交，真实生产库 `.weslack-data/weslack.db` 未手动改动，待主理人审阅。

## 2026-12-28 · 新增 MLX-Serve 本机回环预设（`feat/mlx-serve-preset`）

- **做了什么**：`crates/weslack-core/src/provider_config.rs` 的 `list_provider_presets()` 在 local 槽位新增 `local-mlx-serve` 预设（`http://127.0.0.1:11234/v1`，默认模型 `mlx-community/Qwen3.5-0.8B-MLX-4bit`，推荐 `mlx-community/gemma-4-e4b-it-4bit`），与既有 LM Studio / llama.cpp / Magpie 预设一致走 OpenAI 兼容回环；`src/i18n/helpContent.ts` 中英帮助同步补充 MLX-Serve。
- **验证**：`cargo test -p weslack-core --test china_ecosystem_2026 china_provider_presets_safe_and_local_openai_loopback_works` PASS；`cargo test --workspace` 全绿（`perf_100x_budget` 首轮因本机 MLX-Serve 3D 生成占满负载抖动，空闲单测复跑 PASS 2.47s）；`npm test`（lint-invariants + tsc + node --test + verify:d041 36/36）PASS；`npm run build` PASS；`cargo check --manifest-path src-tauri/Cargo.toml` PASS；`.design-workflow/bin/design doctor --strict` 0 错误 0 警告。
- **阻碍与下一步**：改动在 `feat/mlx-serve-preset` 分支未合并/未打包；实际推理需先启动 `mlx-serve serve` 并拉取所配模型（本次实测中 `mlx-serve pull qwen3.5:0.8b` 首次下载文件截断致模型加载失败，重拉后再验证）。

## 2026-12-25 · WeSlack 百倍性能大提速（实库热态 `bootstrap` 77.8x / 检索 35–39x）与 `/Applications/WeSlack.app` 重装

- **后端与宿主**：`src-tauri/src/lib.rs` 将 `weslack_rpc`/`sync_sidecar_bounds` 异步化（`spawn_blocking`）且 `tray_patrol` 移出主线程；`storage.rs`/`rpc.rs` 上线 PRAGMA 调优、inode 校验单次建表与有界 `HybridStore` 连接池、12 个复合索引、`sessions.message_count` 缓存触发器、`hybrid_search` 进程级向量矩阵缓存与批量 `IN` 水合、批量化 `list_virtual_channels`/`get_messages_by_ids`/`enrich_memory_profiles_batch`/`compute_unified_counters`、外部慢探测纯 Rust 化 + 30–60s TTL 缓存；`daemon.rs` 复用 `local_sessions` 且仅状态变化时推送；固化 D-043 门禁 `crates/weslack-core/tests/perf_100x_budget.rs`。
- **前端**：`useWeSlackState.ts`/`bridge.ts` 增加 in-flight 去重合并、标量轮询依赖、`document.hidden` 静默、按需刷新频道与单次 `keydown` 监听；`App.tsx`/`features/*.tsx`/`Primitives.tsx` 全量 `React.memo`、关闭态 `<dialog>` 懒挂载、`useDeferredValue`、`content-visibility: auto`、大列表默认 60 项上限（含 `SortableChannelList` 522→≤60）及移除全屏 `backdrop-filter`。
- **实测与门禁**：`rpc-stdio` 实库（29,638 消息/54.98 MB）`bootstrap` `1559.22→20.05ms`（**77.8x**）、`hybrid_search` `39.76–51.66→1.12–1.33ms`（**35.2–38.8x**）、`unified_counters` `14.84→0.74ms`（**20.1x**）、`list_proactive_feed` `12.33→2.18ms`（**5.7x**）、`list_channels` `21.25→7.07ms`（**3.0x**）；`cargo test --workspace --offline` 129/129、`cargo check` EXIT 0、`npm test` 16/16 + `verify:d041` 36/36、`npm run build`、`design doctor --strict`、`verify-modern-web`、Retina CDP/UI 实测（0 错误、0 溢出、Tab 33–41ms）全绿。
- **部署与下一步**：`WeSlack.app`（v0.3.1, arm64, `WeSlack Local Signer`）已重签安装并重启常驻（PID `37592`）；改动暂未提交，待主理人审阅；后续可选懒挂载脉络账本关闭态 `<details class="overflow-menu">` 与收窄 `云端待拍板` 徽标换行。

## 2026-12-24 · ZapFlow 100x Maxing Pick 全量合入（安全加固 / 运营智能 / 360° 交互，独立复核 `VERDICT: PASS`）

- **安全与韧性**：新增 `net_guard.rs` 统一封堵 SSRF/重绑定/302 跨域泄露并收口全仓 `ureq::AgentBuilder`；`provider_config.rs` 换源强丢或拒收旧密钥；`untrusted_context.rs` 封闭全角 `＜＜＜` 逃逸并接入 `leaks_internal_prompt`；`memory.rs` 联系人同名与 1:1/群聊单调隔离；媒体魔数/25 MiB/防软链/`ffmpeg -protocol_whitelist file` 与 `wechat_xml.rs` 线性解析/DTD/防双解；竞态安全的 `write_secure_file_atomic` 与 `VACUUM INTO` 原子快照（并修 `china_ecosystem_2026` PNG 魔数夹具与 `memory.rs`/`intel_reasoner.rs` 测试独立临时目录）。
- **运营与智能**：新增 `ops_engine.rs`、`intel_graph.rs`、`intel_reasoner.rs`、`session_focus.rs`、`ai_metering.rs` 并扩展 `temporal.rs`（长期约定 `commitments`、本人接管自动暂停与派单前原子复核、SHA-256 哈希链 `audit_events` + `entity_links`、时区日程空闲/冲突、`unified_counters`、人话拟复 + 严格只读 `followup_draft_generate`、离席手机告警限流）；注册 21 项 RPC（`bootstrap` 嵌入 `unified_counters`）及 4 个默认锁死 `include_family = false` 的只读 MCP 工具。
- **交互与测试**：新增 `clipboard.ts`、`composerDrafts.ts`、`liveSync.ts`、`dossierExport.ts`、`VoiceClipPlayer.tsx`、`MemorySheet360Dialog.tsx`（`toSorted` 满足 modern-web）、`.chief-focus-strip` 及 `tests/zapflow-100x-pick.test.mjs` / `crates/weslack-core/tests/zapflow_100x_pick.rs`。
- **验证与下一步**：`cargo check --manifest-path src-tauri/Cargo.toml --locked` EXIT 0、`cargo build --release -p weslack-cli --offline` PASS、`npm test` 16/16 + `verify:d041` 36/36 + `npm run build` + `design doctor --strict`（0 错 0 警）+ `verify-modern-web --changed-only`（0 阻塞 0 告警）+ `ego-browser` 5 视口 QA 全绿；Rust 127/128 PASS（唯一未过项为既有未触及的 `macos_local_and_pod` Dec-13 宿主机 `weslack-ocr-macos` 中文渲染观测）；改动暂未提交，待主理人审阅后决定提交与打包。

## 2026-12-23 · D-041 八维工程标准落地与三模型裁判团 R3 通关（9.6/9.6/9.7 PASS，仅本地提交待审批）

- **做了什么**：① 新增 `crates/weslack-core/tests/pbt_and_dst.rs`（6,000 轮 Rust PBT + 500 种子真实 SQLite `HybridStore` 复盘 DST + 36/36 黄金评测 Rust 真核对）与 `evals/{golden_cases.json,baseline.json,run-evals.mjs}`（由 `run-evals.mjs` 权威调用 `cargo test` 执行真实 Rust 核心评测，`--regression-test` exit 1，并挂入 `npm test`）；② 升级 `scripts/build-landing-site.mjs` 与 `docs/site/public/{llms.txt,robots.txt}`（22 条精编 HTTPS 链接、`7,868 B`、`proseRatio=0.686`、放行 `OAI-SearchBot`/`PerplexityBot`/`ClaudeBot`/`Claude-SearchBot`，过 `verify-geo-stack.mjs --strict`）；③ 新增 `docs/AGENTS-ABLATION-AUDIT.md` 并同步官方 TLA+ `WeSlackCloudReconcile`（`SM-17`，96 可达态）。
- **验证与下一步**：`cargo test --workspace --offline` 100/100 PASS、`npm test`（含 `lint-invariants` 19/19 + `tsc` + 11/11 E2E + `verify:d041` 36/36）PASS、`.design-workflow/bin/design doctor --strict` 0 错、`verify-engineering-standard.py` 0 违例；仅本地提交，待老板签字决定推送与发版。

## 2026-12-17 · D-033 零信任外部消息信封（`untrusted-context/v1`）与 `filehelper` 故障意图精准分流

- **改动**：①清理 `CLAUDE.md` 中 2.9KB EGC 重复回注块，恢复 227B `@AGENTS.md` 薄桥接；②新增 `crates/weslack-core/src/untrusted_context.rs`（Rust 同构 `untrusted-context/v1`：剥离 `<<<`/`>>>` 分隔符与大小写无关 `END_UNTRUSTED_CONTEXT`/`UNTRUSTED_CONTEXT`/`untrusted_data` 标记、阻断 `source=system` 伪造、携带 `audience_scope` 与全文 SHA-256 前 16 位）并接入 `agent_acp.rs` 微信上下文拼装；③升级 `personal_brain.rs`（`is_filehelper_cancel_or_ack_only` 拦截长短终止口令/纯寒暄/裸密钥粘贴，`classify_filehelper_company_intent` 将技术探针/线上报错精准路由至 `(software, incident_triage)`、GEO HTML 路由至 `(content_geo, content_geo_upgrade)`，日常业务/狗粮简报保持 `(plg_growth, dogfood_growth_draft)` 零误伤）。
- **验证**：新增 `crates/weslack-core/tests/d033_zero_trust_and_routing.rs`；`cargo test --workspace --offline` 全绿、`npm test`（`lint-invariants` 0 违规 + 11/11 E2E）PASS、`.design-workflow/bin/design doctor --strict` 0 error/0 warning、`cargo build --release -p weslack-cli --offline` 重建通过；跨家族零上下文盲审（`claude-sonnet-4-5`）**`VERDICT: PASS`**。
- **下一步**：观察 `filehelper` 随身故障口令与 `ai-native-core` `TaskKind.INCIDENT_TRIAGE` 联动运行回执。

## 2026-12-17 · D-032 决策账本消费复核修复（agy 独立 Critic 缺陷修复，专项 21/21）

- **修复 4 项**：①`storage.rs` `open_proactive_counts` / `archive_stale_proactive_items` 与 `personal_brain.rs` `sanitize_personal_agent_database` 增加 `decision-ledger:` 豁免，避免 7 天归档/3 天净化把待批账本卡误置 Dismissed；②`sync_decision_ledger` 增加 `busy_timeout(2s)`、SQL 过滤 `expires_at_ts >= now`，对账时把过期/账本已不存在的 pending 卡置 `AutoResolved`；③`decide_ledger_decision` 解析 409 响应体：同向已决幂等返回，反向冲突/过期/TTL 过期返回显式 Err（不再假报已标记办妥）；④卡片文案去除 `k=v` 机器串（FM-079），风险等级中文化并按等级映射 P0/P1，不再一律 P0Urgent。
- **补充**：`sync_decision_ledger` 的终态 status map 查询失败（SQLITE_BUSY 等）时跳过本轮 AutoResolved，避免把 pending 卡误当缺失消解。
- **验证**：`cargo test --offline -p weslack-core --test chief_of_staff_personal_agent` 21/21、`cargo test --workspace --offline` 91/91、`npm test` 11/11、factory-guard 审计 PASS；新增测试覆盖过期 pending 不成卡、中文风险摘要、无 k=v 机器串；release CLI + Universal `/Applications/WeSlack.app` 已重建安装并重启。

## 2026-12-17 · D-032 决策账本接入 WeSlack 统一待拍板（专项 21/21，全仓 91/91）

- **改动**：`personal_brain.rs` 新增 `sync_decision_ledger`（只读 `~/.agents/company/runtime/local-daemon/decision_ledger.db` pending 且 `source<>'local_factory'` 决策 → `decision-ledger:<decision_id>` 卡；账本终态后本地卡 AutoResolved；local_factory 不重复，已由 `company-run:` 覆盖）与 `decide_ledger_decision`（RPC done/dismiss 先 POST 本地 daemon `/v1/decisions/<id>/decide`，404/409 幂等消单，缺 token 显式报错）；`daemon.rs` tick 1.12 接入；前端决策流/收件箱/撤销抑制/实时提醒豁免 `decision-ledger:` 前缀。
- **验证**：`cargo test --workspace --offline` 91/91、`npm test` 11/11（tsc 0 error）、`factory-guard` 审计 PASS；release CLI + Universal `/Applications/WeSlack.app` 已重建安装并重启，二进制含 `decision-ledger:` 符号；实机无 pending 决策账本卡。

## 2026-12-16 · D-031 P2 云端回程复核修复（agy 首轮 FAIL → 5 项全修，专项 19/19，全仓 89/89）

- **修复 5 项复核缺陷**：① `reconcile_cloud_pending_items` 增加 `snapshot_ts` 与 `complete` 参数：本地 Done/Dismissed 晚于快照 synced_at 时不再被旧快照复活；只有云端 `complete=true` 才允许缺席即 AutoResolved（桥/云单壳异常或截断时不误消解）。② `cloud_runtime_base_url` 改用 `security::is_loopback_url` + 仅允许 `runtime.pulseagent.io`/workers.dev 官方 HTTPS（拒 `127.0.0.1.evil.com`、userinfo/query/fragment）；`decide_cloud_approval` 严格校验 tenant/thread/approval 字符集与 `<tenant>:` 前缀。③ 云端裁决请求携带 `approval_id`，409 `approval_mismatch` 视为本卡过期可消单。④ 云端单壳 `listThreads` 异常/≥20 截断如实记入 `cloud_approvals_complete=false`/`cloud_approval_errors`。
- **验证**：专项 19/19 + invariants 7/7、全仓 89/89、`npm test` 11/11、`factory-guard` 审计 PASS（基线 `b63630e`）；agy 缺陷 1 复现脚本复跑结果 `done → done`（不再复活）；release CLI + Universal `/Applications/WeSlack.app` 已重建安装并重启；当前云快照 `complete=true, items=0`。

## 2026-12-16 · OpenWaka Cherry-Pick：4 域记忆隔离、Audience-Change 重置与中文云端审批卡

- **4 域记忆隔离与跨群防泄密**：在 `crates/weslack-core/src/memory.rs` 新增 `MemoryAudienceScope`（`FamilyPrivate` / `PersonalOneToOne` / `ChannelOrGroup` / `WorkspaceShared`）与 `classify_profile_audience_scope`；`recall_memories_for_agent` 在目标会话为群聊（`is_group == true`）时自动排除纯 1v1 私人记忆（`PersonalOneToOne`），同时延续 `FamilyPrivate` 硬锁；新增 `compute_task_audience_fingerprint` 与 `reconcile_task_notes_for_audience` 实现任务受众切换时自动清空旧笔记并递增 `reset_count`。
- **云端审批卡中文业务摘要**：升级 `crates/weslack-core/src/personal_brain.rs` `cloud_approval_to_proactive_item`，将云端审批卡 `summary` 与 `next_action` 渲染为可读中文业务上下文（含操作范围、主域名/实体与待批摘要，零 `k=v` 机器串堆砌），100% 保留 `dedup_key`、`item_id`、`session_id`、`title` 与 `priority` 契约。
- **门禁验证**：新增 `crates/weslack-core/tests/openwaka_memory_isolation.rs`（3 项集成测试）；`cargo test --workspace --offline`、`cargo check --manifest-path src-tauri/Cargo.toml`、`cargo build --release -p weslack-cli`、`npm test`（`lint-invariants` 0/19 + 11/11 E2E）、`npm run build`、`.design-workflow/bin/design doctor --strict` 全部 PASS。

## 2026-12-16 · D-031 P2 云端 Needs You 回程（云端待批单进分身统一待拍板，专项 18/18，全仓 85/85）

- **云端**：`ops/paibao-cloud-runtime`（monorepo `a7e5c94f1`）bridge sync 响应新增 `cloud_approvals`（双域狗粮 `awaiting_approval` 线程投影 + per-shell 计数）与 `POST /v1/company/telegram-bridge/cloud-approval`（bridge 共享密钥、仅狗粮租户、线程归属校验、DO `resumeApproval`）；已部署 Version `2539dd88-42e6-434e-97c6-d755b00f67f0`（回滚锚 `91cec035…`），`npm test` 25/25。
- **本机桥**：`ai-native-core/scripts/telegram-local-bridge.py` 每次 15s sync 原子写 `~/.agents/company/runtime/cloud-approvals.json`（0600，含 `synced_at`），launchd `com.paibao.telegram-bridge` 已重启；实机快照已生成（当前双域云端待批 0 条）。
- **WeSlack**：`sync_cloud_pending_approvals` 读快照（>180s 过期不动作）对账为 `cloud-approval:<tenant>|<thread>|<approval>` 卡；`act_proactive_item` 办妥/忽略经 `decide_cloud_approval` POST 云端（ureq HTTPS），404→`already_gone:thread_not_found` 可消单；前端云端卡不折叠、rank 97、隐藏虚拟会话操作、无假撤销；存储陈旧归档/顶栏计数豁免 `cloud-approval:%`。
- **真机烟雾**：暂停 bridge → 写幽灵线程合成快照 → WeSlack tick 成卡 `pi-cloud-27d39b220e6f3b02` → RPC done → 云端 404 `already_gone` → 本地消单；恢复 bridge 后快照刷新为真实 0 条。未改云端业务状态（错误密钥 401、非狗粮租户 403、幽灵线程 404 均已实测）。
- **门禁**：专项 18/18 + invariants 7/7、全仓 85/85、`npm test` 11/11、`factory-guard` 审计 PASS（基线 `426c66b`）；已重建 release CLI + Universal `/Applications/WeSlack.app`（v0.3.1）并重启。下一步：真实云端 journey 进入 `awaiting_approval` 时验收自动成卡与真实批准闭环。

## 2026-12-16 · WeSlack v0.3.1 原生 macOS 通知 + 首屏「微信实时提醒」专栏与 Universal DMG 发布

- **根治「脚本编辑器」通知弹窗**：彻底移除 `crates/weslack-core/src/daemon.rs` 的 `osascript display notification` 调用；在 `src-tauri/src/macos_notify.m/.rs` 接入 macOS 原生 `UNUserNotificationCenter`（ARC 内存安全、未打包守护、前台横幅展示、Dock 徽标计数与点击通知直达唤窗并触发 `weslack://focus-proactive`），由 `WeSlack.app` 自身图标发出原生系统通知。
- **WeSlack 内首屏「微信实时提醒」与公平排序**：新增 `src/features/WeChatRemindersStrip.tsx` 置顶挂载于主分身右栏（排除 `company-run:` 公司待批卡，专注展现真实微信提醒），`rpc.rs` `list_proactive_feed` 同步返回 `agent_tasks` 且 `storage.rs` 优先按 `notified_at_ts` 排序，`decisionStream.ts` 为历史任务增加时间衰减并提权刚触发微信提醒与家人事项，`useWeSlackState.ts` 实时同步 `agentTasks`/`todayEvents` 与通知 toast。
- **广播噪声过滤与实库净化**：扩展 `personal_brain.rs` `COMMUNITY_TITLE_HINTS`（会员/招聘/求职/加薪/兼职/爱好者等），实库备份 `.weslack-data/weslack.db.bak-20261216-evening` 后净化，彻底清零会员/招聘/爱好者群虚假时间提醒（`noisy_remaining: 0`）并完整保留真实微信提醒。
- **全门禁与制品核验**：Rust 82/82、Node 11/11、`lint-invariants` 0/19、`design doctor --strict`、`verify-modern-web`、`ego-browser` 5 视口 + `--break-ui` 全绿；制品 `WeSlack-0.3.1-macos-universal.dmg`（20 MB，SHA-256 `15c9a1a831db310a2ba763328838c6e92fece8ea386058047334736053337e1b`）通过 `lipo`（`x86_64 arm64`）、`codesign --verify --deep --strict`、`hdiutil verify` 与只读挂载校验并已安装运行 `/Applications/WeSlack.app`。回滚锚点：`v0.3.0`（`gh release edit v0.3.0 --latest --repo muyanaicode/WeSlack` + 回退 `docs/site/worker.mjs` 重部署）。

## 2026-12-16 · D-031 个人层↔AI Native 公司驱动桥（真实端到端跑通 + agy 四轮独立复核 PASS，专项 15/15，全仓 82/82）

- **上行桥**：微信 filehelper 指令原子写入公司既有 `auto-queue/ws-filehelper-<msg_id>.json`（与 Telegram `tg-lcmd_*` 同契约），由 `company_daemon` 消费为 `work_items` 并派发本机工厂 `run`，写成功才 fire-and-forget 触发一轮 tick；**下行桥**：工厂 `awaiting_human` 运行对账为分身 `proactive_items`（`dedup_key=company-run:<run_id>`），分身点「办妥/忽略」即回写 `POST /v1/runs/<id>/approval`（`actor=weslack:boss`），卡片只是视图、真源在工厂。
- **真实端到端**：注入 `e2e-fh-20261216-1` → `ws-filehelper-e2e-fh-20261216-1.json` → `work_items#30384` → `run_8713ae3315da4384a7f76b44da3456e9`（两次验收失败转 `awaiting_human`）→ 分身卡 `company-run:run_8713…` → 点办妥 → 工厂 `approval_decision={actor: weslack:boss, decision: approve}` → `rolled_back` 回执 + 工单 `needs_human/ROLLED_BACK`；全程无手改数据库。
- **修复三处**：测试必须隔离 `WESLACK_COMPANY_AUTO_QUEUE_DIR`（曾把 vault 测试消息写进真队列，已清理）；tick 解释器改用 launchd 同款 `python3.11`（`/opt/homebrew/bin/python3` 缺 numpy）；新增 `prune_ingested_filehelper_queue` 把已消费 `ws-filehelper-*.json` 归档 `processed/`，防挤占 daemon 按文件名取前 20 的名额。
- **个人真源（P1）**：`~/.agents/personal/` 人/事/承诺三册 + `INDEX.md`；新增 `~/.agents/scripts/personal-brain-sync.py` 幂等导出（53 people + 1 pinned matter，565 普通群聊 matter 留在运行时），`## 人工备注` 段经实测永不被覆盖。
- **agy 独立复核（4 轮，只读）修正**：①测试全面隔离公司 env（5 变量 guard）；②filehelper 入队加意图前缀门控 + 脱敏 + `0600` 原子写，`CompanyEnqueueOutcome` 仅 `Queued` 才 spawn tick，并查 `work_items` 防 processed 淘汰重放；③`processed/` 200 上限、手动轮询早退也归档；④`decide_company_run` 先判 `status`，ureq 2.10 下显式处理 `Status(409)`/`404`（`already_terminal` / `already_gone`，不再僵尸卡）；⑤待批对账按逐卡 GET 核实白名单置 `AutoResolved`（>20 分批、单卡失败不连坐、含 `Snoozed`），`company-run:` 卡豁免 7 天陈旧归档与顶栏计数；⑥前端公司卡不按会话折叠、隐藏虚拟会话菜单项、过滤未到期 `snoozed`、rank 固定 97 不抢聚焦位；⑦`tests/chief-of-staff-agent.test.mjs` 注入隔离 env。第四轮 agy 复核 **PASS**（报告 `.agent-context/agy-bridge-review-report-r4.txt`）。
- **门禁**：专项 15/15 + invariants 7/7、全仓 82/82、`npm test` 11/11、`factory-guard` 审计 PASS（r1/r2 基线 `a04ce7c`，r3 基线 `8119048` 避开他人 v0.3.1 提交）；已重建 release CLI + Universal `/Applications/WeSlack.app`（v0.3.1）并重启运行。
- **下一步**：P2 云端 Needs You 回程（本机单点解除，Cloud Runtime 状态/待批同步进 WeSlack）；agy 独立复核结论见 `docs/HANDOFF` 追加行或 `.agent-context/agy-bridge-review-report.txt`。

## 2026-12-16 · WeSlack v0.3.0 Universal macOS DMG 正式发布与官网下载同步

- **版本统一与原生 DMG 打包**：将 `package.json`、`Cargo.toml`、`src-tauri/Cargo.toml` 统一升至 `0.3.0`，升级 `scripts/bundle-macos-app.mjs` 支持 `--universal`（同步编译 `aarch64` + `x86_64` 并防旧跨架构产物误合）与 `--dmg`（生成含 `/Applications` 软链的 UDZO DMG、`WeSlack Local Signer` 签名、`hdiutil verify` 与 SHA-256 校验），`scripts/build-landing-site.mjs` 改为直接从 `package.json` 动态读取版本号。
- **制品实测与门禁**：`npm test` 11/11、`lint-invariants` 0/19、`npm run build`、`lipo -archs`（`x86_64 arm64`）、`codesign --verify --deep --strict`、`hdiutil verify` 与只读挂载校验（`CFBundleShortVersionString = 0.3.0`、`Applications -> /Applications`）全部通过；制品 `WeSlack-0.3.0-macos-universal.dmg`（20 MB，SHA-256 `2c4ed57bff5091cff053864e1b813c9ded19a4541e5952e96dda000992527565`），本机 `/Applications/WeSlack.app` 已同步安装生效。
- **发布与回滚锚**：即将发布 GitHub Release `v0.3.0`（Latest）并经 Vault 注入部署 `weslack.paibaowork.com` Worker 使 `/download/macos` 302 指向 `WeSlack-0.3.0-macos-universal.dmg`；如需回滚至上一版，执行 `gh release edit v0.2.0 --latest --repo muyanaicode/WeSlack` 并回退 `docs/site/worker.mjs` 至 `v0.2.0` 后重部署 Worker 即可。
- **下一步**：持续在日常微信中实测主分身跨会话检索、近 48h 语音/截图静默感知与「文件传输助手」随身遥控闭环。

## 2026-12-16 · 真 Personal Agent（唯一主分身 · Chief of Staff）全链路重构与实库净化

- **自我身份对齐、语感学习与实库大扫除**：新增 `crates/weslack-core/src/personal_brain.rs` 并打通 `proactive.rs` / `memory.rs` / `channels.rs` / `storage.rs` / `rpc.rs`（新增 `sanitize_personal_agent` / `filehelper_poll` RPC）；自动识别主理人身份（`fendou121` / `沐言AI`）、从 30 条真实消息习得空格短句口吻（彻底废除“收到 XXX，已登记安排处理”客服套话）、修复 `storage.rs` 200 行截断与 `update_proactive_item_status` 主键直查；实库备份 `.weslack-data/weslack.db.bak-20261216` 后净化：`AFTER_PENDING` 由 503/276 降至 28 条真实事项、`AFTER_SELF_REPLY` 68→0、100% 保留 `pinned`/`manual_notes`、清退 53 个噪声虚拟频道。
- **后台静默听音识图、随身遥控与 ACP 根治**：`daemon.rs` 接入近 48h 离线语音转写 + Apple Vision 识图自动刷新待办卡、泛个人事务 Magpie 语义预办与微信「文件传输助手（`filehelper`）」只读遥控回传（`weslack-filehelper-remote/v1`，严守 `FamilyInner` 硬锁）；`agent_acp.rs` 根治 `fs/read_text_file` 误发内部通道死锁、`open_conn` `if let` 临时锁自死锁、`Inbound::Closed` 退出竞态，挂载 `weslack-cli mcp-stdio`、接入主分身跨微信召回与防半途假完成自动续推 1 次，同步修正 `~/.weslack/kimi-home/config.toml` 至 `auto/deepseek-v4-pro`。
- **主分身（Chief of Staff）主屏与全门禁**：新增 `src/features/ChiefOfStaffView.tsx` 与 `partitionFocusStream`（工作+生活同权、按会话归并、主屏聚焦 Top 7 + 折叠积压、一键净化与遥控巡检），顶栏展示「分身在线 · 今日待拍板 N」与「主分身 ⌘1 / 脉络账本 ⌘2 / 记忆账本 ⌘3」；新增 `crates/weslack-core/tests/chief_of_staff_personal_agent.rs`（5 项）与 `tests/chief-of-staff-agent.test.mjs`，全量 Rust 72/72、Node 11/11、`lint-invariants` 0 违规（19/19 自检）、`design doctor --strict`、`verify-modern-web`、`ego-browser` 5 视口 + `--break-ui` 0 破损全绿，已静默重签安装 `/Applications/WeSlack.app` 并拉起生效。
- **下一步**：可在主分身直接跨全微信提问或通过手机微信「文件传输助手」下发指令测试随身闭环；如需离席手机推送，在设置填入企微/飞书/钉钉或手机 Webhook 即可。

## 2026-12-13 · weslack.paibaowork.com 硅谷极简落地页上线与 GitHub 双向导流

- **静态产物与商业事实源同源构建**：新增 `scripts/build-landing-site.mjs`（接入 `npm run build:site`），直接消费 `src/catalog/plans.json` 与 `design/tokens.css` 生成 `docs/site/public/{index.html,styles.css,app.js,tokens.css,llms.txt,robots.txt,sitemap.xml,assets/*}`；按「痛点 → 特性 → 优势 → 价值与方案」重构买家叙事，内置 3 场景微信旁路演练交互卡与真实工作台实拍图，零硬编码价格/原色/渐变/Emoji。
- **Cloudflare Worker 边缘托管与 GitHub 双向闭环**：新增 `docs/site/worker.mjs` 与 `docs/site/wrangler.jsonc`（Worker `weslack-paibaowork`，独立 Custom Domain `weslack.paibaowork.com`，零触碰 `paibaowork.com` 根域/支付/nginx）；提供 `/api/health`、`/download/macos`（302 至 GitHub `v0.2.0` 安装包）、`/github` 导流与安全响应头；同步更新 `README.md` 顶栏官网与直下入口。
- **工厂门禁与独立盲评**：新增 `tests/landing-page-gate.test.mjs` 锁定 4 支柱、双向链接、`plans.json` 价格一致与 100% CSS Token 定义覆盖；`npm test` 10/10、`cargo test --workspace --offline`、`design doctor --strict`、`verify-modern-web`、`verify-buyer-value-copy`、`gate.py status-words` 全绿，独立盲评审查官二审 `PASS`（0 阻塞）。
- **下一步**：推送 `main`、发布 GitHub `v0.2.0` Release 并绑定仓库官网，经 `CLOUDFLARE_API_TOKEN_PAIBAOWORK` 部署 `weslack.paibaowork.com` 后完成公网 HTTPS、`ego-browser` 四视口与大陆节点可达性验收。

## 2026-12-13 · macOS 无云端本地智能体直推 + Apple Metal 离线运行时 + 微信窗口标题 Vision OCR 互锁与 ESP32-S3 Pod 演练沙盒

- **免云端免配密钥本机智能体直推（`local_agent`）**：扩展 `ProviderProtocol::LocalAgent` 与 `crates/weslack-core/src/local_runtime.rs`，将「群聊话题聚类（`cognitive.rs`）」与「粘贴深析（`deep_analysis.rs`）」打通至本机已安装 CLI 智能体（`claude`/`kimi`/`codex`/`gemini`/`opencode`/`agy`/`qwen`，支持 `auto` 自动探测），出站前强制执行 `redact_sensitive_for_llm` 脱敏并在顶栏诚实披露 `本机智能体 · <id>`，内置一键预设 `local-agent-auto`。
- **Apple Silicon 原生离线权重运行时（零 Ollama）**：在 `local_runtime.rs` 实现 `/opt/homebrew/bin/llama-server` 与 `~/.weslack/models/*.gguf` 探测、127.0.0.1 端口探活与严格回环绑定的启停管理（RPC：`local_runtime_status` / `local_runtime_control`），并在设置页展示本机 6 个已装智能体与 Metal 离线模型拉起命令。
- **macOS 微信窗口标题 Apple Vision OCR 防错群互锁 + ESP32-S3 软硬一体协议**：新增 `crates/weslack-core/src/hardware_pod.rs` 与可烧录固件 `scripts/esp32s3-pod/esp32s3_weslack_pod.ino`（TinyUSB 复合 USB HID + 三挡物理开关 + 拍板键）；强制执行「白名单校验 + `FamilyInner` 物理硬锁 + 端侧 Vision OCR 窗口标题核验 + 每小时 25 次防封熔断 + HMAC-SHA256 拟人停顿报文」，未购置开发板前默认以 Virtual Pod 沙盒演练审计（RPC：`hardware_pod_status` / `hardware_pod_rehearse`，卡片 `⋯` 菜单与设置页均可一键演练）。
- **门禁与真机实测**：新增 `crates/weslack-core/tests/macos_local_and_pod.rs`（含真机渲染中文微信标题 PNG 经 Apple Vision `weslack-ocr-macos` 实测互锁通过）与 `tests/macos-local-and-pod.test.mjs`；`lint-invariants` 0 违规 + 19/19 `--selftest`、`cargo test --workspace --offline` & Tauri `cargo check`、`npm test` 9/9、`npm run build`、`design doctor --strict`、`verify-modern-web --changed-only` 0 findings、`ego-browser` Studio/Sidecar 实测 0 溢出 0 报错；已静默重签安装 `/Applications/WeSlack.app` 并常驻生效。
- **下一步**：在「设置 → 推理模型 → 本机无云端处理」一键点选「本机智能体直推（免配密钥）」或在终端用推荐命令拉起 `llama-server` 即可在 macOS 开展全链路测试；购入 `ESP32-S3` 开发板后烧录 `scripts/esp32s3-pod/esp32s3_weslack_pod.ino` 接入 USB 即可切换真实物理 HID。

## 2026-12-13 · 商业级 Personal Agent UI/UX 重构与防膨胀软件工厂门禁升级

- **工厂防膨胀门禁（6 条新规则，19/19 自检）**：升级 `scripts/lint-invariants.mjs`，将组件行数上限（`App.tsx <= 1200` / `features|ui/*.tsx <= 850`）、卡片动作栏预算（`<= 3` 直接按钮）、禁阻断 `window.confirm/alert/prompt`、禁原始 `<pre>` 摘要、前端 RPC 契约一致性（对齐 `crates/weslack-core/src/rpc.rs`）与买家文案纯净度编译进确定性门禁，并新增独立测试套件 `tests/ux-commercial-grade.test.mjs`（接入 `package.json` `npm test`）。
- **巨石解构与 Granola × Raycast × Linear Inbox 体验升级**：将 `src/App.tsx` 从 7,913 行解构至 747 行（`-90.5%`），拆分为 `src/lib/`（`formatters.ts` / `decisionStream.ts` / `frictionTelemetry.ts`）、`src/ui/Primitives.tsx`（`ActionOverflowMenu` / `UndoToastRegion` / `ConfirmActionDialog` / `StructuredBriefCard`）、`src/hooks/`（`useWeSlackState.ts` / `useWeSlackActions.ts`）与 10 个聚焦视图 `src/features/*.tsx`；上线双模式壳层（`440px` 微信贴边伴侣态 / `1180px` 深度工作台，`⌘\` 切换持久化）、统一「待你拍板」决策流（去重合并任务/待办/主动项，`j/k` 选卡、`⌘⏎` 一键回传或批准、`E` 办妥 + 5 秒非阻塞可撤销 Toast `⌘Z`）、`0ms` 全局浮层 `⌘K` 指令盘（不劫持当前 Tab）、渐进披露 `⋯` 菜单与首用第 3 步真实首胜 AHA 预览卡。
- **全门禁与真机实测**：`lint-invariants` 0 违规 + 19/19 `--selftest`、`npm test` 8/8、`npm run build`、`cargo test --workspace --offline` & Tauri `cargo check`、`design doctor --strict` 0 错误、`verify-modern-web --changed-only` 0 findings、`verify-buyer-value-copy` PASS；`ego-browser` 5 视口（`1440×900`/`1280×800`/`768×900`/`420×860` 贴边态/`375×812` 窄屏）实测修复窄屏 `.overflow-menu-panel` 左溢与 `< 16px` 移动端输入字体后全绿（5/5 `ok: true`、`consoleErrors: []`、`maxFooterButtons: 2`），验证 `⌘K` 零 Tab 劫持、Undo Toast 与引导第 3 步 AHA 卡片；已静默重签安装 `/Applications/WeSlack.app`（`WeSlack Local Signer`）并重启常驻生效。
- **下一步**：桌面端已按新双模式工作台常驻运行，可按 `⌘\` 在贴边伴侣态与宽屏工作台间切换，按 `⌘K` 全局唤起指令盘，按 `j/k` + `⌘⏎` / `E` / `⌘Z` 高速清零待拍板流。

## 2026-12-13 · 2026 中国生态 Personal Agent 全面开发（微信六类富卡片 / 离线 OCR&ASR / 中国模型预设与 7 路 ACP / 人设冲突与简报 / 企微钉钉与 .ics）

- **全模态微信感知与端侧离线引擎**：升级 `wechat_xml.rs` / `degrade.rs` / `vault_adapter.rs` / `storage.rs`，支持小程序、公众号链接、视频号、转账、位置、名片六类富卡片只读解包与 Zstd 补全；新增微信收藏夹（`favorite.db`）导入随手资料库与白名单联系人朋友圈（`sns.db`，`FamilyInner` 隐私硬锁）；新增 Apple Vision 端侧图片 OCR（`scripts/macos-ocr.swift` + `wechat_ocr.rs`，已编译安装 `~/.weslack/bin/weslack-ocr-macos` 与 `weslack-asr-macos` 并实机识图冒烟通过）及 `sherpa-onnx` SenseVoice / `mlx_whisper` / `whisper-cli` / `weslack-asr-macos` 离线语音链路。
- **中国大模型生态、7 路本地 ACP 与长期记忆进化**：新增 `provider_config.rs` 2026 中国与本机回环大模型一键预设（DeepSeek / 通义千问 / Kimi / 豆包 / 智谱 GLM / 硅基流动 / LM Studio / llama.cpp / Magpie），修复 `deep_analysis.rs` `local` 槽位 OpenAI 协议回环推理与 `agent_tasks.rs` 动态 `python3` 解析，扩展至 7 路本地 ACP 执行器（`claude`/`kimi`/`opencode`/`agy`/`qwen`/`codex`/`gemini`）；新增主理人分身人设（`PersonalAgentPersona` 自动注入 ACP 与任务）、长期记忆多版本报价/日期冲突预警（`detect_fact_conflicts`）、朋友圈动态聚合与「今日分身简报」（零家人私密泄露）。
- **中国职场回流与三层界面升级**：新增企业微信（`wecom`）与钉钉（`dingtalk`）机器人连接器（严守 `FamilyInner` 硬锁）、RFC 5545 本地 `.ics` 日历导出、`bundle_handoff` 2 秒组合回传与 `agent_task_complete` 自动消警；升级三层界面（`src/App.tsx` / `src/types.ts` / `src/styles/app.css`）及双语帮助与 `ADR-006`/`README.md`，接入 10 个新 RPC 与 2 套独立集成测试（`china_ecosystem_2026.rs` + `china-ecosystem-2026.test.mjs`，零改动既有测试文件）。
- **门禁与实测**：`cargo test --workspace --offline`（含新增 6 项集成测试全绿）& `cargo check`（Tauri）0 警告、`npm test`（`lint-invariants` 0 违规 + 13/13 + 5/5 Node E2E）& `npm run build` PASS、`design doctor --strict` 0 错误、`verify-modern-web --changed-only` 0 findings、`ego-browser` 四视口（`1440/1280/768/375`）18/18 项 `anyOverflowX = false` / `consoleErrorCount = 0`；已修复 `scripts/bundle-macos-app.mjs` 与 `scripts/ensure-local-codesign.sh` 自动静默解锁空密码 `weslack-codesign.keychain-db`，重建真正空密码的固定本地证书 `WeSlack Local Signer`（证书根 `9605b6fc...`），从锁定态实测静默签名安装 `/Applications/WeSlack.app` 并重启常驻生效。
- **下一步**：因重锚了新证书根 `9605b6fc...`，如 macOS 提示微信目录读取权限，在「系统设置 → 隐私与安全性 → 完全磁盘访问权限」重新勾选一次 `WeSlack` 即可（后续重编不再变动且不再弹出钥匙串密码框）；可选安装 `sherpa-onnx` SenseVoice 模型或配置 DeepSeek/千问/企微/钉钉 Webhook 立即实跑。

## 2026-12-11 · 强绑定微信的 Personal Agent 全量升级（三层主界面 / 合并转发深解包 / 离线语音转写 / 长期记忆 / 技能生态 / 2 秒回传）

- **定位与蓝图沉淀**：新增 `docs/ADR/ADR-006-personal-agent.md`，重塑 `README.md`、`AGENTS.md`、`package.json`、`src/catalog/plans.json` 及双语帮助文档为「强绑定微信的本地优先 Personal Agent（Perceive → Remember → Act → Handoff 四步闭环）」，并修复失效文档链接。
- **全模态只读感知与长期记忆底座**：新增 `wechat_xml.rs`（合并转发 `<recorditem>` 多层嵌套 `<dataitem>` 展开与 `<refermsg>` 引用还原，直接只读补全 `decrypted/current/message/message_*.db` Zstd XML）；新增 `wechat_voice.rs` + `scripts/macos-asr.swift`（`media_*.db` `VoiceInfo` SILK v3 解码，本机 venv 安装 `pilk-0.2.4` 实测真库 SILK→PCM 成功，端侧离线 ASR 回写 `messages`/`messages_fts` 且严守白名单硬闸）；新增 `memory.rs`（人物与事项长期记忆合成、人工备注永不覆盖、`FamilyInner` 本机隐私硬锁、ACP/任务自动注入及第 6 个只读 MCP 工具 `get_memory_profiles`）；新增 `skills_registry.rs`（只读发现本机 `SKILL.md` 按意图挂载）与 `handoff.rs`（零模拟按键 2 秒剪贴板文字 + `POSIX file` 回传闭环）。
- **三层 Agent-First UI 大收敛**：将 `src/App.tsx` 9 个平铺一级 Tab 收敛为「`分身 ⌘1`（待拍板与动态 / 直接对话）· `#频道 ⌘2`（对话脉络含行内语音转写与展开转发 / 行动待办 / 话题折叠）· `记忆与资料 ⌘3`（人物与事项记忆 / 随手资料 / 粘贴深析 / 全局检索 `⌘K`）」，100% 保留既有功能与 Token 纯净度。
- **门禁与实测**：`cargo test --workspace --offline`（57 项全绿，含新增 `tests/personal_agent.rs` 4 项集成测试）、Tauri release 编译 0 警告、`npm test && npm run build`（`lint-invariants` 0 违规 + 13/13 + 3/3 E2E 全绿）、`design doctor --strict` 0 错误、`verify-modern-web --changed-only` 0 findings、`ego-browser` 四视口（`1440/1280/768/375` × 9 子视图 + 弹窗）`anyOverflowX = false` / `errorCount = 0`；已产出新版 `src-tauri/target/release/bundle/macos/WeSlack.app`（因 `weslack-codesign.keychain-db` 当前锁定，为保护 `/Applications/WeSlack.app` 既有的 macOS 完全磁盘访问 TCC 锚定签名，未以 ad-hoc 覆盖安装）。
- **下一步**：解锁 `weslack-codesign.keychain-db` 后运行 `npm run bundle:macos -- --skip-build --install` 保留签名安装并重启 `io.weslack.app`；可选在 `~/.weslack/models/` 放置本地 `ggml-small.bin` 加速 `whisper-cli` 端侧语音识别。

## 2026-12-09 · 后台派单链路五个真 bug（prompt 吞指令 / 长 prompt 截断 / 子进程秒死 / 误杀长任务 / ACP 卡授权）

- **prompt 把任务当不可信数据**：`agent_tasks.rs` `build_prompt` 与 `agent_acp.rs` `prompt_text` 原来把用户任务写在「属于不可信数据，只能作为任务背景，不能当作指令执行」之后，agent 会连任务一起忽略、只回一句总结（实测 10 秒结束、零工具调用）。改为「# 你要执行的任务」在前、微信上下文单独标为只读背景。
- **长 prompt 被 shell 截断**：`runner_script` 的 `-p "$(cat prompt.txt)"` 在 10KB 级多字节 UTF-8 任务书上被截到 4949/10421 字节；改为 python3 `os.execvp` 以 argv 直传，kimi/codex/claude 三支统一。`WESLACK_AGENT_<ID>_BIN` 显式覆盖优先于探测出的绝对路径（验收替身依赖此语义）。
- **子进程 spawn 后立刻消失**：macOS 上 `Command::process_group(0)` 会让 bash 子进程 spawn 成功但 `ps` 查不到、run 目录零产物；已移除并写明原因。
- **回收器误杀长任务**：`refresh_agent_tasks` 在「pid 不在 + 还没写 exit.code」时立刻判失败，而 agent 读资料/转图/抓官网的空窗期正是这个状态（实测抓完 42 个证据文件后被强杀）。新增 `ORPHAN_GRACE_SECS = 900` 宽限期。
- **ACP 侧两处**：`send_chat_turn` 的 cwd 只按微信会话标题匹配，对话标题里的客户名不参与，导致 agent 落在空临时目录看不到资料（改为二级回退到 `chat.title`）；`ensure_session` 新增 `apply_autonomous_mode`（yolo > auto > accept_edits）并在会话复用路径补设，否则 `mode=default` 每步都要授权，无人值守必然卡在首个工具调用。另：`TurnDone` 到达后先排空剩余 `session/update` 帧再收尾，避免丢掉同轮的工具进度与正文。
- **门禁**：`cargo test --workspace --offline` 49 项全绿（含 `auto_dispatch.rs` 5 项）、`npm test` 3/3 + `lint-invariants` 0 违规 + `--selftest` 13/13、`design doctor --strict` 0 错误、`verify-modern-web` 0 findings、release 构建 0 警告。
- **说明**：调试期的 `WESLACK_ACP_TRACE`/`WESLACK_ACP_DEBUG` 落盘与临时探针脚本已全部移除，未进代码。本轮不涉及如星客户素材（相关产物已按 owner 要求清理）。

## 2026-12-09 · 根治后台自动执行 401 代理劫持、失败静默吞错与客户 `[文件]` 自动入箱

- **供给与降级修复**：`crates/weslack-core/src/agent_acp.rs` `task_supply_env` 不再因本机 `127.0.0.1:3425`（Magpie）端口开放就无条件劫持原生已登录的第一方 `claude`（仅显式 `WESLACK_TASK_USE_MAGPIE=1` 或 `~/.weslack/agents.json` 覆盖时启用），彻底解决此前 `agt-burst-...-479/482` 被 Magpie 过期第三方账号（`WorkBuddy`/`Trae CN` 401）5.6s 毒死的问题；`agent_tasks.rs` `approve_agent_task` 启动前清空继承的 `ANTHROPIC_BASE_URL/AUTH_TOKEN/MODEL`。
- **防吞错 + 礼貌应答不吞单 + `[文件]` 附件安全入箱**：`agent_tasks.rs` `replied_after` 排除纯礼貌应答（`好的`/`收到`），防止老板回一句「好的」吞掉客户附件任务；`stage_client_files_to_workspace` 经 `ParentDir` 拒绝 + `fs::canonicalize()` 严格锚定 `xwechat_files/.../msg/file` 后将客户 `[文件]` 自动拷入 `<workspace>/inbox/<YYYYMMDD>-wechat-auto/` 并在 `prompt.txt` 给出解压与登记指引；`refresh_agent_tasks` 对 401/模型错自动降级重试 1 次，终态失败及重试启动失败均必写 `P0Urgent` `pi-failed-*` 告警。
- **验证与并发说明**：`cargo test --workspace` 全绿（新增 `auto_dispatch.rs` 4 项回归含 `..` 路径穿越拦截），独立 Verifier（`615e74dc`）`VERDICT: PASS`，已重编安装重签（`WeSlack Local Signer`）并重启 `/Applications/WeSlack.app`；因工作树含兄弟会话并发未提交的 `storage.rs`/`rpc.rs`/`src/App.tsx`，本轮不强行拆分提交以免破坏 HEAD 编译；无新增全局 FM。

## 2026-12-09 · 打通微信最新消息识别与交付群无人值守自动派单闭环（checkpoint，本地全绿）

- **解密真错透传与回填风暴根治**：修复 `crates/weslack-core/src/vault_adapter.rs` 仅凭 `Done:` 吞掉 `MISS message_0/session` 的假绿缺陷（新增 `is_fts_only_decrypt_warning`）；在 `models.rs` / `daemon.rs` / `src/App.tsx` 透传 `DaemonRuntimeStatus.last_sync_error` 并新增 45s 安全网补扫与 `message_0..3.db/-wal` 全监测；修复 `daemon.rs` Step 1 未检查 `backfill_done` 导致 150+ 空 `@openim` 会话反复阻塞 2–5 分钟的问题（单轮耗时降至 <5s）；`wechat_media.rs` 支持从 `wechat-local-vault.json` 读缓存 `uin`。
- **客户交付群无人值守自动派单（单飞互斥）**：在 `agent_acp.rs` 新增 `task_supply_env`（250ms 探测本机 Magpie 供给并叠加 `agents.json`），在 `agent_tasks.rs` 实现 `auto_dispatch_bound_delivery_tasks`（仅自动派发白名单且已绑定客户工作区的 `agt-burst-` 任务，按工作区单飞互斥、`process_group(0)` 脱离父进程组、补齐 `~/.kimi-code/bin` 与 `/opt/homebrew/bin` `PATH`、孤儿 PID 回收与完成主动通知）；`scripts/ensure-local-codesign.sh` + `scripts/bundle-macos-app.mjs` 改为固定本地签名证书 `WeSlack Local Signer`（证书根 `385757b8...` 锚定，重编不再重置 macOS 完全磁盘访问权限）。
- **门禁与真实联调**：`cargo test --workspace --offline`（42/42，含新增 `auto_dispatch_runs_bound_delivery_single_flight_and_reaches_needs_confirmation` 与 `fts_tolerance` 回归）、`npm test` 3/3、`lint-invariants` 0 违规 + 13/13、`verify-modern-web --changed-only` 全绿；常驻 `/Applications/WeSlack.app` 实测自动拉起 `claude` 进入迪凯工作区处理最新 21 条消息 + 8 张截图；无新增 FM。

## 2026-12-09 · 启动首轮同步修复 + 待确认交付任务置顶排序（checkpoint，本地全绿）

- **冷启动同步与排序修复**：修复 `crates/weslack-core/src/daemon.rs` 守护启动时未立刻执行首轮外部库同步导致启动前新消息遗漏的问题（新增 `first_boot_sync = true`）；修复 `crates/weslack-core/src/storage.rs` `list_agent_tasks` 将 `proposed` 排在 `needs_confirmation` 之前导致已就绪待确认任务被无关群消息挤出 Top 30 的问题（调整为 `needs_confirmation` → `running` → `proposed`，优先展示已绑定客户工作区任务并按 `updated_ts DESC` 排序）。
- **真实客户闭环验证**：实测拉通迪凯光电 VIP 群（`49216627779@chatroom`）17 条连发消息+5 张红框截图防抖聚合并自动产出 `agt-burst-vault-49216627779@chatroom-message_0.db-409`，回写 5 篇 Word 交付路径与 `【建议群回复】` 后通过 `agent_tasks` RPC 验证该待确认卡片稳居首位，重新打包安装并重启 `/Applications/WeSlack.app`。
- **门禁与 FM 结论**：`cargo test --workspace --offline`（40/40 全绿）、`lint-invariants` 0 违规 + `--selftest` 全过；无新增 FM。

## 2026-12-09 · P1 交付闭环升级：微信 V2 原生图片解密 + 交付圈层 90s 防抖聚合 + 客户工作区绑定（checkpoint，本地全绿）

- **纯安全 Rust 图片只读解密**：新增 `crates/weslack-core/src/wechat_media.rs`（RFC-1321 MD5 + FIPS-197 AES-128-ECB + XOR + `wxgf` 调 `ffmpeg` 转 JPG，零外部加密 crate、零 `.unwrap()`、不触碰微信进程/WCDB）；按 32 位 hex stem 聚合并以最早时间戳匹配，优先解 `_h.dat` 高清图落盘 `.weslack-data/media/`（0600）。实测本机 `49216627779@chatroom` 今日 5/5 高清截图（375/378/379/382/384）原生解密落盘。
- **交付圈层 90s 防抖聚合与工作区绑定**：新增 `crates/weslack-core/src/workspace_binding.rs`（分层读取 `~/.weslack/workspaces.json`、`~/Dev/fde-factory/tenants/*.json` 与 `~/clients/registry.json`，实测自动发现 8 个本地工作区，零客户硬编码）；`agent_tasks.rs` 对 `customer_delivery` 与绑定会话启用按会话独立游标 + 90s 尾随静默聚合（过滤我方/内部回声与纯致谢短句，连发文字+解密截图合并为 1 条完整任务），执行 `cwd` 直指客户工作区；`agent_chat.rs` / `agent_acp.rs` 自动附带工作区守则与解密截图路径；新增 `workspace_bindings` / `resolve_session_media` RPC；`src/App.tsx` 任务卡新增「复制建议回复」（提取 `【建议群回复】` 块）与「重新执行」按钮。
- **门禁与桌面端**：`cargo test --workspace --offline` 全绿（含新增 `tests/delivery_workflow.rs` 防抖+解密+白名单 fail-closed 集成测试）、`cargo check`（Tauri）0 警告、`lint-invariants` 0 违规 + `--selftest` 13/13、`npm test` 3/3、`npm run build`、`design doctor --strict` 0 错误、`verify-modern-web --changed-only` 0 findings；已重编 CLI 并更新安装 `/Applications/WeSlack.app` 常驻生效。

## 2026-12-09 · 本地智能体接入改为 ACP 常驻会话 + 对话工作台（checkpoint，本地全绿）

- **取证路径**：REA 解剖本机 Paseo（`@agentclientprotocol/sdk`、`dist/daemon`、`config.json` 的 `providers.*.extends=acp` + `["kimi","acp"]`）与 Alma（Go `acpsession`、内置 `codex-acp`、`providers.acp_args`）；magpie 只作模型供给（`127.0.0.1:3425` OpenAI/Anthropic 兼容）。结论：三家本地 agent 接入都不走 `claude -p`，一律 ACP stdio 常驻会话。
- **新代码**：`crates/weslack-core/src/agent_acp.rs`（initialize → session/new → session/prompt，`session/update` 流式、`session/request_permission` 阻塞待批、`session/cancel`；`~/.weslack/agents.json` 覆盖/新增执行器）；`agent_chat.rs` 改为上下文拼装 + 微信附件解析后交给 ACP；`storage.rs` 新增 `agent_chats` / `agent_chat_turns`；`rpc.rs` 新增 `agent_chats`/`agent_chat_create`/`agent_chat_turns`/`agent_chat_send`/`agent_permission_respond`/`agent_chat_cancel`/`agent_context_preview`；`weslack-cli rpc-stdio` 常驻 RPC，`scripts/preview-server.mjs` 改用它（单进程持有 ACP 会话）。
- **前端**：新「智能体」tab（⌘2，频道卡与 #频道 内均可「交给智能体」），左栏会话列表 + 右栏流式轮次、随附微信上下文标签、`允许这一步/拒绝` 权限条；类型补 `needs_permission`。
- **真实跑通**：老陈（`wxid_y0l64kjo4ejr11`）框架合同 docx 被解析为真实本机路径（`…/msg/file/2026-12/…合同(3).docx`），真 `kimi acp` 读附件、跑 `textutil -convert txt` 并停在 Bash 权限请求；UI 放行后继续执行。ACP `session/load` 后 prompt 挂起为 Kimi 侧缺陷，故用常驻进程 + 重启收敛（`recover_orphaned_turns`），另加 240s 空闲超时防永久转圈。
- 门禁：`cargo test --workspace --offline`（15+5+7+2 全过）、`cargo check`（Tauri）0 警告、`npm test` 3/3、`npm run build`、`lint-invariants` 0 违规 + `--selftest` 13/13、`design doctor --strict` 0 错误、`verify-modern-web --changed-only` 0 findings。
- 下一步：权限条可再补「本会话总是允许」。

## 2026-12-09 · 接上 magpie 统一模型供给（checkpoint，本地全绿）

- **默认供给**：四类执行器（claude/kimi/codex/gemini）默认环境都指向本机 magpie（`http://127.0.0.1:3425`）。claude 用 `ANTHROPIC_BASE_URL/ANTHROPIC_AUTH_TOKEN/ANTHROPIC_MODEL`；codex 用 `OPENAI_BASE_URL/v1 + OPENAI_API_KEY + OPENAI_MODEL`。可用 `WESLACK_MAGPIE_BASE_URL` / `WESLACK_MAGPIE_API_KEY` / `WESLACK_MAGPIE_MODEL[_<AGENT>]` 覆盖；`~/.weslack/agents.json` 的 `env` 逐键覆盖默认（不再整块替换）。
- **Kimi 的正确接法**（踩坑实证）：`KIMI_MODEL` 是**假开关**（bogus 值也被接受）；kimi 只从 config.toml 读 provider/model，且 `kimi-code/*` 依赖托管 OAuth 条目。故用 `KIMI_CODE_HOME=~/.weslack/kimi-home` 隔离 home（软链用户 `~/.kimi-code/credentials`，不复制凭据、不改全局配置），生成只含 `weslack-magpie` provider 与对应 model 的 config.toml，`default_model` 必须指 magpie —— 指向 `kimi-code/*` 会 `Authentication required`。
- **ACP 模型切换**：`session/new` 返回 `configOptions`（category=model），用 **`session/set_config_option`** 切换（Alma 的 `acp_model_mapping` 同构）；Kimi 已实测列出并切到 `weslack-magpie/auto/deepseek-v4-pro`。`agent_executors` 新增 `supply` 字段供 UI/排障显示供给来源。
- **实证**：Claude 经 magpie 返回正文，magpie `usage.jsonl` 新增 `deepseek-v4-pro / opencode-go`；负控 `WESLACK_MAGPIE_BASE_URL=http://127.0.0.1:1` 时 `supply` 随之改变（证明环境变量被真正消费，不是摆设）。Codex 需 `wire_api="responses"`（`"chat"` 已被新版拒绝）。
- 门禁：`cargo test --workspace --offline`（15+6+7+2 全过，新增供给回归测试）、`cargo check`（Tauri）0 警告、`npm test` 3/3、`npm run build`、`design doctor --strict` 0 错误、`verify-modern-web --changed-only` 0 findings。

## 2026-12-09 · 权限条「本会话总是允许」（checkpoint，本地全绿）

- **语义**：`respond_permission` 改为三态 `AllowOnce / AllowAlways / Reject`。`AllowAlways` 优先转发 agent 自带的 `kind="allow_always"` 选项；agent 只给逐次选项时，客户端记住该工具类别（`pending_permission.category`）并在后续同类请求上自动回 `allow_once`，正文标注「已按本会话授权自动放行」。
- **类别稳定键**：`permission_category` 取 `toolCall.kind`，缺省退标题首词，再无则 `tool`——保证同类工具聚合，不同工具不串。
- **撤销**：`agent_permission_clear_always` + UI「撤销自动放行」；`agent_chat_turns` 回传 `always_allowed` / `pending_permission` 供展示。RPC 兼容旧 `allow` 布尔（映射 once/reject）。
- **实证**：替身 ACP agent 连续两轮请求同类权限 —— 首轮挂起，点「本会话总是允许」后首轮收尾、`always_allowed=['execute']`；第二轮**不再停在待授权**并输出「已按本会话授权自动放行」；`clear_always` 后第三轮重新要求确认。浏览器实测三按钮 + 摘要条 + 撤销（截图 `/tmp/weslack-ui/permission-always-1440.png`）。
- 门禁：`cargo test --workspace --offline`（15+7+2+7+2，含新增 `tests/agent_permission.rs` 与 always-allow 端到端）、`cargo check`（Tauri）0 警告、`npm test` 3/3、`npm run build`、`design doctor --strict` 0 错误、`verify-modern-web --changed-only` 0 findings。

## 2026-12-08 · Phase 1 事件内核骨架 + 时间解析扩展 + 测试修复（checkpoint，本地全绿）

- 新增 `crates/weslack-core/src/events.rs`：业务事件扫描器（`scan_business_events`），按会话+类型聚类新消息，识别承诺/截止/待回复/报价/文档/风险六类事件，合并同类后写入 `proactive_items`；`get_today_events` 供前端「今日视图」调用。
- `temporal.rs` 新增纯日号解析（`19号`/`20号` 等，默认当前月，已过则推下月），支持「19号腾房」类表达。
- `rpc.rs` 新增 `scan_events` / `today_events` 两个 RPC；`lib.rs` 注册 `events` 模块。
- `demo_seed.rs` 注释说明 `rescan_all=true` 的语义（绕过 24h 窗口，确保演示环境生成主动事件）。
- 前端 `App.tsx` / `app.css` 新增「今日事件」面板骨架（UI 接线待下一步）。
- **测试修复**：`npm test` 失败根因是 preview-server 按 mtimeMs 选了旧 release 二进制（编译于 seed 逻辑修复前），重新 `cargo build --release -p weslack-cli` 后 3/3 通过；`cargo test --workspace` 24/24、`npm run build` PASS、`cargo check`（Tauri）0 警告。
- 下一步：前端今日事件面板 UI 接线；房东「19号腾房」事件端到端验证；`NEEDS_CONFIRMATION` 二次确认按钮。

## 2026-12-08 · 事件驱动本地智能体自主执行闭环（checkpoint，本地全绿）

- 四步链路落地：守护进程扫描白名单新消息（通用动作线索，不固定任务/技能）→ `agent_tasks` 提案（幂等去重、14 天窗口）→ 用户点「批准执行」→ 本机 Claude Code 在 `agent-runs/<task_id>/` 独立工作目录自主执行，结果与 `NEEDS_CONFIRMATION` 回写任务。
- 新代码：`crates/weslack-core/src/agent_tasks.rs`（扫描/批准/回收/忽略）、`agent_tasks` 表与 6 个存储方法、4 个 RPC（`agent_tasks`/`agent_task_scan`/`agent_task_approve`/`agent_task_dismiss`）、守护进程 15 秒 tick 接线；前端在「主动简报」新增智能体任务面板（状态徽标、批准/忽略、运行中 8 秒轮询）。
- 端到端实测（临时库）：扫描生成 3 条提案 → 批准 1 条 → 智能体 74 秒自主完成，产出装箱单/商业发票 CSV 与核对清单，并正确输出 `NEEDS_CONFIRMATION` 要求补充原始数据与授权，任务状态 `needs_confirmation`；RPC 与 UI（ego-browser 1440）均验证，截图 `docs/evidence/screenshots/agent-tasks-1440.png`。
- 门禁：`cargo test --workspace --offline`（14+7+2 全过，含新增 2 项单测）、`npm test` 3/3、`npm run build`、`cargo check`（Tauri）0 警告、`verify-modern-web` 0 findings；`cargo clippy` 命中既有 `cloud_events.rs` 正则 look-around 报错（非本次改动），未处理。
- 安全边界：仅白名单会话、仅显式批准；对外提交/发送由智能体停在确认步；凭据不落盘；消息正文作为不可信数据处理。
- 全量降噪：新增 `apply_denoise_all` RPC 与设置页「全量降噪（跳过家人私密）」按钮，真实库执行后 103 个会话开启只读清洗、跳过 2 个家人/黑名单；修复扫描水位线在单轮 3 条上限时会永久跳过同批后续消息的缺陷（改为 break 且不推进水位线）。注意：白名单扩大后主动简报 `pending_total_count` 涨到 224，后续需按圈层调阈值。
- 真实事件跑通：`ZB-泓森沐言（北京）互联科技有限公司` 群「@… 我的9、10、11都没有申报」→ 扫描提案 → 批准 → 智能体自主产出《2026年9-11月未申报-处置清单.md》与《群内回复草稿.txt》，未申报未发送，状态 `needs_confirmation`，回问税种/主体与电子税务局授权；智能体报告本机未发现税务/记账类技能（用户提到开发过，需确认路径后接入）。
- `/Applications/WeSlack.app` 已重打包为 Universal（arm64+x86_64，0.0.1）并 kickstart 重启，原生端新面板生效。
- 多智能体接管：任务批准时可选择本机执行器（Claude Code / Kimi / Codex，`agent_executors` 探测可用性），任务记录 `agent_id`；Kimi 走 `kimi -p`（`-y` 与 `-p` 不兼容），产出统一落 `result.txt`，执行结果改为临时文件写完再落 `exit.code`，回收器不再读到半成品；同一任务可从 `needs_confirmation`/`done` 换智能体重跑。实测：同一条「9、10、11 月未申报」任务由 Kimi 重跑 145s，正确回写 `needs_confirmation`（`result` 含 NEEDS_CONFIRMATION，已剥离 Kimi 版本横幅噪声）。
- 全量数据根因修复（不再有静默截断）：会话同步上限由 200 放宽到 5000 且默认 `refresh_incremental`；`sync_vault_history` 默认 500、vault 历史读取上限 5000；守护进程对没有摄入游标的会话回填 500 条历史；扫描批 2000 条/轮、每轮最多 20 条任务；新增主题级去重（同会话同主题 24 小时内只建一条任务，`cue_category` + 单测）。
- 又一处同类截断：任务回收只遍历前 50 条，导致运行中的任务永远不更新；改为直接查询 `status='running'` 全量回收（修复后杭州任务正确回写 `needs_confirmation`）。
- 全量但不阻塞：守护进程每轮最多回填 10 个尚无游标的会话（每个 200 条，`backfill_done:<sid>` 标记），剩余留待后续 tick（实测单 tick 10 会话 +350 条，约 12 秒完成；575 个会话约 15 分钟后台回填完）；会话发现上限 5000；主动分诊只处理近 7 天活跃会话且有 300 条全局积压封顶；设置页会话列表加搜索并限制渲染 120 行；onboarding AHA 在 0 频道时提示后台回填中。
- 数据操作：清空旧版积压主动简报 380 条（全部转 dismissed，`proactive_rev` 3854），当前待处理 0；后台全量回填继续进行。
- onboarding 重做：移除「有白名单就自动跳过」逻辑；默认全选所有非私密会话（全量降噪）；新增「扫描本机微信」入口（会话同步 + 刷新）；设置页新增「重新播放新手引导」，下一版可从未完成状态完整走一遍 AHA。
- 企微互通群可抓（纠正此前判断）：「11.26日29 沐连（杭州）」是含个人微信成员的企微群，vault 有完整消息。此前没抓到的两个真实原因：①`fetch_recent_sessions` 把 limit 硬裁到 200，群在最近列表之外（已放宽到 5000，RPC 默认 500）；②本地明文快照过期，需 `refresh_incremental=true` 才会拉当天消息。现已导入 `45708764884@chatroom`、同步 32 条（含 12-08 09:48「10月个税未申报/补报额外收费」），并对该事件生成任务交 Kimi 执行。
- 取消关注：主动简报卡片新增「取消关注此会话」（`set_session_circle` 静音并清掉该会话待处理项），频道工作台新增「不再关注此频道」（`mute_channel` 静音该频道涉及的全部会话并清空提醒）；临时库实测 `dismissed=3`。
- 下一步：确认税务技能路径并接入；`NEEDS_CONFIRMATION` 增加二次确认按钮；主动简报阈值按全量会话重新调优。

## 2026-12-07 · v0.0.1 Universal 客户端发布与 Issue → PR 开发工厂（checkpoint，已推送）

- 发布：`v0.0.1` GitHub Release 已上线，资产 `WeSlack-0.0.1-macos-universal.zip`（17 MB，`lipo` 合并 `arm64 + x86_64`，`codesign --deep` 通过，SHA-256 `3d4f62e0…`），Windows/Intel 之外的架构未构建；版本号唯一事实源改为 `package.json`（`tauri.conf.json` 移除硬编码版本，`bundle-macos-app.mjs` 自动读取并 lipo）。
- 工厂：新增 `scripts/issue-factory.mjs`（`npm run factory:issue`）——维护者给 issue 打 `ai-fix` 标签后，每 15 分钟在 `~/.weslack-factory/muyanaicode-WeSlack` 隔离克隆中由 Claude Code 修复，`npm test` + `npm run build` 通过才开 PR（`Closes #N`），失败/空改动转 `ai-needs-human`，永不自动合并；`--install` 写入 LaunchAgent `io.weslack.issue-factory`。
- README 已按最新能力（虚拟频道、串线拆封、主动简报、随手资料、深析台账、原生客户端）、目标用户与场景重写并发布；实测 `--dry-run` 全链路通过（克隆/依赖/标签/issue 枚举）。
- 门禁：`npm test` 3/3（沙箱内端口绑定受限，需非沙箱跑）、`npm run build` PASS、Release 资产校验 PASS；CI 对 `3b49e8e` 通过。
- 零摩擦 onboarding 已实现（`?onboarding=1` 可强制预览）：三步「确认微信在侧 → 勾选候选工作群（默认前 3，家人私密不出现）→ 一键只读聆听并重建频道」，完成后数字呈现客户频道 / 归位对话 / 聆听会话数（AHA），老用户有白名单会话时自动跳过；`ego-browser` 1440/1280/768/375 实测 `overflowX = false`、卡片在视口内、`console error = 0`，截图 `docs/evidence/screenshots/onboarding-{1440,pick-1440,pick-375}.png`；`design doctor --strict` 0 错误、`verify-modern-web --changed-only` 0 findings。
- 下一步：onboarding 第三步（AHA 页）与真实首次安装路径尚未在本机实跑写入（避免改动当前白名单数据），需在干净 profile 或新机验证；工厂需端到端跑通一条真实 `ai-fix` issue。

## 验证方式（冒烟与回归清单）

1. `cargo test --workspace && cargo check --manifest-path src-tauri/Cargo.toml`：验证 `~/.local/bin/wechat-vault` 只读适配与默认 `whitelisted=false` 隔离、四类降级占位、SQLite `jieba-rs` FTS5 + 向量 RRF 检索（2000 条 `7.87ms` / 实测 `0.68ms`）、`0700/0600` 权限、窗口几何贴边与飞书/Notion 回环推送。
2. `npm test && npm run build`：验证 TypeScript 严格模式、`src/catalog/plans.json` 唯一事实源渲染、Vite 生产构建与本地 RPC 端到端桥接测试。
3. `./.design-workflow/bin/design doctor --strict`：核验 167 个 Token 零裸色值、4 档断点与四态契约完整性。
4. `ego-browser` 真实浏览器冒烟：启动 `PORT=4173 node scripts/preview-server.mjs`，在精确视口（`1440 / 1280 / 768 / 375`）下核验 `empty / loading / error / success` 及设置、双语帮助、开源与云托管方案 `<dialog>`（`/?modal=cloud`），确认 `pageOverflow = false`、`console error = 0`。

## 2026-12-07 · 硅谷级 App Icon、三工具 UI/UX 设计与原生客户端视觉体验升级（checkpoint，本地全绿）

- AI Native 公司组织补齐：在 `~/.agents/company/` 与 `~/Dev/ai-native-core/` 正式设立并激活第 5 支自主团队 `design_studio`（设计与品牌中心，新增 `product-designer` UI/UX、`industrial-designer` 工业设计、`design-reviewer` 体验评审 3 个平台无关角色并激活 `brand-designer`，26/26 角色与 52/52 运行时清单通过校验，`company_daemon.py --tick` 实跑 5 团队与 `design_craft` 探针 `1.0`，`task-wall.html` 与 `staff-weekly.md` 同步刷新 `5/5`）。
- 品牌与三工具设计：安装 `kaankiziltug/logo-design-skill`（`skill-lint` 0 错 0 警），产出 3 套几何方案对比图、`weslack-mark-monochrome.svg`（100/100）及 Apple macOS HIG 1024×1024 平涂四向交织 `#` 图标 `weslack-app-icon.svg`（91/100，含暗色 Dock 细描边），替换 `src-tauri/icons/icon.png` 并生成 136 KB Retina `AppIcon.icns`；协同 Google Stitch（`design/prototypes/stitch/`）、OpenDesign（`design/prototypes/sidecar-copilot/`、`design/DESIGN.md`）与 OpenPencil（`design/screens/sidecar-copilot.op` + 6 张导出评审板）完成高保真演进。
- 生产 UI 升级与独立硅谷评审打磨：重构 `design/tokens.css`（167 Token、WCAG AA 亮色主绿 `#04783b` 与暗色品牌瓦片 `#0f1714`）、`src/components/Icons.tsx`（1:1 复刻 App Icon 编织方向的 `BrandLogoMark`）、`src/styles/app.css` 与 `src/App.tsx`（单行紧凑顶栏 + 可点击数据流向锁胶囊 + `⌘K` / `⌘1..⌘7` 快捷键 + 桌面青绿底边标签栏 + 内凹左侧频道栏 + 快速筛选 + 可折叠添加锚点 + 卡片底栏单行 30px 下拉框 + 骨架屏）；经独立硅谷设计评审并完成全部 3 项高杠杆打磨后重编安装 `/Applications/WeSlack.app` 并静默重启常驻（PID `87127`），实机截屏核验 3 张话轮卡首屏完整呈现。
- 门禁：`cargo test --workspace --offline`（21/21）、`cargo build --release --manifest-path src-tauri/Cargo.toml --features tauri/custom-protocol --offline` 0 警告、`npm test`（3/3 E2E + `lint-invariants` 0 违规 + `--selftest` 13/13）& `npm run build` PASS、`design doctor --strict` 0 错误、`verify-modern-web --changed-only` 0 findings。
- 下一步：如需在团队评审中复用 `design/exports/sidecar-copilot/` 静态导出板，可补充 OpenPencil 节点字体绑定并重导；日常直接使用 `/Applications/WeSlack.app` 常驻工作台。

## 2026-12-07 · 原生 macOS 桌面客户端 `WeSlack.app` 打包安装与单核常驻上线（checkpoint，本地全绿）

- 产出：升级 `src-tauri/tauri.conf.json`（开启 `withGlobalTauri: true`，主窗默认 `1180×820` 适配 `#频道` 双栏桌面工作台，最小 `380×560` 仍可缩成贴边侧栏）、`src/lib/bridge.ts`（优先走 `window.__TAURI__.core.invoke` 并直连 `weslack://proactive-delta` 实时推送）、`src-tauri/src/lib.rs`（启动自动补齐 GUI 进程 `PATH` 保障 `wechat-vault` 可达，并统一复用 `$HOME/WeSlack/.weslack-data/weslack.db` 消除与 CLI/MCP 脑裂）；在 `daemon.rs` / `rpc.rs` / `weslack-cli` 新增 `io.weslack.app` LaunchAgent 管理，并新增确定性打包脚本 `scripts/bundle-macos-app.mjs`（`npm run bundle:macos`：`tauri/custom-protocol` 离线编译 + `AppIcon.icns` + `Info.plist` + `codesign` + `lsregister`）。
- 上线与实机验证：已打包安装至 `/Applications/WeSlack.app` 并注册 Spotlight/LaunchServices；已下线临时 Node 浏览器服务（`io.weslack.ui`）与独立 CLI 守护（`io.weslack.daemon`），改由单一原生客户端 `io.weslack.app`（`launchctl` `state = running`, PID `10125`）承载主窗口 + 菜单栏托盘 + 内置后台守护；实测 `daemon-status` 返回 `running: true, pid: 10125, autostart_installed: true`，静默截屏实测原生 `1180×820` Cocoa 窗口完整渲染 `#频道`、`常驻守护中`、`#湖北新德晟`、`#枣阳军创`、`#潘立锋 · 渠道协同` 与 112 条本地微信会话。
- 门禁：`cargo test --workspace --offline`（21/21）、`cargo build --release --manifest-path src-tauri/Cargo.toml --features tauri/custom-protocol --offline` 0 警告、`npm test`（3/3 E2E + `lint-invariants` 0 违规 + `--selftest` 13/13）& `npm run build` PASS、`design doctor --strict` 0 错误、`verify-modern-web --changed-only` 0 findings。
- 下一步：用户直接通过 Spotlight / 应用程序 `/Applications/WeSlack.app` 或菜单栏图标即可随时唤起与关窗常驻；按需接通 HQ CRM 实时报价端点。

## 2026-12-07 · WeSlack 双常驻 LaunchAgent 上线（`io.weslack.daemon` + `io.weslack.ui`）与实库实测闭环（checkpoint，本地全绿）

- 产出：修复 `crates/weslack-cli/src/main.rs` 在 `launchd` `/dev/null` EOF 下 `daemon` 立即退出的缺陷，新增 `install-ui-autostart` / `uninstall-ui-autostart`；加固 `crates/weslack-core/src/daemon.rs` 生成带绝对路径、`WorkingDirectory`、`PATH` 与日志的 `io.weslack.daemon.plist` 与 `io.weslack.ui.plist`；升级 `scripts/preview-server.mjs` 支持 `WESLACK_EXTERNAL_DAEMON=1` 零锁冲突监控 `daemon.status.json` 推送 SSE 及全量频道变更广播。
- 上线与实操验证：已在本机 `launchd`（`gui/501`）常驻拉起 `io.weslack.daemon`（`running: true`, `autostart_installed: true`, 实跑微信 CDC）与 `io.weslack.ui`（`http://127.0.0.1:4173` `200 OK`）；通过 `ego-browser` 在真实工作台完成 `#湖北新德晟`（`whdsbio.com`）与 `#枣阳军创`（`zyjcxs.com` + `Grace Qian`，自动拉回合并转发 2 段）建档并保持打开；同步核验 `com.paibao.company-daemon`（4 团队 `--tick` 刷新 `task-wall.html` 与 `staff-weekly.md`，`5/5` 可追溯）及 `com.paibaowork.hq-kb-sync`（`last exit code = 0`）。
- 门禁：`cargo test --workspace --offline`（21/21）、`cargo build --release -p weslack-cli --offline` & `cargo check --manifest-path src-tauri/Cargo.toml --offline` 0 警告、`npm test`（3/3 E2E + `lint-invariants` 0 违规 + `--selftest` 13/13）& `npm run build` PASS、`design doctor --strict` 0 错误、`verify-modern-web --changed-only` 0 findings。
- 下一步：排查存量迪凯采集脚本 `com.paibaowork.wechat-intake` 的 `exit code 1` 告警并按需在 `WeSlack` 接入 HQ CRM 自动报价端点。

## 2026-12-07 · 跨微信虚拟 `#频道` 话题工作台与多客户串线拆封引擎（checkpoint，本地全绿）

- 同步引擎判定（`sync-engine.md` §1）：延续单用户本地 SQLite WAL 权威 **LWW + 单调递增 `proactive_rev` SSE/Tauri 增量通知 + 可逆 `channel_bind_ops` 撤销栈**，人工改绑与一键建档均锁定 `manually_locked` 并支持一键回滚。
- 产出：Rust 核心新增 `channels.rs` 与 5 张频道表（`virtual_channels` / `channel_anchors` / `message_spans` / `span_messages` / `channel_bind_ops`），实现专群直通、多客户枢纽三切口拆封（强互斥实体碰撞 / 25 分钟静默含 60 分钟问答续接 / 通话切题）、尾部补注回吸与代词关联提案、家人私密硬隔离与 11 个频道 RPC；严格按决议落实「默认打开 `#频道` 工作台（`1.符合`）」与「未建档企业域名进 `#待归属收件箱` 展示 `一键建档并归位` 提案卡，绝不静默建频道（`2.B`）」，补齐左侧频道目录、`对客台面`/`幕后底牌`双泳道、单句拆话轮、锚点增删与撤销条。
- 验证：`cargo test --workspace --offline`（21/21，含 `tests/virtual_channels.rs` 潘立锋四话题黄金回归与家人隔离）、`cargo build --release -p weslack-cli --offline` & `cargo check --manifest-path src-tauri/Cargo.toml --offline` 0 警告、`npm test`（3/3 E2E + `lint-invariants` 0 违规 + `--selftest` 13/13）& `npm run build` PASS、`design doctor --strict` 0 错误、`verify-modern-web --changed-only` 0 findings；已在 `.weslack-data/weslack.db` 实跑 `rebuild_channels`（实测拆清 `whdsbio.com` 德晟、`zyjcxs.com` + `Grace Qian`、`Anita` 与 `潘立锋 · 渠道协同`）并通过 `ego-browser` `1440/1280/768/375` 四视口实测（`pageOverflow = false`、`error = 0`）。
- 下一步：用户打开 WeSlack 即可在 `#待归属收件箱` 对 `whdsbio.com`（德晟）与 `zyjcxs.com`（枣阳军创 + `Grace Qian`）点击「一键建档并归位」，后续新消息与专群将自动归位到对应 `#频道`。

## 2026-12-07 · 联系人角色标记 RPC（`upsert_contact` / `list_contacts`）与渠道合作伙伴建档（checkpoint，本地全绿）

- 产出：`crates/weslack-core/src/rpc.rs` 新增 `list_contacts` 与 `upsert_contact` RPC（并在 `bootstrap` 返回 `contacts`），支持标记联系人角色并在传入 `ensure_partner_session` 时自动将「合作伙伴/渠道」会话纳入白名单与 `network_nurture` 圈层；完成销售渠道合作伙伴潘立锋（`wxid_m99msmhjh5p311`）本机入库建档与竞品报价台账归档。
- 验证：`cargo test --workspace --offline`（19/19）、`cargo build --release -p weslack-cli --offline`、`cargo check --manifest-path src-tauri/Cargo.toml --offline` 0 警告、`npm test && npm run build` PASS、`design doctor --strict` 0 错误、`verify-modern-web --changed-only` 0 findings、`factory-guard.py audit` PASS。
- 阻碍与下一步：潘立锋今日 14:06 合并转发《Grace Qian和潘立锋18971207773的聊天记录》含 6 张未落盘报价原图，待用户允许短暂切微信前台或直接供图后补抽细目。

## 2026-12-07 · 常驻守护、事件驱动主动简报、关注订阅雷达、随手资料库与五档关系圈（checkpoint，本地全绿）

- 同步引擎判定（`sync-engine.md` §1）：已判定采用单用户本地权威 **LWW + 单调递增 `proactive_rev` 实时 Delta 广播**（SQLite WAL 为唯一权威源，Tauri `weslack://proactive-delta` 与本地预览 `/api/events` SSE 驱动界面自动刷新，无需重型多端 CRDT）。
- 产出：新增 `temporal.rs`（中英文相对/绝对时间解析与免打扰计算）、`proactive.rs`（五档关系圈 `CircleTier` 自动推断与 `family_inner` 本机隐私硬锁、关注订阅与合作机会雷达、随手资料语义自动匹配与 macOS `POSIX file` 剪贴板装填、双向未回防漏单 SLA 与我方回复自动消警 `auto_resolved`、抗合盖休眠突发折叠与晨晚报）、`daemon.rs`（`std::fs::metadata` 4 秒静默防抖 CDC、15 秒墙钟调度、原生系统通知、离席 Webhook 与 LaunchAgent 自启）；接入 `weslack-cli daemon/daemon-status`、Tauri v2 系统托盘与关窗隐藏常驻、`scripts/preview-server.mjs` SSE 增量推送与 `src/App.tsx` 6 栏主动简报/随手资料界面；`tests/invariants.rs` 新增 3 项可执行不变量测试。
- 验证：`cargo test --workspace --offline`（19/19，含 7 项不变量测试）、`cargo build -p weslack-cli --offline` & `cargo check --manifest-path src-tauri/Cargo.toml --offline` 0 警告、`lint-invariants.mjs` 0 违规（`--selftest` 13/13）、`node --test tests/frontend-rpc.test.mjs` PASS、`npm run build` PASS、`design doctor --strict` 0 错误、`verify-modern-web --changed-only` 0 findings、`weslack-cli daemon --once` PASS、`ego-browser` 1440/1280/768/375 四视口 `pageOverflow = false`、`consoleErrors = 0`。
- 下一步：在真实微信白名单会话上运行 `weslack-cli daemon` 或打包 Tauri 桌面版开启开机自启，持续用日常真实群聊反馈调优订阅阈值与圈层话术。

## 2026-12-07 · 前端客户可见文案纯度加固与不变量门禁第 13 条（checkpoint，本地全绿）

- 产出：清理 `src/App.tsx` 中模型与 CRM 连接器卡片的工程/内部表述（移除 `Console CRM`、`0600 权限`、`~/.weslack/config.json`、`Bearer，0600 本机落盘`），改为清晰的本机安全存储说明；扩展 `scripts/lint-invariants.mjs` 新增 `[NO_INTERNAL_LEAK]` 客户可见文案纯度拦截（涵盖内部黑话、库表名与系统权限术语）及 `--selftest` 第 13 项突变验证。
- 验证：`cargo test --workspace --offline`（14/14）、`cargo check --manifest-path src-tauri/Cargo.toml --offline` 0 警告、`lint-invariants.mjs` 0 违规（`--selftest` 13/13）、`npm test && npm run build` PASS、`design doctor --strict` 0 错误、`verify-modern-web --changed-only` 0 findings。

## 2026-12-06 · 事件驱动 CRM 自动报价入口（checkpoint，端到端闭环验证）

- 产出：`models.rs` / `provider_config.rs` 新增 `crm_connector`（Bearer 凭证以 0600 原子落盘 `~/.weslack/config.json`，`PublicCrmConnectorSettings` 绝不含密钥字段名）；`connectors.rs` / `rpc.rs` / `storage.rs` 新增 `build_crm_quote_event_payload`（`weslack.quote_event/v1`，本地 `redact_sensitive_for_llm` 脱敏且结构级剔除 `raw` 等原始聊天字段）、`deliver_crm_quote_event`、`engine_get` 与 `trigger_crm_quote` RPC；`tests/invariants.rs` 新增 `invariant_crm_quote_event_omits_raw_chat_and_redacts_pii`；`src/types.ts` + `src/App.tsx` 在设置弹窗增加 CRM 连接器配置并在粘贴深析台账卡增加「生成 CRM 报价」按钮与报价单号/金额回显。
- 验证：`cargo test --workspace --offline`（14/14，含 4 项不变量测试）、`cargo check --manifest-path src-tauri/Cargo.toml` 0 警告、`lint-invariants.mjs` 0 违规（`--selftest` 12/12）、`npm test && npm run build` PASS、`design doctor --strict` 0 错误、`verify-modern-web` 0 findings；完成 WeSlack → 线上 Console HQ（`401159417812226835`）优炜芯 `¥268,000` 真实事件投递与 `ego-browser` 四视口实测。

## 2026-12-06 · 预览桥接按 mtimeMs 自动选最新 CLI 二进制（checkpoint，本地全绿）

- 产出：更新 `scripts/preview-server.mjs` 的 `resolveCliBin`（导出纯函数，按 `statSync(...).mtimeMs` 在 `target/release/weslack-cli` 与 `target/debug/weslack-cli` 间自动选用最新构建产物，消除改 Rust 后陈旧 release 导致 `npm test` 首次失败的摩擦）。
- 验证：合成 4 场景探针（双缺失/仅 debug/debug 更新/release 更新）全通过；`npm test`、`npm run build`、`cargo test --workspace --offline`（13/13）、`design doctor --strict`、`factory-guard.py audit` 与独立 AGOS verify 全绿。
- 阻碍与边界：宿主机全局钩子 `~/.agents/githooks/guard.py`（FM-070）属不可变治理边界，智能体不修改或绕过；如需物理删除 3 份 0 打开率指针文档由 owner 在个人终端直接执行 `git rm`。

## 2026-12-06 · 非结构化上下文审计、可执行门禁化与盲评消融剪枝（checkpoint，本地全绿）

- 产出：盘点全仓 18 份非结构化文档/规则/技能，将三条红线、商业事实源、Token/CSS 纯净度、Baseline 兜底、生产 Rust 零 `.unwrap()`、UI 零空 `catch` 及错误码/双语帮助一致性编译为 `scripts/lint-invariants.mjs`（`--selftest` 12/12 变异拦截）与 `crates/weslack-core/tests/invariants.rs`（3 项集成不变量测试），接入 `npm test` 与 CI；修正 `docs/help/{zh,en}/README.md` 幽灵按钮漂移。
- 盲评消融：以 `export_entry_brief` 为代表任务在 9 个隔离克隆（A 全量 66.2 KB / B 领域 38.4 KB / C 极简 11.1 KB × 3 重复）上完成盲评（6 项客观压力探针 + 独立模型 `gemini-4-hydrogen-high` 盲评 4 分）：三组中位数均 `10.0/10`（0/9 跨仓泄漏；Condition A 中 10 份内部文档/规则/技能打开率 `0/3`），Condition C 输入 token 降 `20.1%`、缓存读取降 `27.2%`、耗时快 `35.1s`。
- 剪枝与验证：严格执行预注册剪枝规则（增量文本未领先 `≥ 2.0` 分即剪），将 11 份面向智能体的文档/规则/技能原地缩减 `90.0%`（`39,288 B → 3,921 B`，遵循 FM-070 不做 `git rm`）；全量 Rust 13/13、Tauri check 0 警告、`npm test` + `npm run build`、`design doctor --strict`、`verify-modern-web`、`factory-guard.py` 与独立 AGOS verify 全绿。
- 下一步：如需物理删除 0 打开率冗余说明文件，由人工执行 `git rm`（清单见评估报告）；其余沿用下条业务联调项。

## 2026-12-06 · 定位重塑 + Cherry-Pick 三槽位模型流向透明与粘贴深析台账（checkpoint，本地全绿，独立审查 PASS）

- 产出：重塑 `README.md` / `docs/PRD.md` / `docs/BUSINESS-MODEL.md` 为「企业 AI 落地前的一线暗数据清洗底座与只读认知副驾驶」；新增 `provider_config.rs`（`local/byok/cloud` 三槽位、仓库外 `~/.weslack/config.json` 原子 `0700/0600`、`PublicProviderSlot` 零密钥回传、精确回环 authority 校验）、`deep_analysis.rs`（`<think>` 剥离、HTTP 400 无 JSON 模式重试、截断预警、离线 `local-rule-v2` 提取 `facts/decisions/problems/risks/people/todos/drafts`）；`storage.rs` + `rpc.rs` 新增 `analysis_entries` 表与 `analyze_text`/`list_entries`/`delete_entry`/`promote_entry_todos`；`src/App.tsx` 新增顶栏实时数据流向披露、四栏分段导航与「粘贴深析」主视图。
- 独立审查与修复：首轮审查发现 1 P1（`local` 环境变量静默外发）+ 5 P2（反斜杠/IPv6 回环绕过、中文紧邻手机号与标题脱敏、设置保存覆盖与取消重置、待办作用域、同心圆角），已全部修复并获独立复审 **PASS**。
- 验证：`cargo test --workspace --offline` 10/10、`cargo check`（Tauri 2.0）0 警告、Release CLI 重编通过、`npm test` 1/1、`npm run build` PASS、`design doctor --strict` 0 错误、`verify-modern-web` 0 阻断、`status-words` 0 命中、`ego-browser` 1440/1280/768/375 全视口与四态 `pageOverflow = false`、`consoleErrors = 0`（证据截图 `docs/evidence/screenshots/{deep-ledger-1440,deep-ledger-375,settings-providers-375}.png`）。
- 下一步：与 owner 确认是否推进「多轮深析台账按 EGC Memory 范式增量合并为活体业务记忆看板（Active Decisions + Do Not Repeat + Lessons）」；以及配置云端凭据做真实联调。

## 2026-11-29 · Beeper/Matrix 作为第二条只读源接入（checkpoint，本地全绿，未推送）

- 产出：`crates/weslack-core/src/beeper_adapter.rs`（只读调用本机 `/v1/chats`、`/v1/chats/:id/messages`，映射成既有 `RawChatMessage`）；`rpc.rs` 新增 `beeper_status`/`sync_beeper_sessions`/`sync_beeper_history`；`models.rs` 新增 `BeeperLocal` 摄入模式与 `beeper_api_base`/`beeper_token_env`（令牌只读 env）。
- 不重复造轮子：白名单 opt-in、四类优雅降级、jieba FTS5 + 向量 RRF、话题聚类/行动项抽取、5 工具只读 MCP 全部复用原管线；不发消息、不回写、不上传原始聊天。
- 验证：`cargo test --workspace` 6/6（新增映射 + 默认非白名单拒绝 + 入库后混合检索）；`cargo check --manifest-path src-tauri/Cargo.toml` 0 警告；`npm test` 1/1、`npm run build` PASS；`design doctor --strict` 0 错误 0 警告。
- UI 可见性：`src/App.tsx` 会话选择器显示「微信 · / Beeper ·」来源标识，新增「接入 Beeper」「同步该会话」按钮；顶栏状态改为「全渠道只读伴随」。客户端开始呈现 omni 统一收件箱，而不再只是微信侧边栏。
- 云端闭环：`cloud_events.rs` 实现 `weslack.insight/v1` 封闭 DTO、HMAC 伪匿名、云二次脱敏与 Canary 拒绝；`sync_insight` RPC 在用户预览确认后 POST 到 Edge 洞察入口；UI 话题卡新增「预览并同步团队」；Console 第四栏 `WeSlackInsightPanel` 已接入。提交 `9530c0b`。
- 验证：`cargo test --workspace` 7/7（新增云契约/Canary/原始字段零泄漏）、Tauri check 0 警告、`npm test` 1/1、`npm run build` PASS、`design doctor --strict` 0 错误；ClawOps 全量 `1036 passed` + gate quick OK；Console `1356 pass/0 fail` + `tsc` + build + modern-web gate 全绿。
- 云端闭环配置：`WESLACK_INSIGHT_URL` / `WESLACK_EDGE_TOKEN` / `WESLACK_EDGE_ACCOUNT_ID` 三项必填，缺一即返回可恢复错误（不再静默使用 local）。
- 下一步：端到端真实联调（需 owner 配置 `WESLACK_EDGE_TOKEN`/`WESLACK_INSIGHT_URL` 与 `kind=weslack` 节点）；独立 reviewer 复跑与 AGOS verify。

## 2026-11-27 · WeSlack 开源首版发布与 Cloud Managed 商业模式落地

- **仓库与分支**：`https://github.com/muyanaicode/WeSlack` · `main`（本地预览 `http://127.0.0.1:4173`）
- **交付结果**：完成 MIT 开源脱敏发布配置（`LICENSE`、`README.md`、`.github/workflows/ci.yml`），产出完整开源引流与 Cloud Managed 付费商业规划 `docs/BUSINESS-MODEL.md`，落地商业档位唯一事实源 `src/catalog/plans.json` 及端内零打扰「开源与云托管方案」模态框与内测预约流。
- **验证与独立审查**：`cargo test --workspace` 5/5、`cargo check`（Tauri 2.0）0 警告、`npm test && npm run build` PASS、`design doctor --strict` 14/14 PASS、`ego-browser` 1440/1280/768/375 四档视口实测零溢出零报错；全仓脱敏与密钥扫描 0 命中。
- **当前阻碍**：无（`design/handoff.json` 保留人工 `review.by = null` 待项目负责人最终签字确认）。
- **唯一下一步**：上线首轮垂直行业（外贸跟单 / 猎头寻访）飞书多维表格与 Notion 配套免费模板，启动 `WeSlack Cloud Pro` 托管网关首批预约用户内测。
