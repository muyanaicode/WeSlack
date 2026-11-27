# AGENTS.md — WeSlack 项目协作与门禁规范

> 本文件记录 `WeSlack` 仓专属工程边界、合规红线与自动化验证入口。

## 1. 产品定位与三条绝对红线

`WeSlack` 是物理吸附在桌面微信窗口右侧的**旁路式个人认知副驾驶（Cognitive Sidecar）**，面向外贸业务员、猎头、MCN 媒介与独立咨询顾问，解决群聊刷屏降噪与非结构化对话转待办 / CRM 两大痛点。

1. **严禁模拟写入**：绝不向微信发送自动回复、不自动加人拉群、不回写或修改微信本地数据库。
2. **严禁界面劫持与逆向捆绑**：本仓不包含任何 DLL 注入、进程内存扫描（`ReadProcessMemory`）、调试器挂载或 WCDB 密钥提取代码；采集器与宿主二进制物理隔离，默认采用零侵入屏幕视觉 OCR / 本地暂存目录，并支持标准只读 MCP 5 工具契约接入。
3. **严禁原始数据上云中转**：不设中心化业务服务器存储或转发聊天记录；索引、摘要缓存与凭证配置严格驻留本机受限目录（macOS 目录 `0700`、配置文件 `0600`）。

## 2. 软件开发工厂与开发约束

- **产品线归属**：外部独立开源与云托管双轨产品（配置见 `factory/weslack.tenant.json`，任务边界见 `factory/task-spec.json`，商业模式见 `docs/BUSINESS-MODEL.md`），通过标准只读 CLI 与 MCP 5 工具契约与外部数据源解耦。
- **商业可变值唯一事实源**：价格、配额、试用期与席位规则统一维护于 `src/catalog/plans.json`，禁止在前端组件或客户可见文案中硬编码可变数值。
- **本机模型约束**：开发、测试与验收**禁止启动本地 Ollama 或拉取本地大模型**；终端用户界面支持自有 OpenAI 兼容端点配置（BYO-Key）及可选 WeSlack Cloud 托管网关，本机离线验证统一使用确定性规则引擎。
- **单目录工作流**：严禁使用 Git Worktree；每完成一个绿色子任务立即提交 `[checkpoint]`。
- **浏览器支持策略（Browser Support）**：遵循 `Baseline Widely Available`；非 Widely Available 的现代特性（如 `<dialog closedby>`、`light-dark()`、`accent-color`）必须按 `modern-web-guidance` 提供标准渐进增强或 `@supports` 兜底。

## 3. 验证与门禁命令

```bash
# 1. 设计工作流严格门禁
.design-workflow/bin/design doctor --strict

# 2. Rust 核心引擎 + MCP + Tauri 宿主单测与检查
cargo test --workspace
cargo check --manifest-path src-tauri/Cargo.toml

# 3. 前端类型检查与生产构建
npm test
npm run build
```

<!-- BEGIN:DESIGN-WORKFLOW (由 design init 维护，勿手改) -->
## 设计工作流（design-workflow）

- 做 UI / 设计 / 原型 / 视觉评审前，先读 `design/README.md` 与 `.design-workflow/rules/design-workflow.md`。`design/tokens.css` 是唯一 token 源，`design/screens/*.op` 是 UI 真源；OpenDesign 原型只用于验证，不进生产。
- 检查：`.design-workflow/bin/design doctor`（门禁随 `design/manifest.json` 的 `stage` 累积）；导出评审截图：`.design-workflow/bin/design export --flow <id>`；升级：`design sync`。
<!-- END:DESIGN-WORKFLOW -->
