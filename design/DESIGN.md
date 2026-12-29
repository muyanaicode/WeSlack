# WeSlack DESIGN.md — Dieter Rams × Linear Ceramic Desktop System

Token source: `design/tokens.css`. Static style & anti-slop rules are enforced by `scripts/lint-invariants.mjs` and `.design-workflow/bin/design doctor --strict`.

## 设计原则
- **Dieter Rams 哑光陶瓷铝 + 悬浮瓷白面板美学**：窗口底板下沉为冷静的哑光陶瓷灰（`#e6e8ec` / `#0c0e11`），核心功能面以瓷白悬浮卡片（`#fcfcfd` / `#1f2329`）配 1px 顶部镜面内高光与柔和环境阴影自然浮起；零营销横幅、零紫蓝 AI 霓虹、零 Emoji、零渐变。
- **平静个人分身架构（今日分身 / 分身大脑 / 微信档案）**：收敛为 3 个克制主分区（`⌘1..⌘3`），支持 `⌘K` 全局速查与 `⌘\` 440px 贴边伴侣 / 1180px 深度工作台瞬切。
- **诚实数据流向披露**：顶栏保留低调呼吸绿点与数据去向胶囊，本机离线或脱敏路由全程透明。

## 色彩
- 唯一事实源：`design/tokens.css`（Light/Dark 双模 `light-dark()` + `@media (prefers-color-scheme: dark)` 兜底）。
- **材质层次**：Ceramic Canvas `#e6e8ec` / `#0c0e11`、Recessed Pane `#f2f3f6` / `#181b20`、Floating Porcelain `#fcfcfd` / `#1f2329`、Hairline Border `rgba(26,26,26,0.08)` / `rgba(255,255,255,0.08)`。
- **4 阶墨色**：Primary `#16181c` / `#f0f2f5`、Secondary `#434850` / `#b6bcc6`、Tertiary `#5c6068` / `#969ca6`、Whisper `#868b94` / `#6c727d`。
- **手术级翡翠绿强调色**：Brand Mark `#07c160` / `#22d376`、Action Accent `#057a3c` / `#22d376`（填充按钮对比度 ≥ 4.5:1），严格克制用于呼吸在线点、唯一主按钮与核心变更标记；语义色仅限危险 `#c92a2a` 与提醒琥珀 `#b35c00`。

## 字体
- 严格 ≤ 2 字体族：`--font-sans`（PingFang SC / SF Pro 系统无衬线）与 `--font-mono`（SF Mono 等宽，用于时间戳、`⌘K` 快捷键与 `tabular-nums` 计数）。
- 4 档字号（`12px / 13px / 15px / 18px`），标题紧凑负字距 `-0.02em`，正文行高 `1.56`。

## 间距
- 严格遵循 `4px / 8px` 节奏（`--space-0-5` 至 `--space-12`），桌面工作台最大宽 `1180px`（主次比例 `1.45fr / 1fr`），440px 贴边态为单列无遮挡平静流。

## 组件
- **浮雕顶栏与瓷白主卡片**：自绘几何矢量品牌徽标 `<BrandLogoMark />` + 2.4s 平静呼吸状态点 + 三档同心圆角（`6px / 12px / 18px`，渐进增强 `corner-shape: squircle`）+ 多层物理斜角阴影（`--shadow-bevel-nav` / `--shadow-card` / `--shadow-keycap-accent`）。
- **单箭头下拉框**：所有 `<select>` 强制使用 `.select-wrap` + `.select-control` + 单一 `<IconChevronDown>`。
- **活体大脑与自然语言变更回执**：`BrainDiffCard` 以翡翠绿左轨标识刚自动落盘的记忆/规则改动，支持 1 键撤销；`LivingBrainView` 用原生 `<progress>` 呈现字数预算。

## 状态
- 完整覆盖 `empty / loading / error / success` 四态：加载态采用结构化骨架条（禁止孤立旋转圈），清空态呈现平静值守条，报错态展示人话恢复指引。

## 可访问性
- 全界面满足 WCAG AA 对比度（≥ 4.5:1）、2px 高可见键盘焦点环（`:focus-visible`）、`:user-invalid` 表单语义同步、`prefers-reduced-motion` 自动停用呼吸与位移动效、支持键盘方向键切换分区标签。
