# WeSlack DESIGN.md — Silicon Valley Cognitive Desktop System

Token source: `design/tokens.css`. Static style & anti-slop rules are enforced by `scripts/lint-invariants.mjs` and `.design-workflow/bin/design doctor --strict`.

## 设计原则
- **Linear / Raycast / Apple macOS HIG 桌面克制美学**：单焦点双栏（左侧下沉式 `#频道` 导航栏 + 右侧抬升式跨会话对话检视器），零营销横幅、零紫蓝 AI 霓虹、零 Emoji、零装饰性渐变。
- **键盘优先与信息密度**：支持 `⌘K` 跨群/频道速查与 `⌘1..⌘7` 视图瞬切；默认收起低频表单（如「+ 添加锚点」与「原始微信会话抽屉」），确保首屏即见真实客户商机与待分诊线索。
- **诚实数据流向披露**：顶栏内嵌紧凑型隐私与模型路由胶囊（本地离线引擎直出或远程脱敏域名如实披露）。

## 色彩
- 唯一事实源：`design/tokens.css`（Light/Dark 双模 `light-dark()` + `@media (prefers-color-scheme: dark)` 兜底）。
- **中性基底**：Canvas `#f6f7f8` / `#111315`、Elevated Surface `#ffffff` / `#181b1e`、Recessed Sidebar `#eef1f3` / `#21262b`、Ink `#14171a` / `#f1f3f5`、Muted `#525960` / `#9aa2ab`。
- **单一品牌强调色（WeChat 生态翡翠绿）**：Brand Mark `#07c160` / `#22d376`、Action Accent `#058843` / `#22d376`（填充按钮对比度 ≥ 4.5:1）；语义色仅限危险 `#c92a2a` 与幕后底牌琥珀 `#b35c00`。

## 字体
- 严格 ≤ 2 字体族：`--font-sans`（PingFang SC / SF Pro 系统无衬线）与 `--font-mono`（SF Mono 等宽，强制用于时间戳、域名、`⌘K` 快捷键与 `tabular-nums` 计数）。
- 4 档字号（`12px / 13px / 15px / 18px`），标题紧凑负字距 `-0.02em`，正文行高 `1.56`。

## 间距
- 严格遵循 `4px / 8px` 节奏（`--space-0-5` 至 `--space-8`），左侧 `#频道` 导航栏固定 `236px`，桌面最大内容宽 `1180px`；窄屏（`< 1024px`）自动折叠为顶部频道栏与单列流。

## 组件
- **统一顶栏与细线标签条**：自绘几何矢量品牌徽标 `<BrandLogoMark />` + 守护状态徽章 + 内联隐私胶囊 + 紧凑动作区。
- **三档同心圆角**：`4px`（按钮/输入框/内嵌块）、`8px`（分段槽/提案卡）、`14px`（主卡片/原生 `<dialog>` 模态框）。
- **单箭头下拉框**：所有 `<select>` 强制使用 `.select-wrap` + `.select-control` + 单一 `<IconChevronDown>`。
- **双泳道话轮卡**：`对客台面`（翡翠绿左轨）与 `幕后底牌`（琥珀左轨）直观区分对外承诺与内部沟通。

## 状态
- 完整覆盖 `empty / loading / error / success` 四态：加载态采用结构化骨架条（禁止孤立旋转圈），报错态展示结构化错误码与一键自愈动作。

## 可访问性
- 全界面满足 WCAG AA 对比度（≥ 4.5:1）、2px 高可见键盘焦点环（`:focus-visible`）、`:user-invalid` 表单语义同步、`prefers-reduced-motion` 动效降级与 `44px` 移动端触控安全目标。
