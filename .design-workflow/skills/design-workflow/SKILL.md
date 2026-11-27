---
name: design-workflow
description: 产品设计工作流（OpenDesign 发散验证 + OpenPencil 收敛交付）。当任务涉及新页面/新流程设计、设计系统与 tokens、高保真稿、原型与可用性测试、设计交付与还原度检查，或仓库存在 design/manifest.json 时使用。
---

# design-workflow

1. 先读仓库 `design/README.md`、`design/manifest.json`（看 `stage`）与 `.design-workflow/rules/design-workflow.md`。仓库没有 `design/` 时，经用户同意后运行 `design init --repo . --agents-md`。
2. 跑 `.design-workflow/bin/design doctor`（本机也可用 `design doctor`）。只修当前阶段的错误；警告是下一阶段的待办。
3. 按阶段产出：
   - direction：用 OpenDesign（Mac）出 2–3 个方向，放 `design/prototypes/directions/`，由用户选定并填 `direction.decided_by`。
   - system：只改 `design/tokens.css` 与 `design/DESIGN.md`，去掉全部 TODO。
   - hifi：在 `design/screens/<flow>.op` 画 1440/1024/390 与 empty/loading/error/success frame（frame 名含状态词）。
   - validate / handoff：原型、可用性记录、`design export --flow <id>` 与 `design/handoff.json`。
4. 实现代码只引用 tokens 的 CSS 变量；OpenDesign 的 HTML 原型不得复制进生产代码。
5. 阶段推进（改 `manifest.stage`）、方向选定、交付评审都需要用户确认，不要代填人名。

OpenPencil CLI 用 `design op ...` 调用（PATH 上的 `op` 可能是 1Password）。
