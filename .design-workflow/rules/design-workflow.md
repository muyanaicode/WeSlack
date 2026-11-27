# 设计工作流（design-workflow）

做 UI / 产品设计 / 原型 / 视觉评审时适用。仓库内规则以该仓 `.design-workflow/` 锁定版本为准。

## 铁律

- **repo-first**：上下文与产物只在仓库 `design/`；不写进 OpenDesign/OpenPencil 的应用数据、厂商私有目录或 /tmp。
- **唯一 token 源**：`design/tokens.css`。实现代码引用 CSS 变量，不写裸色值；OpenPencil 变量、OpenDesign 设计系统都从它同步，不另维护。
- **UI 真源是 `design/screens/*.op`**（OpenPencil）。OpenDesign HTML 原型只用于方向探索与可用性测试，永不进入生产代码。
- **人工门禁**：方向选定（`manifest.direction.decided_by`）与交付评审（`handoff.flows.<id>.review`）必须是人；智能体不得代填。
- 不跳阶段：只有 `design doctor` 在当前阶段通过后，才把 `manifest.stage` 推进一级。

## 阶段与门禁（累积生效）

| stage | 产出 | 门禁 |
|---|---|---|
| bootstrap | `design/BRIEF.md`：问题、用户、成功指标 | 契约文件齐全 |
| direction | OpenDesign 生成 2–3 个方向，人选定 | direction_chosen |
| system | tokens.css + DESIGN.md | tokens_complete, design_md_complete |
| hifi | OpenPencil 高保真 `.op` | flows_defined, breakpoints_covered（1440/1024/390）, states_covered（empty/loading/error/success） |
| validate | 可交互原型 + 可用性记录（默认 ≥5 人，见「仓库级契约覆盖」） | prototype_present, usability_recorded |
| handoff | headless 截图 + codegen + 人工评审 | exports_fresh, handoff_complete |
| build | 实现引用 tokens | no_raw_hex（`manifest.code.paths`） |

## 工具分工

- **OpenDesign**（仅 Mac）：方向发散、可测原型。产物导出到 `design/prototypes/<flow>/` 并提交；云端不依赖它。
- **OpenPencil**：高保真、变量/组件、codegen。`design op ...` 调用 CLI（自动避开 1Password 的 `op`）；`design op start --headless --file <op>` 启动无窗口 MCP（`/mcp`）。
- **云端 / CI**：clone 仓库即可跑 `.design-workflow/bin/design doctor --strict`；导出截图需 Linux 版 op-cli（`OPENPENCIL_OP`）+ 桌面二进制（`OPENPENCIL_DESKTOP_BIN` 指向 `openpencil-desktop`，与 op 同目录会自动探测；op-cli 单独无法起 headless 服务）+ 一致的中文字体。

## 命令

- `design init --repo <repo> --code <代码目录> --agents-md`：建契约、vendored 工作流、写 AGENTS.md 指针块（幂等，不覆盖已有文件）
- `design doctor [--strict] [--json]`：当前阶段失败=错误，下一阶段=警告，no_raw_hex 始终显示基线
- `design export --flow <id>`：headless 导出并写 `export.json`（含 .op 指纹，改 .op 后截图自动判定过期）
- `design sync`：升级 vendored 副本；改工作流本身必须回到 `~/infra/design-workflow`

## 仓库级契约覆盖

契约默认值写在 `workflow.json` 的 `contract` 里；个别仓库可以按自己的事实覆盖其中**被允许覆盖**的键，写在 `design/manifest.json`：

```json
"contract_overrides": { "usability_min_participants": 0 }
```

- 可覆盖的键由 `workflow.json` 的 `contract.overridable_keys` 列出（当前只有 `usability_min_participants`）；不在名单里的键写了会在 `doctor` 直接报错，不静默忽略。
- **不写 `contract_overrides` 的仓库行为完全不变**：`usability_min_participants` 仍是 5，仍要求真人参与者数 + findings 记录。
- 覆盖为 0 时，`usability_recorded` 只要求「有一份真实的 findings 文件」，且文件不得为空——不得以空文件充数，也不得伪造真人记录。
- 覆盖是**显式声明**：谁覆盖、为什么覆盖，必须在仓内文档（`design/README.md`）写清依据。
