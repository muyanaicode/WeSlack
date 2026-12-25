# Installing WeSlack Read-Only WeChat MCP Server

WeSlack provides a local-first, strictly **read-only** 6-tool Rust MCP server (`weslack-cli mcp-stdio`) over your explicitly whitelisted local WeSlack SQLite WAL database. It never writes to WeChat, never injects into processes, never uploads raw chats, and hard-locks family/personal memories from external MCP tools.

## Prerequisites

- macOS 13.0+ (or build from source with Rust 1.80+ and Node.js 20+)
- Local WeSlack desktop app initialized with whitelisted sessions (download from https://weslack.paibaowork.com or GitHub Releases)

## Step 1: Locate or Build `weslack-cli`

If building from source:

```bash
git clone https://github.com/muyanaicode/WeSlack.git
cd WeSlack
cargo build --release --bin weslack-cli
```

Verify available read-only MCP tools (`6` tools: `get_recent_sessions`, `get_chat_history`, `search_messages`, `get_contacts`, `get_new_messages`, `get_memory_profiles`):

```bash
./target/release/weslack-cli mcp-tools
```

## Step 2: Configure Your MCP Client (Cline / Claude Desktop / Cursor / Gemini CLI)

Replace `/path/to/WeSlack` with your absolute local clone path (or `/Applications/WeSlack.app/Contents/MacOS/weslack-cli` when installed from the macOS DMG):

```json
{
  "mcpServers": {
    "weslack-readonly": {
      "command": "/path/to/WeSlack/target/release/weslack-cli",
      "args": [
        "mcp-stdio",
        "--db",
        "/path/to/WeSlack/.weslack-data/weslack.db"
      ]
    }
  }
}
```

## Security & Red Lines

- Strictly read-only: WeSlack never sends WeChat messages, never modifies WeChat databases, and never hooks WeChat processes.
- Only explicitly whitelisted sessions are indexed locally (`0700` cache directory, `0600` config).
- Contacts marked in the Family & Close Relatives circle are hard-locked at the MCP layer and never returned to external clients.
