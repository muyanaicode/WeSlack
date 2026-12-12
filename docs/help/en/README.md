# WeSlack Self-Service User Guide (English)

## 1. Quick Start

1. **Select Read-Only Ingestion Mode**: By default, WeSlack reuses your installed `~/.local/bin/wechat-vault` read-only CLI (importing session metadata as opt-in unwhitelisted entries without copying decrypted databases into the workspace), and falls back to **Visual OCR Mode** when unavailable.
2. **Configure Session Whitelist & Privacy Lock**: Open **Settings → Session Whitelist** and enable only the chats you want your Personal Agent to read. Non-whitelisted chats are never indexed, and the **Family Inner** circle enforces a local-only privacy lock that blocks business prompt injection and external sync.
3. **Run Your Personal Agent (`⌘1`)**: Configure your Owner Persona & reply style, generate a Daily Personal Brief (with Family Inner stripped), review autonomous deliverables awaiting confirmation, and drive local ACP/CLI executors (Claude Code, Kimi Code, OpenCode, Antigravity, Qwen Code, Codex, Gemini CLI). Bundle-handoff replies and output files to WeChat in two seconds and mark completed with zero automated sending.
4. **Track Full WeChat Ecosystem Context in `#Channels` (`⌘2`)**: Inspect cross-group threads with parsed Mini-Program, Official Account, Video Channel, Transfer, Location, and Contact cards, deep-unpacked merged forwards, on-device voice ASR (SenseVoice / MLX Whisper / whisper.cpp / Apple Speech), on-device image OCR (Apple Vision / Tesseract), and todos synced to Feishu, WeCom, DingTalk, Notion, or `.ics` calendar.
5. **Build Long-Term Memory & Vault (`⌘3` / `⌘K`)**: Maintain persistent Person and Matter profiles (preserving manual notes, surfacing multi-version price/date conflict alerts, and refreshing opt-in non-family Moments signals), import WeChat Favorites into quick-send materials, paste deep ledgers, or press `⌘K` for instant hybrid search.

## 2. Self-Healing Troubleshooting Codes

| Error Code | Cause | Self-Service Fix |
| --- | --- | --- |
| `ERR_SESSION_NOT_WHITELISTED` | The selected chat session is excluded by your privacy whitelist | Open **Settings → Session Whitelist**, check the session to authorize read-only indexing, save, and retry reading or offline voice transcription. |
| `ERR_UIPI_PRIVILEGE_MISMATCH` | Target desktop client is running as Administrator while WeSlack runs as standard user | Restart the target chat client under normal user privileges, or pin WeSlack manually in standalone top-most mode. |
| `ERR_EMBEDDING_DIM_MISMATCH` | Configured embedding vector dimension differs from existing SQLite index metadata | Open **Settings → Local Index** and click **Rebuild Vector Index**, or switch back to your previous embedding dimension. |
| `ERR_LLM_ENDPOINT_UNREACHABLE` | Custom OpenAI-compatible API endpoint timed out or rejected the API key | WeSlack automatically falls back to local deterministic clustering; verify your API base URL and key in **Settings → Model**, save, and retry. |
| `ERR_WEBHOOK_DELIVERY_FAILED` | Feishu Bitable or Notion Webhook endpoint returned a non-2xx status or timed out | Open **Settings → External Connectors**, verify the HTTPS Webhook URL, save, and retry pushing (leave blank for local mapping preview). |
| `ERR_MCP_SOURCE_OFFLINE` | External read-only MCP stdio/HTTP process is not running | Verify the MCP command binary path in **Settings → Data Source**, or switch back to the local `wechat-vault` / **Visual OCR** channel. |
| `ERR_VAULT_UNAVAILABLE` | Local `wechat-vault` CLI is missing, decrypted vault is uninitialized, or local voice decoder/ASR is unavailable | Verify `~/.local/bin/wechat-vault status` and local SILK/ASR tools, or switch to **Visual OCR Fallback Mode** in **Settings**. |

## 3. Privacy & Local Storage Guarantee

- Every message chunk, long-term memory profile, offline voice WAV cache, Todo item, and connector setting stays strictly on your local disk (`0700` directory and `0600` config permissions on macOS).
- Hybrid keyword + vector search, deterministic memory synthesis, and on-device voice transcription continue working fully offline.
