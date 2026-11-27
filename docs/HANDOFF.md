# HANDOFF — WeSlack 跨会话交接索引

> 唯一权威任务交接账本。每次收工或换智能体前更新当前任务段（3–8 行），只提交本任务涉及文件。

## 验证方式（冒烟与回归清单）

1. `cargo test --workspace && cargo check --manifest-path src-tauri/Cargo.toml`：验证 `~/.local/bin/wechat-vault` 只读适配与默认 `whitelisted=false` 隔离、四类降级占位、SQLite `jieba-rs` FTS5 + 向量 RRF 检索（2000 条 `7.87ms` / 实测 `0.68ms`）、`0700/0600` 权限、窗口几何贴边与飞书/Notion 回环推送。
2. `npm test && npm run build`：验证 TypeScript 严格模式、`src/catalog/plans.json` 唯一事实源渲染、Vite 生产构建与本地 RPC 端到端桥接测试。
3. `./.design-workflow/bin/design doctor --strict`：核验 147 个 Token 零裸色值、4 档断点与四态契约完整性。
4. `ego-browser` 真实浏览器冒烟：启动 `PORT=4173 node scripts/preview-server.mjs`，在精确视口（`1440 / 1280 / 768 / 375`）下核验 `empty / loading / error / success` 及设置、双语帮助、开源与云托管方案 `<dialog>`（`/?modal=cloud`），确认 `pageOverflow = false`、`console error = 0`。

## 2026-11-27 · WeSlack 开源首版发布与 Cloud Managed 商业模式落地

- **仓库与分支**：`https://github.com/muyanaicode/WeSlack` · `main`（本地预览 `http://127.0.0.1:4173`）
- **交付结果**：完成 MIT 开源脱敏发布配置（`LICENSE`、`README.md`、`.github/workflows/ci.yml`），产出完整开源引流与 Cloud Managed 付费商业规划 `docs/BUSINESS-MODEL.md`，落地商业档位唯一事实源 `src/catalog/plans.json` 及端内零打扰「开源与云托管方案」模态框与内测预约流。
- **验证与独立审查**：`cargo test --workspace` 5/5、`cargo check`（Tauri 2.0）0 警告、`npm test && npm run build` PASS、`design doctor --strict` 14/14 PASS、`ego-browser` 1440/1280/768/375 四档视口实测零溢出零报错；全仓脱敏与密钥扫描 0 命中。
- **当前阻碍**：无（`design/handoff.json` 保留人工 `review.by = null` 待项目负责人最终签字确认）。
- **唯一下一步**：上线首轮垂直行业（外贸跟单 / 猎头寻访）飞书多维表格与 Notion 配套免费模板，启动 `WeSlack Cloud Pro` 托管网关首批预约用户内测。
