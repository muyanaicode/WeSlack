# design/ — {{PRODUCT}} 设计契约

本目录由 design-workflow 生成（{{DATE}}），是所有智能体（本机与云端）读写设计产物的唯一位置。规则见 `../.design-workflow/rules/design-workflow.md`。

| 文件 | 用途 |
|---|---|
| `manifest.json` | 阶段（stage）、方向决策、flow 清单、代码路径、历史设计来源；`contract_overrides` 只在需要覆盖契约默认值时填（如 `usability_min_participants`），不写则用契约默认值 |
| `BRIEF.md` | 问题、目标用户、成功指标、约束 |
| `DESIGN.md` | 设计原则与组件/状态规范 |
| `tokens.css` | **唯一** token 源 |
| `screens/<flow>.op` | OpenPencil 高保真（UI 真源） |
| `prototypes/<flow>/` | OpenDesign 原型（只用于验证） |
| `exports/<flow>/` | `design export` 生成的评审截图 + `export.json` |
| `handoff.json` | 每个 flow 的交付状态与人工评审 |

flow 示例（写入 `manifest.flows`）：

```json
{ "id": "lead-workspace", "name": "线索工作台", "op": "design/screens/lead-workspace.op",
  "prototype": "design/prototypes/lead-workspace/index.html",
  "usability": { "participants": 5, "findings": "design/research/lead-workspace.md" } }
```

`usability.participants` 低于契约默认值时，`doctor` 会失败；契约默认值（≥5 人）可用 `manifest.contract_overrides.usability_min_participants` 显式覆盖，覆盖后仍要求 `usability.findings` 指向一份真实记录。

handoff 记录示例：`{"flows": {"lead-workspace": {"status": "ready", "codegen": "design/codegen/lead-workspace", "review": {"by": "人名", "verdict": "approved", "at": "2026-10-28"}}}}`

检查：`.design-workflow/bin/design doctor`。
