# WeSlack — 一线暗数据清洗底座与桌面只读认知副驾驶

[![License: MIT](https://img.shields.io/badge/License-MIT-058843.svg)](./LICENSE)
[![CI](https://github.com/muyanaicode/WeSlack/actions/workflows/ci.yml/badge.svg)](https://github.com/muyanaicode/WeSlack/actions/workflows/ci.yml)

**WeSlack** 不只是一个「群聊降噪小工具」——它是**企业 AI 落地前的一线非结构化事实清洗哨所**，也是物理吸附在桌面通讯窗口旁的**旁路式只读认知副驾驶（Read-Only Cognitive Sidecar）**。

在制造业、科技与 SaaS、全球贸易、专业服务与猎头等真实业务中，企业即便买齐了 ERP 与 CRM，真正的大客户推进、口头语音承诺、手机备忘录、反复拉扯的多版本报价单（如“最终版 / 最终审核版 / 最终确认版加日期”）以及无接口老系统的审批补丁，仍全部躺在个人微信与碎片文本里。底层数据断裂、过期或版本混乱时，直接接入大模型只会算出更高置信度的错误报价。**WeSlack 严守零写入、零注入、原始库本机驻留红线，先把散落在一线的暗数据清洗为带定版数字、拍板依据、阻塞根因与冲突风险的结构化台账，再安全流转至飞书、Notion 或企业工作台。**

![WeSlack 贴边认知副驾驶界面](./docs/evidence/screenshots/success-1440.png)

---

## 三条绝对安全与合规红线

微信生产力工具的核心前提是**账号零风险、隐私可审计**。WeSlack 从架构底层恪守三条红线（详见 [ADR-001 ~ ADR-005](./docs/ADR/ADR-001-to-005.md)）：

1. **严禁模拟写入**：绝不向微信发送自动回复、不自动加人拉群、不回写或篡改微信本地数据库。
2. **严禁界面劫持与逆向捆绑**：仓库与安装包不包含任何 DLL 注入、进程内存扫描（`ReadProcessMemory`）、调试器挂载或密钥提取代码；宿主与本地只读数据源物理隔离，并提供零侵入屏幕视觉 OCR 模式与标准 MCP 只读接入。
3. **严禁原始聊天记录上云**：微信原始库与未授权私聊 **100% 驻留本机**（默认全部会话 `whitelisted = false`，显式勾选白名单的工作群才建立索引；macOS 本地缓存目录强制 `0700`、配置文件强制 `0600` 权限）。

---

## 核心能力一览

| 模块 | 工程实现 | 实测表现 |
| --- | --- | --- |
| **桌面窗口贴边伴随** | `Tauri 2.0` 宿主；macOS `System Events` 只读窗口几何跟随，Windows `SetWinEventHook` 条件编译封装 + UIPI 权限隔离检测 | 微信移动/最小化同步跟随，右侧空间不足自动翻转左侧 |
| **24 小时话题聚类流** | 按白名单工作群自动折叠过去 24 小时碎片发言为 3–5 张结构化结论卡（主题、结论、参与人、待拍板事项），点击卡片按需展开原话上下文 | 支持三槽位模型切换（本机离线 / 自有 API Key / Cloud 托管）并兼容推理模型 `<think>` 剥离与无 JSON 模式重试 |
| **粘贴深析与事实定版台账** | 直接粘贴任意微信群议价记录、语音转写、手机备忘或审批导出，提取 `facts`（精确金额/版本/日期）、`decisions`（决策+依据）、`problems`（卡点+根因）、`risks`（冲突预警）、`todos` 与仅人工复制的回复草稿 | 写入本地 SQLite 归档，支持多词检索与一键转入行动待办推送飞书 / Notion |
| **三槽位模型与数据流向披露** | 支持「本机离线处理」「自有 OpenAI 兼容 API Key」「WeSlack Cloud 托管网关」三选一；密钥以 `0600` 权限保存在仓库外 `~/.weslack/config.json`，前端永不回读明文 | 顶栏实时如实声明数据驻留本机还是脱敏发往具体主机域名，杜绝虚假隐私声明 |
| **行动项与报价承诺提取** | 自动检出报价金额（FOB/CIF/币种）、时间节点、交付承诺与 `@我` 提及，生成可单键勾选、就地修订与误报删除的本地待办 | SQLite 实时持久化，零漏单追踪 |
| **飞书多维表格 / Notion 桥接** | 内置标准 JSON 字段映射器，支持本地映射核验预览与 HTTPS Webhook 实时推送回执 | 本地回环实测 `HTTP 200` 毫秒级投递 |
| **本地中文混合检索引擎** | 单文件 SQLite WAL + Rust `jieba-rs` 中文分词 FTS5 BM25 + `f32` 余弦向量检索 + `RRF(k=60)` 倒数排序融合 + 向量维度锁 | 2,000 条群聊语料冷启动混合检索 `7.87 ms`，常驻热查询 **`0.68 ms`** |
| **标准只读 MCP 服务** | `weslack-cli` 原生内置 5 个只读 MCP 工具，可直接挂载至 Claude Desktop、Cursor、Antigravity 与 DeepSeek Harness（DSH） | 非白名单会话在 MCP 层同样强制拒绝读取 |

---

**多渠道只读源（不改写单渠道本质）**：微信仍走 `wechat-vault` / OCR 零侵入通道；Beeper/Matrix 会话走本机 `beeper-open` 的只读 API（`/v1/chats`、`/v1/chats/:id/messages`）。两者进入同一个 `RawChatMessage` 管线，继续沿用白名单 opt-in、PII 脱敏、Jieba FTS5 + 向量 RRF、话题聚类、行动项抽取与 5 工具只读 MCP。客户端不发消息、不回写任何渠道。

云端同步只上传脱敏后的话题/行动快照（对话标题、摘要、状态、计数），原始聊天、发送人、引用与向量永不离开本机。同步前需在用户确认视图预览。环境变量：`WESLACK_INSIGHT_URL`（ClawOps HTTPS 洞察入口）、`WESLACK_EDGE_TOKEN`（`pb_edge_` 令牌）、`WESLACK_EDGE_ACCOUNT_ID`（网关授权的 opaque 账号 ID）；缺任一即报「云端网关未配置」，不会静默回落。

---

## 系统架构

```mermaid
flowchart TB
  subgraph Sources["只读数据源层（物理隔离 · 默认拒绝未授权会话）"]
    V["本机只读快照 CLI (~/.local/bin/wechat-vault)"]
    O["零侵入屏幕视觉 OCR 去重通道"]
    S["本地只读暂存目录 (.weslack-data/staging)"]
  end

  subgraph Core["Rust 核心引擎 (crates/weslack-core)"]
    D["优雅降级清洗器<br/>(语音/引用/合并转发/加密图片)"]
    J["SQLite WAL + jieba-rs FTS5 + 向量 RRF(k=60)"]
    C["出站 PII 脱敏 + 话题聚类与待办抽取"]
  end

  subgraph Surfaces["交互与生态出口"]
    UI["Tauri 2.0 桌面贴边检视器 (React 19)"]
    MCP["5 工具标准只读 MCP Server (weslack-cli)"]
    WH["飞书多维表格 / Notion 连接器"]
  end

  Sources --> D --> J
  J --> C --> UI
  J --> MCP
  C --> WH
```

---

## 快速开始（开源自托管）

### 环境要求
- **Rust**：`1.80+`（含 `cargo`，SQLite 已内置 `bundled` 编译，无需系统额外安装）
- **Node.js**：`20+`（含 `npm`）

### 1. 克隆仓库并运行全量测试与性能基准

```bash
git clone https://github.com/muyanaicode/WeSlack.git
cd WeSlack

# 运行 Rust 核心单测（白名单隔离、四类降级、RRF 混合检索、0700/0600 权限、Webhook 回环）
cargo test --workspace

# 运行 2,000 条中文群聊语料混合检索基准测试
cargo run --release -p weslack-cli -- bench --count 2000
```

### 2. 启动侧边栏工作台预览（或桌面贴边宿主）

```bash
npm install
npm run build
cargo build --release -p weslack-cli

# 方式 A：启动本地 Web + Rust RPC 预览服务（默认 http://127.0.0.1:4173）
npm run preview:sidecar

# 方式 B：检查或启动 Tauri 2.0 原生桌面贴边侧边栏（需先完成 npm run build）
cargo check --manifest-path src-tauri/Cargo.toml
```

### 3. 作为只读 MCP 工具接入 Claude Desktop / Cursor / DSH

构建 `target/release/weslack-cli` 后，既可在命令行直接调试，也可通过 `mcp-stdio` 标准输入输出协议挂载至桌面智能体（包含 `get_recent_sessions`、`get_chat_history`、`search_messages`、`get_contacts`、`get_new_messages`）：

```bash
# 查看 5 个只读 MCP 工具 Schema
./target/release/weslack-cli mcp-tools

# 命令行直接测试受白名单保护的跨群混合检索
./target/release/weslack-cli mcp-call search_messages '{"query":"宁波港不锈钢铰链FOB报价","top_k":5}'
```

在 Claude Desktop / Cursor / DeepSeek Harness 中挂载 `mcpServers`：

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

---

## 开源与云托管（先免费用透，再谈付费）

WeSlack 遵循**「单机核心永久开源不阉割，托管省心与跨端团队协同才收费」**的双轨模式（完整商业逻辑与单元经济模型见 [docs/BUSINESS-MODEL.md](./docs/BUSINESS-MODEL.md)，实时档位定义唯一事实源见 [src/catalog/plans.json](./src/catalog/plans.json)）：

| 维度 | Community 开源自托管版（本仓库） | WeSlack Cloud Managed（云托管订阅） |
| --- | --- | --- |
| **许可与费用** | **MIT 开源 · 永久免费** | 个人版 **Cloud Pro** / 团队版 **Cloud Team** / 企业私有化（支持内测席位预约） |
| **微信原始聊天数据** | **100% 留存本机** | **100% 留存本机**（云端绝不上传或存储原始微信 `.db`） |
| **大模型与语义向量** | 自备 OpenAI / DeepSeek API Key（BYO-Key） | **免配置职场专调模型与高维向量托管网关**（本地脱敏后流式推理，服务端零留存） |
| **多设备与手机端查看** | 仅桌面本地使用 | **端到端加密（AES-256-GCM）跨设备待办卡片同步** + 手机每日晨报 |
| **外部连接器与行业包** | 手动填写飞书 / Notion 单向 Webhook | **官方 OAuth 一键双向同步** + 外贸（FOB/船期）、猎头（薪资/到岗期）、咨询三大行业提取包 |
| **团队协作与管理** | 单兵个人使用 | **逐卡片显式点选发布「团队共享商机/候选人看板」**（主管跟进交期而不窥探员工私聊）+ 共享配额与权限审计 |

> 在应用内打开「**设置**」或「**帮助**」→ 点击「**查看开源与云托管方案**」，即可查看完整档位说明或提交内测预约（默认纯静态无打扰，预约渠道可在 `src/catalog/plans.json` 配置私有接口或回退 GitHub Issues）。

---

## 仓库目录与文档索引

```text
WeSlack/
├── crates/
│   ├── weslack-core/       # Rust 核心库：只读快照适配、SQLite Jieba+向量 RRF、PII 脱敏、聚类与待办、MCP、窗口贴边规划
│   └── weslack-cli/        # CLI、RPC 守护桥接与 5 工具只读 MCP 入口
├── src/                    # React 19 + TypeScript 侧边栏前端（严格引用 design/tokens.css）
│   └── catalog/plans.json  # 开源与 Cloud Managed 档位配置唯一事实源
├── src-tauri/              # Tauri 2.0 跨平台桌面宿主
├── design/                 # 设计系统契约（tokens.css、OpenPencil .op 真源、状态矩阵）
├── docs/
│   ├── PRD.md              # 产品需求与优雅降级边界
│   ├── BUSINESS-MODEL.md   # 开源引流与 Cloud Managed 付费商业模式规划
│   ├── ADR/                # 核心架构决策记录（ADR-001 ~ ADR-005）
│   └── help/{zh,en}/       # 中英双语自助排障手册
└── tests/                  # 前端到 Rust CLI 端到端桥接测试
```

---

## 社区与同门生态

- **出品：沐言 AI**
- **同门开源加密账套库**：[OPC Vault](https://github.com/muyanaicode/opc-vault) —— 面向一人公司（OPC）与小微企业主的本地优先 AES-256-GCM 企业主体与财税账套金库，与 WeSlack 组合打通「微信客情承诺 → 待办履约 → 财税账套管理」闭环。
- **OPC 创业资源导航**：[boyue.ai](https://boyue.ai)（预览：https://muyanaicode.github.io/vibenavi/）

## License

[MIT](./LICENSE)
