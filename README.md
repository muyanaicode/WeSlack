# WeSlack — 强绑定微信的本地优先 Personal Agent（个人智能体分身）

[![Website](https://img.shields.io/badge/官网与下载-weslack.paibaowork.com-058843.svg)](https://weslack.paibaowork.com)
[![WeSlack MCP server](https://glama.ai/mcp/servers/@muyanaicode/WeSlack/badge.svg)](https://glama.ai/mcp/servers/@muyanaicode/WeSlack)
[![License: MIT + No Claude](https://img.shields.io/badge/license-MIT%20%2B%20No%20Claude-058843.svg)](./LICENSE)
[![CI](https://github.com/muyanaicode/WeSlack/actions/workflows/ci.yml/badge.svg)](https://github.com/muyanaicode/WeSlack/actions/workflows/ci.yml)
[![Release](https://github.com/muyanaicode/WeSlack/releases)](https://github.com/muyanaicode/WeSlack/releases)

[![Indexed on TensorBlock MCP Index](https://mcp-index.tensorblock.co/v1/servers/github-muyanaicode-weslack-86c02826/badge.svg)](https://www.tensorblock.co/mcp/servers/github-muyanaicode-weslack-86c02826)

> **官网与一键体验**：[https://weslack.paibaowork.com](https://weslack.paibaowork.com) · [直接下载 macOS 客户端（v0.3.1 DMG）](https://weslack.paibaowork.com/download/macos)

**在中国，一个人的工作与生活 90% 锁死在本地微信里；不接微信的 Personal Agent 就是失忆聊天框。**

海外个人智能体可以直连 Gmail、Calendar、Slack 与 Notion API；而在中国，真正决定你每天要办什么事的上下文——客户交付与报价定版、渠道商机、会计催报税、房东通知腾房、合作方发来的合同文档、四十秒的微信语音、合并转发的十条记录、家人的嘱咐——全都沉淀在个人微信这一个超级数据孤岛里，且官方零 API。

WeSlack 严守**不写微信、不劫持进程、原始聊天不上云**三条绝对红线，在微信旁常驻运行，构成「**感知 → 记忆 → 执行 → 2 秒回传**」四步个人分身闭环：全模态只读吃透本机微信（文字、原生 V2 高清图、合同附件、合并转发深层展开、微信语音本机离线转写），沉淀持久的**人物与事项长期记忆档案**，按需唤醒本机常驻 ACP 智能体与本机技能生态把 95% 的活干完并停在人工确认步，最后把**纯人话建议回复 + 产出文件一键装进系统剪贴板**，你切回微信 `⌘V` 回车即闭环——零封号风险，同时守住真人社交分寸。

> 架构蓝图详见 [docs/ADR/ADR-006-personal-agent.md](./docs/ADR/ADR-006-personal-agent.md)。

![WeSlack 桌面工作台](./docs/evidence/screenshots/success-1440.png)

---

## 三层 Personal Agent 主界面

| 一级视图 | 快捷键 | 解决什么问题 |
| --- | --- | --- |
| **主分身**（常驻唯一主分身 + 今日聚焦 Top 7） | `⌘1` | 默认首页。左侧直连持久主分身对话（跨全微信只读检索 + 本机 `weslack-cli mcp-stdio` 工具链 + 自动习得主理人真实微信口吻，绝不用官方客服套话），右侧聚焦今日最多 7 条高价值待拍板事项（工作与生活同权、按会话归并、支持一键实库净化与微信「文件传输助手」随身遥控巡检）。 |
| **脉络账本**（对话脉络 / 行动待办 / 话题折叠） | `⌘2` | 把跨群、跨联系人的碎片对话按客户与事项自动拆清归位；后台静默完成近 48h 微信语音离线转写与图片 Apple Vision 识图并自动刷新待办，支持合并转发 `<recorditem>` 多层展开、行动待办同步飞书/Notion 与 24 小时话题聚类。 |
| **记忆账本**（人物与事项记忆 / 随手资料 / 粘贴深析 / 全局检索） | `⌘3` / `⌘K` | 维护干净持久的**人物画像**与**事项档案**（自动清洗伪人物噪声并 100% 保护手工备注与置顶，家人至亲启用本机硬隐私锁）；收纳随手资料弹药库、粘贴深析台账与毫秒级中文混合检索。 |

---

## 为谁而做

| 场景 | 真实处境 | 有了 WeSlack 分身之后 |
| --- | --- | --- |
| **创始人 / 业务主理人 / OPC** | 客户交付、财税报税、房东合同、渠道协同全混在一个微信里，每天靠脑子记 | 分身持续盯住微信里的承诺与截止期，调本机技能先整理好核对清单、方案与建议回复等你拍板 |
| **外贸 / 制造跟单 & 渠道销售** | 十几个群同时压价改版、合并转发里藏着竞品报价和附件、语音里交代关键规格 | 合并转发深层展开 + 语音本机离线转写 + `#频道` 对客台面/幕后底牌分泳道，人物长期记忆不丢口径 |
| **专业服务 / 顾问 / 猎头** | 候选人与客户偏好、薪资意向、框架合同散落各处 | 人物与事项长期记忆自动随对话注入智能体，审合同、出对比稿、跟进节点一气呵成 |
| **公私兼顾的个人效率用户** | 工作群与家人群同框，既不想漏掉家里人的事，又绝不能让私密内容外泄 | `家人与至亲` 启用本机硬隐私锁：绝不注入商业智能体上下文，绝不经外部 MCP、Webhook 或云端外发 |

---

## 三条绝对红线

1. **不写微信**：不模拟按键、不自动回复、不加人、不拉群、不回写或篡改微信本地数据库。所有回复与产出文件均经系统剪贴板交由你确认后亲自粘贴发送。
2. **不劫持界面**：无 DLL 注入、无进程内存扫描、无调试器挂载；只读快照 + 零侵入屏幕视觉通道 + 标准只读 MCP 接入。
3. **原始聊天不上云**：默认全部会话不参与索引，显式授权的白名单会话才建立本地索引；本地缓存目录 `0700`、配置文件 `0600`；语音离线解码转写与混合检索全部在本机完成，外部模型调用经顶栏实时披露数据流向并先做本地脱敏。

---

## 核心能力

| 能力 | 说明 |
| --- | --- |
| **全模态只读微信生态感知** | 文字、引用 `<refermsg>`、合并转发 `<recorditem>` 深解包、小程序/公众号/视频号/转账/定位/名片富卡片解析、V2 高清图解密 + Apple Vision 端侧离线识图、附件入箱、SILK v3 语音离线转写（SenseVoice / MLX Whisper / Whisper.cpp / Apple Speech）、微信收藏夹一键导入与非家人联系人朋友圈动态信号 |
| **分身主理人人设 & 长期记忆** | 可设定主理人身份、微信回复口吻与边界红线；自动合成人物与事项长期记忆（检测多版本金额/日期口径冲突、永久保留人工备注与置顶、`家人与至亲` 强制本机隐私硬锁），支持一键生成「今日分身简报」 |
| **免云端本地智能体直推与离线推理** | 无需配置云端 API Key，可直接复用本机已安装的 Claude Code / Kimi Code / Codex / Gemini CLI / OpenCode / Antigravity CLI 完成话题折叠与粘贴深析（出站前自动脱敏）；亦支持 Apple Silicon 原生 `llama-server` 离线权重管理与 7 路常驻 ACP 自主派单 |
| **双模式工作台与 2 秒回传 / 软硬一体演进** | 支持 `440px` 微信贴边伴侣窄栏与 `1180px` 宽屏工作台（`⌘\`）瞬切、`0ms` 全局 `⌘K` 指令盘、统一「待你拍板」流（`j/k` + `⌘⏎` + `E` / `⌘Z` 撤销）；一键组合回传（建议回复 + 访达文件 + 唤起微信），并内置 macOS 窗口标题 Apple Vision OCR 防错群互锁与 ESP32-S3 USB HID 外设演练协议（`scripts/esp32s3-pod/`） |
| **跨微信虚拟 `#频道` 与串线拆封** | 专群直通 + 多客户枢纽三切口拆封（实体互斥 / 静默断点 / 通话切题）、待归属收件箱人工确认建档、单句拆话轮与一键撤销 |
| **五档关系圈与主动简报** | 家人与至亲、接单与客户服务、商机跟进、好友人脉、社群机会雷达；双向未回防漏单 SLA、自然语言定时提醒、抗合盖风暴折叠与晨晚报 |
| **本地混合检索与粘贴深析** | SQLite WAL + `jieba-rs` FTS5 BM25 + 向量余弦 RRF 融合（毫秒级热查询）；粘贴深析提取定版事实、拍板依据、风险与待办，一键沉淀入长期记忆 |
| **三槽位模型与连接器** | 本机离线 / 自有 API Key / 云托管；密钥仓库外落盘，前端永不回读明文；支持飞书多维表格、Notion 与脱敏 CRM 报价连接器 |
| **6 个标准只读 MCP 工具** | `get_recent_sessions`、`get_chat_history`、`search_messages`、`get_contacts`、`get_new_messages`、`get_memory_profiles`（默认硬锁不暴露家人私密记忆），可接入 Claude Desktop、Cursor 等任意 MCP 客户端 |
| **原生桌面客户端** | macOS Universal 原生应用（Tauri 2.0），菜单栏常驻、关窗后台守护、开机自启与中英双语界面 |

---

## 系统架构

```mermaid
flowchart TB
  subgraph Perceive["1. 全模态只读感知（白名单 opt-in）"]
    V["本机只读快照 · 合并转发深解包 · 引用还原"]
    M["V2 高清图解密 · 离线语音 SILK→ASR · 附件入箱"]
    O["屏幕视觉 OCR · Beeper / Matrix 只读源"]
  end

  subgraph Remember["2. 本地记忆与检索底座（SQLite WAL 0700）"]
    J["jieba FTS5 + 向量 RRF 毫秒检索"]
    MEM["人物 & 事项长期记忆（家人硬隐私锁）"]
    CH["虚拟 #频道拆封 · 五档关系圈主动事件"]
  end

  subgraph Act["3. 本机分身执行与技能生态"]
    ACP["常驻 ACP 智能体（Claude / Kimi / Codex / Gemini）"]
    SK["本机技能自动发现与工作区绑定"]
  end

  subgraph Handoff["4. 2 秒回传闭环（零自动写微信）"]
    UI["三层桌面工作台（分身 / #频道 / 记忆与资料）"]
    CLIP["建议回复 + POSIX file 剪贴板一键回传"]
    MCP["6 工具只读 MCP · 飞书 / Notion / CRM 连接器"]
  end

  Perceive --> Remember --> Act --> Handoff
  Remember --> UI
  Remember --> MCP
```

---

## 快速开始

### 直接下载桌面客户端

- 前往官网 **[https://weslack.paibaowork.com](https://weslack.paibaowork.com)** 或 [GitHub Releases](https://github.com/muyanaicode/WeSlack/releases) 下载 `WeSlack-0.3.1-macos-universal.dmg`（Universal 双架构 DMG 镜像，双击打开后将 `WeSlack.app` 拖入 `Applications` 即可）
- **系统要求**：macOS 13.0 及以上（原生 Universal 双架构：同时支持 Apple Silicon 与 Intel Mac）
- 首次启动若被系统拦截（未做 Apple 公证），请右键 →「打开」，或将应用拖入「应用程序」后重试

### 从源码构建

环境要求：Rust 1.80+、Node.js 20+。

```bash
git clone https://github.com/muyanaicode/WeSlack.git
cd WeSlack

npm install
npm run build

# 运行全量 Rust 单元测试、红线不变量与 Personal Agent 集成测试
cargo test --workspace

# 运行不变量自检、TypeScript 校验与端到端 RPC 测试
npm test

# 启动本地预览工作台（http://127.0.0.1:4173）
npm run preview:sidecar

# 打包并安装原生 macOS 应用至 /Applications/WeSlack.app
npm run bundle:macos -- --install
```

### 作为只读 MCP 记忆底座接入外部智能体

```bash
./target/release/weslack-cli mcp-tools
./target/release/weslack-cli mcp-call get_memory_profiles '{"kind":"person","limit":10}'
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

非白名单会话与 `家人与至亲` 长期记忆在 MCP 层同样强制隔离；客户端永不发送消息、不回写任何微信数据库。

---

## 开源与云托管

WeSlack 遵循「**单机 Personal Agent 核心永久 MIT 开源不阉割，托管省心与跨端协同才收费**」的双轨模式。完整档位与价格以 [src/catalog/plans.json](./src/catalog/plans.json) 为唯一事实源。

| 维度 | Community（本仓库，MIT） | Cloud Managed |
| --- | --- | --- |
| 费用 | 永久免费 | 个人 / 团队 / 企业私有化（内测预约） |
| 原始聊天与语音 | 100% 本机 | 100% 本机，云端不存原始库 |
| 模型与执行 | 自备 Key / 本机离线 / 本机 ACP 执行器 | 免配置脱敏托管模型与高维向量网关，服务端零留存 |
| 多设备 | 仅桌面 | 端到端加密跨设备同步结构化待办、记忆卡片与手机晨报 |
| 连接器与技能包 | 手动 Webhook + 本机技能目录 | OAuth 双向同步 + 外贸 / 猎头 / 财税咨询行业包 |
| 团队协同 | 个人 | 显式点选的团队商机看板与权限审计 |

---

## 仓库结构

```text
WeSlack/
├── crates/
│   ├── weslack-core/       # 全模态只读感知、XML/语音离线处理、长期记忆、技能发现、ACP 分身、2秒回传、MCP
│   └── weslack-cli/        # CLI、常驻守护、rpc-stdio 与 6 工具只读 MCP 入口
├── src/                    # React 19 + TypeScript 三层 Personal Agent 前端工作台
├── src-tauri/              # Tauri 2.0 桌面宿主与 macOS 打包
├── design/                 # 设计系统契约（tokens、状态矩阵、评审导出）
├── docs/                   # 架构 ADR（含 ADR-006 Personal Agent 蓝图）、双语帮助、交接记录
└── tests/                  # 前端到 Rust CLI 端到端测试
```

---

## 社区

- **出品**：沐言 AI
- **同门开源**：[OPC Vault](https://github.com/muyanaicode/opc-vault) —— 一人公司与小微企业的本地优先加密账套金库，与 WeSlack 打通「客情承诺 → 待办履约 → 财税账套」闭环。
- **资源导航**：[boyue.ai](https://boyue.ai)

## License

MIT with an additional No-Claude restriction. See [LICENSE](LICENSE). Versions published before this change remain available under the MIT License.
