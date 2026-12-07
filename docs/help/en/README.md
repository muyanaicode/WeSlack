# WeSlack Self-Service User Guide (English)

## 1. Quick Start

1. **Select Read-Only Ingestion Mode**: By default, WeSlack directly reuses your installed `~/.local/bin/wechat-vault` read-only CLI (importing session metadata as opt-in unwhitelisted entries without copying decrypted databases into the workspace), and falls back to **Visual OCR Mode** when unavailable.
2. **Configure Session Whitelist**: Open **Settings → Session Whitelist** and enable only the work groups you want indexed. Non-whitelisted personal chats are never indexed or sent to any external model.
3. **Proactive Brief, Subscriptions & Relationship Circles**: Review timed reminders, unanswered SLA alerts, and collaboration opportunities in **Proactive Brief** across five circles (Family Inner, Customer Delivery, Prospect Follow-up, Network Nurture, and Community Radar). The **Family Inner** circle enforces a local-only privacy lock that blocks external business sync.
4. **Quick-Send Material Vault**: Index local files, links, or reusable replies in **Materials**. Proactive cards auto-match relevant files and stage them to the system clipboard or Finder for instant human-in-the-loop sending.
5. **Thread Clusters & Action Items**: Switch whitelisted sessions to fold the past 24 hours into 3–5 topic cards, verify source quotes, and sync non-family business action items to Feishu or Notion.

## 2. Self-Healing Troubleshooting Codes

| Error Code | Cause | Self-Service Fix |
| --- | --- | --- |
| `ERR_SESSION_NOT_WHITELISTED` | The selected chat session is excluded by your privacy whitelist | Open **Settings → Session Whitelist**, check the session to authorize read-only indexing, save, and refresh clusters. |
| `ERR_UIPI_PRIVILEGE_MISMATCH` | Target desktop client is running as Administrator while WeSlack runs as standard user | Restart the target chat client under normal user privileges, or pin WeSlack manually in standalone top-most mode. |
| `ERR_EMBEDDING_DIM_MISMATCH` | Configured embedding vector dimension differs from existing SQLite index metadata | Open **Settings → Local Index** and click **Rebuild Vector Index**, or switch back to your previous embedding dimension. |
| `ERR_LLM_ENDPOINT_UNREACHABLE` | Custom OpenAI-compatible API endpoint timed out or rejected the API key | WeSlack automatically falls back to local deterministic clustering; verify your API base URL and key in **Settings → Model**, save, and retry. |
| `ERR_WEBHOOK_DELIVERY_FAILED` | Feishu Bitable or Notion Webhook endpoint returned a non-2xx status or timed out | Open **Settings → External Connectors**, verify the HTTPS Webhook URL, save, and retry pushing (leave blank for local mapping preview). |
| `ERR_MCP_SOURCE_OFFLINE` | External read-only MCP stdio/HTTP process is not running | Verify the MCP command binary path in **Settings → Data Source**, or switch back to the local `wechat-vault` / **Visual OCR** channel. |
| `ERR_VAULT_UNAVAILABLE` | Local `wechat-vault` CLI is missing or decrypted vault is uninitialized | Verify `~/.local/bin/wechat-vault status`, or switch to **Visual OCR Fallback Mode** in **Settings**. |

## 3. Privacy & Local Storage Guarantee

- Every message chunk, FTS5/vector index, Todo item, and connector setting stays strictly on your local disk (`0700` directory and `0600` config permissions on macOS).
- Hybrid keyword + vector search and deterministic Todo extraction continue working fully offline.
