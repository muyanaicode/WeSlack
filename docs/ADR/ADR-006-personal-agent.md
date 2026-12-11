# ADR-006 · 强绑定微信的本地优先 Personal Agent 架构蓝图

## 定位决议

WeSlack 的本质是**长在微信旁边的本地优先 Personal Agent（个人智能体分身）**。在中国的工作与生活语境下，个人微信承载了客户交付、商业人脉、财税申报、合同审阅、房产租约与家庭事务 90% 的高价值上下文，却没有官方 API。WeSlack 在严守「不写微信、不劫持进程、原始聊天不上云」三条绝对红线的前提下，将本地微信孤岛转化为个人智能体的全模态记忆与连接底座。

## 四步核心飞轮（Perceive → Remember → Act → Handoff）

1. **Perceive（全模态只读感知）**：
   - 文字、引用回复（`<refermsg>` 深解包）、合并转发记录（`<recorditem>` 多层嵌套 `<dataitem>` 展开）、原生 V2 高清图只读解密（`wechat_media.rs`）、微信 `[文件]` 自动安全入箱，以及微信语音离线解码转写（`media_*.db` `VoiceInfo` SILK v3 → `0600` PCM WAV → 端侧离线 ASR `wechat_voice.rs`）。
   - 全部入口强制白名单 `opt-in` 校验（`ERR_SESSION_NOT_WHITELISTED`）。
2. **Remember（人物 & 事项长期记忆 + 隐私硬隔离）**：
   - `memory.rs` 为重要联系人与活跃事项维护持久档案（身份角色、关键定版事实、未兑现承诺、偏好禁忌、关联本地工作区与文件），人工备注（`manual_notes`）与置顶状态在自动增量合成中永久保留。
   - `CircleTier::FamilyInner` 启用本机硬隐私锁：绝不注入非家庭商业会话的智能体上下文，绝不经外部 MCP 或 Webhook/云洞察外发。
3. **Act（本机常驻 ACP 智能体 + 技能生态挂载）**：
   - 通过标准 ACP 常驻会话与后台任务轨驱动本机执行器（Claude Code / Kimi / Codex / Gemini）。
   - `skills_registry.rs` 自动只读发现本机技能目录（财税账套、合同文档、日程会议、交付建站、调研浏览器），并结合绑定项目工作区与长期记忆按需注入提示词；涉及签约、付款、申报、对外发送等不可逆动作一律停在 `NEEDS_CONFIRMATION`。
4. **Handoff（零封号风险的 2 秒回传闭环）**：
   - `handoff.rs` 抽取纯人话 `【建议群回复】`/`【建议回复】` 与产出文件，通过系统剪贴板（`pbcopy` / macOS `POSIX file`）与 `open -a WeChat` 实现 2 秒回传，人只需在微信按 `⌘V` 回车发送，零模拟按键、零封号风险。

## 产品界面与商业化边界

- **三层 Agent-First 界面**：将原 9 个平铺工作台 Tab 收敛为「`分身 ⌘1`（待拍板与动态 / 直接对话）· `#频道 ⌘2`（对话脉络 / 行动待办 / 话题折叠）· `记忆与资料 ⌘3`（人物与事项记忆 / 随手资料 / 粘贴深析 / 全局检索 `⌘K`）」。
- **开源与托管双轨**：单机 Personal Agent 核心（全模态只读感知、离线检索与记忆、本机 ACP 执行、6 个只读 MCP 工具）永久 MIT 开源不阉割；商业化聚焦 Cloud Managed（免配置脱敏托管模型与向量网关、端到端加密跨端待办与记忆卡片同步、官方 OAuth 连接器、行业技能包与企业私有化四入口管控），价格与档位以 `src/catalog/plans.json` 为唯一事实源。
