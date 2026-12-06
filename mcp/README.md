# nuttle-mcp

MCP server for [Nuttle](https://nuttle.dev/en/): lets Claude Desktop and any MCP client that launches local commands read the library the Nuttle desktop app keeps on your computer — posts with their full reply trees, group chats, video transcripts, knowledge and outputs.

It's a small stdio bridge to the app's local server (`http://127.0.0.1:8787/mcp`). Nothing leaves your machine.

## Setup

1. Install Nuttle for [macOS](https://nuttle.dev/download/macos?src=npm) or [Windows](https://nuttle.dev/download/windows?src=npm) (free) and keep it open.
2. Add this to your client's MCP config — for Claude Desktop, `claude_desktop_config.json`:

```json
{
  "mcpServers": {
    "nuttle": {
      "command": "npx",
      "args": ["-y", "nuttle-mcp"]
    }
  }
}
```

If Nuttle isn't running, the server still starts and tells the agent to ask you to open it. Once the app is up, the tools appear on their own.

Clients that speak streamable HTTP (Claude Code, Cursor, Codex) can connect to `http://127.0.0.1:8787/mcp` directly — see the [guide](https://nuttle.dev/en/claude-code-mcp/).

## What the agent can do

Read a post with its whole comment tree in one call, wait for new data while you scroll, read group chats and what is still open in them, read knowledge and outputs, read raw captures from any site and map fields without code, download the media you watched, and drive your own Chrome. The tool list comes from the running app, so it always matches the version you have installed.

## Options

- `NUTTLE_MCP_URL` — upstream address, default `http://127.0.0.1:8787/mcp`.
