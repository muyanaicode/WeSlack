# ADR-006 · 强绑定微信的本地优先 Personal Agent 架构蓝图

## 定位决议

WeSlack 的本质是**长在微信旁边的本地优先 Personal Agent（个人智能体分身）**。在中国的工作与生活语境下，个人微信承载了客户交付、商业人脉、财税申报、合同审阅、房产租约与家庭事务 90% 的高价值上下文，却没有官方 API。WeSlack 在严守「不写微信、不劫持进程、原始聊天不上云」三条绝对红线的前提下，将本地微信孤岛转化为个人智能体的全模态记忆与连接底座。

## 四步核心飞轮（Perceive → Remember → Act → Handoff）

1. **Perceive（2026 微信全生态全模态只读感知）**：
   - 文字、引用回复（`<refermsg>` 深解包）、合并转发记录（`<recorditem>` 多层嵌套 `<dataitem>` 展开）、微信小程序 / 公众号文章链接 / 视频号 / 微信转账备注 / 地理位置 / 名片推荐六类富卡片解析（`wechat_xml.rs`）。
   - 原生 V2 高清图只读解密（`wechat_media.rs`）+ 100% 端侧离线图片文字识别（`wechat_ocr.rs` + `scripts/macos-ocr.swift` Apple Vision `VNRecognizeTextRequest` / Tesseract）、微信 `[文件]` 自动安全入箱、微信语音离线解码转写（`media_*.db` `VoiceInfo` SILK v3 → `0600` PCM WAV → 2026 端侧引擎链 SenseVoice `sherpa-onnx-offline` / `mlx_whisper` / `whisper-cli` / `macos-asr.swift` / `whisper`）。
   - 只读接入微信收藏夹（`favorite.db` → 随手资料弹药库）与白名单非家人联系人朋友圈动态信号（`sns.db` → 人脉破冰提示）。
   - 全部入口强制白名单 `opt-in` 校验（`ERR_SESSION_NOT_WHITELISTED`）与 `FamilyInner` 本机隐私硬锁。
2. **Remember（分身主理人人设 + 人物 & 事项长期记忆 + 口径冲突预警）**：
   - `PersonalAgentPersona` 持久化主理人身份、微信回复语气与不可越界红线，自动注入每次 ACP 对话与后台派单。
   - `memory.rs` 为重要联系人与活跃事项维护持久档案（身份角色、关键定版事实、未兑现承诺、多版本金额/日期口径冲突预警 `detect_fact_conflicts`、非家人朋友圈动态、关联本地工作区与文件），人工备注（`manual_notes`）与置顶状态在自动增量合成中永久保留；支持一键生成脱敏「今日分身晨晚报」。
   - `CircleTier::FamilyInner` 启用本机硬隐私锁：绝不注入非家庭商业会话的智能体上下文，绝不经外部 MCP、简报或 IM Webhook 外发。
3. **Act（2026 中国大模型预设 + 七大本机 ACP/CLI 执行器 + 技能生态挂载）**：
   - `provider_config.rs` 内置 DeepSeek、阿里云百炼通义千问、Moonshot Kimi、火山方舟豆包、智谱 GLM、硅基流动一键预设，以及 LM Studio / llama.cpp / vLLM / Magpie 本机 OpenAI 兼容回环协议支持（零密钥回传前端）。
   - 统一纳管 Claude Code、Kimi Code、OpenCode、Antigravity CLI (`agy`)、Qwen Code、Codex、Gemini CLI 七大本机常驻 ACP 与后台自主执行器，动态解析 `python3` 以 argv 无损直传长任务书。
   - `skills_registry.rs` 自动只读发现本机技能目录并按需注入提示词；涉及签约、付款、申报、对外发送等不可逆动作一律停在 `NEEDS_CONFIRMATION`。
4. **Handoff（2 秒组合回传微信 + 中国办公生态大满贯）**：
   - `handoff.rs` 支持纯人话建议回复复制、产出文件 `POSIX file` 装填、组合回传（`bundle_handoff`：复制回复 + 访达定位文件 + 唤起微信）与任务回传完成闭环（`agent_task_complete` 自动消警），零模拟按键、零封号风险。
   - `connectors.rs` 与 `handoff.rs` 打通飞书、企业微信群机器人（`wecom`）、钉钉机器人（`dingtalk`）、Notion 及本地标准 RFC 5545 `.ics` 日历日程导出。

## 产品界面与商业化边界

- **三层 Agent-First 界面**：将原 9 个平铺工作台 Tab 收敛为「`分身 ⌘1`（待拍板与动态 / 直接对话）· `#频道 ⌘2`（对话脉络 / 行动待办 / 话题折叠）· `记忆与资料 ⌘3`（人物与事项记忆 / 随手资料 / 粘贴深析 / 全局检索 `⌘K`）」。
- **开源与托管双轨**：单机 Personal Agent 核心（全模态只读感知、离线检索与记忆、本机 ACP 执行、6 个只读 MCP 工具）永久 MIT 开源不阉割；商业化聚焦 Cloud Managed（免配置脱敏托管模型与向量网关、端到端加密跨端待办与记忆卡片同步、官方 OAuth 连接器、行业技能包与企业私有化四入口管控），价格与档位以 `src/catalog/plans.json` 为唯一事实源。
