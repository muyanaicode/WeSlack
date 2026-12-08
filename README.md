# WeSlack — 把一线暗数据变成可执行事实的桌面只读认知副驾驶

[![License: MIT](https://img.shields.io/badge/License-MIT-058843.svg)](./LICENSE)
[![CI](https://github.com/muyanaicode/WeSlack/actions/workflows/ci.yml/badge.svg)](https://github.com/muyanaicode/WeSlack/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/muyanaicode/WeSlack)](https://github.com/muyanaicode/WeSlack/releases)

**WeSlack 是企业把 AI 真正用起来之前，必须先修好的那一段数据地基。**

ERP 与 CRM 之外，真正推动生意的信息——大客户的口头承诺、多版本报价的最终定版、卡在谁的审批、哪个渠道在串线、家人和客户混在同一个微信——至今仍散落在个人微信、语音转写和手机备忘录里。底层事实断裂、过期、冲突时，直接喂给大模型，只会得到更高置信度的错误答案。

WeSlack 以**零写入、零注入、原始数据本机驻留**为红线，在微信窗口旁横向常驻，把跨群、跨客户的碎片消息自动还原成**可追溯的事实台账、按客户拆清的虚拟频道、到点提醒的行动清单**，再安全流转到飞书、Notion、CRM 或你的智能体工作流。

> 愿景：让每一家做真实生意的公司，都拥有一层可信、可审计、随时可用的一线事实底座——AI 先读懂业务，再回答问题。

![WeSlack 桌面工作台](./docs/evidence/screenshots/success-1440.png)

---

## 为谁而做

| 用户 | 真实处境 | WeSlack 之后 |
| --- | --- | --- |
| **外贸 / 制造跟单** | 客户、货代、工厂、老板在十几个群同时压价，报价版本一天五改 | 每个客户一个 `#频道`，对客口径与幕后底牌分泳道呈现，定版金额与承诺一眼可查 |
| **猎头 / 专业服务** | 候选人与客户混聊，薪资、到岗期、意向变更散落各处 | 自动抽取关键节点与待办，未回复的承诺主动升级提醒，不漏单 |
| **SaaS / 渠道销售** | 同一客户由多人跟进，信息在不同人的微信里断裂 | 联系人角色标记与合作机会雷达，渠道合作伙伴单独建档，串线消息自动拆封 |
| **创始人 / 业务负责人** | 信息都在员工个人微信里，管理者既看不到也不该看 | 只读旁路 + 本机优先：团队共享的是结论与台账，不是员工的私聊记录 |

---

## 打开之后，你会得到什么

- **跨微信虚拟频道**：把多个群、多个联系人里属于同一个客户的消息，自动归位到一个 `#频道`；未建档企业先进「待归属收件箱」，由你一键建档，绝不静默替你建频道。
- **多客户串线拆封**：同一群人里同时谈几个客户？按实体互斥、静默断点与通话切题自动拆话轮，拆错了可一键撤销。
- **主动简报**：五档关系圈自动分层，家人私密内容本机硬隔离；关注的人有新动向、合作机会出现、对客承诺超时未回，都会在合适的时间提醒你。
- **随手资料库**：客户发来的报价单、合同、产品图自动归档，按语义检索，一键装填到剪贴板。
- **粘贴深析台账**：任何一段议价记录或语音转写，直接粘贴，得到定版金额、拍板依据、卡点根因、冲突风险与待办；可一键生成 CRM 报价事件。
- **本地中文混合检索**：jieba 分词 + 向量融合，2000 条语料冷启动约 8ms，常驻热查询不到 1ms，全程不离开本机。

---

## 三条绝对红线

1. **不写微信**：不自动回复、不加人、不拉群、不回写或篡改微信本地数据库。
2. **不劫持界面**：无 DLL 注入、无进程内存扫描、无调试器挂载；只读快照 + 零侵入屏幕视觉通道 + 标准只读 MCP 接入。
3. **原始聊天不上云**：默认全部会话不参与索引，显式勾选的工作群才建立本地索引；本地缓存 `0700`、配置 `0600`；同步到云端的只有脱敏后的话题与行动快照，且在预览确认后才发送。

---

## 核心能力

| 能力 | 说明 |
| --- | --- |
| **原生桌面客户端** | macOS Universal 应用（Apple Silicon / Intel），菜单栏常驻、关窗不退出、开机自启、内置后台守护 |
| **虚拟频道工作台** | 跨群、跨联系人按客户归位；对客台面 / 幕后底牌双泳道；锚点增删与撤销 |
| **串线拆封引擎** | 实体互斥、静默断点、通话切题三切口；合并转发回吸与代词关联提案 |
| **主动简报与雷达** | 关系圈分层、关注订阅、合作机会、双向未回防漏单、晨晚报、免打扰时段 |
| **粘贴深析台账** | 事实定版、决策依据、问题根因、风险预警、待办与回复草稿；离线规则引擎兜底 |
| **三槽位模型** | 本机离线 / 自有 API Key / 云托管；密钥仓库外 `0600` 落盘，前端永不回读明文，顶栏实时披露数据流向 |
| **连接器** | 飞书多维表格、Notion 单向 Webhook；CRM 报价事件（脱敏、无原始聊天字段） |
| **本地混合检索** | SQLite WAL + jieba FTS5 BM25 + 向量余弦 + RRF 融合，毫秒级热查询 |
| **事件驱动本地智能体** | 白名单会话中的业务事件自动生成待批准提案；批准后由本机智能体自主执行，产出文件并要求确认不可逆动作 |
| **全量降噪** | 一键把全部会话纳入只读清洗（自动跳过家人私密与黑名单），不全量触达原始正文之外的任何地方 |
| **只读 MCP 服务** | 5 个只读工具，可挂载 Claude Desktop、Cursor、DeepSeek Harness 等任何 MCP 客户端 |
| **中英双语** | 界面与帮助文档双语对齐，四态（空 / 加载 / 错误 / 成功）完整 |

---

## 系统架构

```mermaid
flowchart TB
  subgraph Sources["只读数据源（默认拒绝未授权会话）"]
    V["本机只读快照"]
    O["零侵入屏幕视觉通道"]
    B["Beeper / Matrix 只读 API"]
  end

  subgraph Core["Rust 核心引擎"]
    D["优雅降级清洗"]
    J["SQLite WAL + 中文分词 + 向量融合检索"]
    C["话题聚类 · 行动项 · 频道拆封 · 主动简报"]
  end

  subgraph Surfaces["交互与出口"]
    UI["Tauri 2.0 原生桌面工作台"]
    MCP["只读 MCP Server"]
    WH["飞书 / Notion / CRM 连接器"]
  end

  Sources --> D --> J
  J --> C --> UI
  J --> MCP
  C --> WH
```

---

## 快速开始

### 直接下载桌面客户端

- 前往 [Releases](https://github.com/muyanaicode/WeSlack/releases) 下载 `WeSlack-0.0.1-macos-universal.zip`
- **架构**：Universal 通用二进制，Apple Silicon（arm64）与 Intel（x86_64）均可原生运行
- **系统**：macOS 13.0 及以上
- 首次启动若被系统拦截（未做 Apple 公证），请右键 →「打开」，或将应用拖入「应用程序」后重试

### 从源码构建

环境要求：Rust 1.80+、Node.js 20+。

```bash
git clone https://github.com/muyanaicode/WeSlack.git
cd WeSlack

npm install
npm run build

# 运行 Rust 核心测试（白名单隔离、四类降级、混合检索、权限与回环推送）
cargo test --workspace

# 启动本地预览工作台（http://127.0.0.1:4173）
npm run preview:sidecar

# 打包原生 macOS 应用（如需 Intel 通用版，先安装目标并编译另一架构）
npm run bundle:macos -- --install
```

> 通用二进制：`rustup target add x86_64-apple-darwin` 后执行
> `cargo build --release --target x86_64-apple-darwin --manifest-path src-tauri/Cargo.toml --features tauri/custom-protocol`，
> 打包脚本会自动 `lipo` 合并为 Universal。

### 作为只读 MCP 工具接入你的智能体

```bash
./target/release/weslack-cli mcp-tools
./target/release/weslack-cli mcp-call search_messages '{"query":"宁波港不锈钢铰链FOB报价","top_k":5}'
```

```json
{
  "mcpServers": {
    "weslack-readonly": {
      "command": "/path/to/WeSlack/target/release/weslack-cli",
      "args": ["mcp-stdio", "--db", "/path/to/WeSlack/.weslack-data/weslack.db"]
    }
  }
}
```

非白名单会话在 MCP 层同样强制拒绝读取；客户端永不发送消息、不回写任何渠道。

---

## AI 开发工厂：Issue → PR

本仓库自带一个由智能体驱动的交付回路：维护者给 issue 打上 `ai-fix` 标签，工厂每 15 分钟拾取一条，在隔离克隆中由 Claude Code 修复，跑通 `npm test` 与 `npm run build` 后自动提交分支并开 PR（正文 `Closes #N`），等待人工评审合并。

```bash
# 单次运行（本地调试）
node scripts/issue-factory.mjs --dry-run
node scripts/issue-factory.mjs

# 安装常驻定时（macOS LaunchAgent，15 分钟一次）
node scripts/issue-factory.mjs --install
```

安全边界：只有被维护者打上 `ai-fix` 的 issue 才会进入处理；issue 正文被当作不可信数据处理，不能触发网络外发、CI 修改或密钥访问；修复未通过校验或产生空改动时自动打上 `ai-needs-human` 转人工；工厂永不自动合并。

---

## 开源与云托管

WeSlack 遵循「**单机核心永久开源不阉割，托管省心与跨端协同才收费**」的双轨模式。完整商业模型见 [docs/BUSINESS-MODEL.md](./docs/BUSINESS-MODEL.md)，档位唯一事实源见 [src/catalog/plans.json](./src/catalog/plans.json)。

| 维度 | Community（本仓库，MIT） | Cloud Managed |
| --- | --- | --- |
| 费用 | 永久免费 | 个人 / 团队 / 企业私有化（内测预约） |
| 原始聊天数据 | 100% 本机 | 100% 本机，云端不存原始库 |
| 模型 | 自备 Key 或本机离线 | 免配置托管模型与向量网关，服务端零留存 |
| 多设备 | 仅桌面 | 端到端加密跨设备同步 + 手机晨报 |
| 连接器 | 手动 Webhook | OAuth 双向同步 + 外贸 / 猎头 / 咨询行业包 |
| 团队 | 个人 | 显式点选的团队商机看板与权限审计 |

---

## 仓库结构

```text
WeSlack/
├── crates/
│   ├── weslack-core/       # 只读快照、检索、聚类、频道拆封、主动简报、MCP、窗口贴边
│   └── weslack-cli/        # CLI、常驻守护、只读 MCP 入口
├── src/                    # React 19 + TypeScript 工作台前端
├── src-tauri/              # Tauri 2.0 桌面宿主与 macOS 打包
├── design/                 # 设计系统契约（tokens、状态矩阵、评审导出）
├── docs/                   # PRD、商业模型、ADR、双语帮助
└── tests/                  # 前端到 Rust CLI 端到端测试
```

---

## 社区

- **出品**：沐言 AI
- **同门开源**：[OPC Vault](https://github.com/muyanaicode/opc-vault) —— 一人公司与小微企业的本地优先加密账套金库，与 WeSlack 打通「客情承诺 → 待办履约 → 财税账套」闭环。
- **资源导航**：[boyue.ai](https://boyue.ai)

## License

[MIT](./LICENSE)
