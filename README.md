<p align="center"><img src="icon.png" width="96" alt="Nuttle"></p>

<h1 align="center">Nuttle</h1>

[![Indexed on TensorBlock MCP Index](https://mcp-index.tensorblock.co/v1/servers/github-shiyue1250-nuttle-a4550b26/badge.svg)](https://www.tensorblock.co/mcp/servers/github-shiyue1250-nuttle-a4550b26)

<p align="center"><b>Your real context, Nuttle gets it done.</b><br>
Nuttle gathers what you read and discuss across platforms, runs tasks on your own computer, and delivers outputs you can verify against the original quotes.</p>

<p align="center"><a href="https://nuttle.dev/en/"><b>nuttle.dev</b></a> · <a href="https://nuttle.dev/en/claude-code-mcp/">Claude Code MCP guide</a> · <a href="README.zh-CN.md">中文</a></p>

<p align="center"><a href="https://glama.ai/mcp/servers/shiyue1250/nuttle"><img src="https://glama.ai/mcp/servers/shiyue1250/nuttle/badges/score.svg" alt="shiyue1250/nuttle MCP server"></a> <a href="https://mcpservers.org/servers/shiyue1250/nuttle"><img src="https://mcpservers.org/badge.svg" alt="Listed on mcpservers.org"></a></p>

<p align="center"><img src="preview.png" alt="Nuttle (illustration)" width="800"></p>

- ✓ Runs on your computer, data stays local　✓ No login needed for the core app　✓ Works with any AI through MCP　✓ Open source (AGPL-3.0)

## Download

| | |
| --- | --- |
| **Desktop** | [macOS (Apple Silicon)](https://nuttle.dev/download/macos?src=github) · [Windows (64-bit)](https://nuttle.dev/download/windows?src=github) |
| **Mobile** | [iPhone](https://nuttle.dev/download/ios?src=github) · [Android](https://nuttle.dev/download/android?src=github) |

The mobile app is a companion to the desktop app: pair it by scanning a code, then hand out tasks, approve steps and read results from your phone.

## What it does

**Gathers your context as you go.** While you browse, chat and watch, Nuttle keeps posts with their full reply trees, group chats, videos with transcripts, email and local files in one searchable library on your computer. It sends no extra requests and never scrolls for you.

**Runs tasks, not just chats.** Ask the built-in Bot for something and it breaks the request into a checklist, works through it — reading your library, browsing in your own logged-in Chrome — and lands the result in the Outputs page. Add run times to make it a scheduled task; save a flow that worked as a reusable method.

**Every conclusion links back to the source.** Outputs carry citations to the exact quote, post or chat line. A quote that cannot be matched is dropped.

**Follows live streams, replays and your inbox.** One recap per stream with audio transcript, comments and featured items; daily, weekly or monthly briefs; a Mail Bot that surfaces what is waiting for your reply. Speech-to-text can run on a local model.

**Projects.** One project per goal, many in parallel: bind folders, attach group chats and knowledge, run Claude Code or Codex sessions inside the project, and get a weekly report compiled from what actually happened.

**Outputs you can share.** Track each deliverable as Draft, Ready or Sent. Share an encrypted read-only link that opens in any browser — the server never sees the content. After publishing, Nuttle logs views, likes and comments and gives a three-day review.

**From one computer to a team.** Encrypted sync between your computers, teams free up to three members, and a phone app for when you are away from the desk.

## Use it with Claude Code or any MCP client

Nuttle runs a local MCP server (streamable HTTP, localhost only) while the app is open:

```bash
claude mcp add --transport http nuttle http://127.0.0.1:8787/mcp
```

Or install the Claude Code plugin — same connection, plus a skill that turns any site you browsed into a reusable mapping card:

```bash
claude plugin marketplace add shiyue1250/nuttle-registry
claude plugin install nuttle@nuttle
```

Claude Desktop (and other clients that only launch local commands) use the [`nuttle-mcp`](mcp/) bridge in `claude_desktop_config.json`:

```json
{ "mcpServers": { "nuttle": { "command": "npx", "args": ["-y", "nuttle-mcp"] } } }
```

Other clients (Cursor, Codex, …) point at `http://127.0.0.1:8787/mcp`; for Codex add `[mcp_servers.nuttle]` with `url = "http://127.0.0.1:8787/mcp"` to `~/.codex/config.toml`.

Then ask things like:

- *"What did people complain about in the threads I read today?"*
- *"Wait while I scroll this thread, then summarize the replies."*
- *"Group these comments into feature requests, with quotes."*
- *"What is still open in this week's project chats?"*

The tools cover a post with its full comment tree in one call, waiting for new data while you scroll, group chats and their open items, knowledge and outputs, raw captures from any site with code-free field mapping, media downloads, and driving your own Chrome.

Want to try before installing? A read-only demo server with fictional data is at `https://nuttle.dev/mcp`.

Without the desktop app (servers, containers): `nuttle mcp` serves the same tools over stdio from a library folder, with no window and no capture.

```bash
docker build -t nuttle-mcp .
docker run -i --rm -v nuttle-data:/data nuttle-mcp
```

## Sources

YouTube · X · Reddit · Instagram · TikTok · Amazon · Xiaohongshu (RedNote) · Bilibili · Douyin · Kuaishou · Douban · WeChat articles · WeChat Channels (video and live) · WeChat and WeCom chats · Feishu / Lark · Email (IMAP) · local folders — plus any other website through Discover, and anything you share from your phone.

Results can be pushed to Feishu, a webhook, Bark or ntfy.

## You stay in control

- The Bot runs tools directly by default; switch on step-by-step approval under AI Permissions at any time. Irreversible or outward-facing actions can be set to always wait for you.
- Browser automation happens in your own Chrome, with your existing logins. No passwords are uploaded.
- Your library lives in a local database and can be exported in open formats whenever you like.
- Reading your library from another of your computers is end-to-end encrypted.

## FAQ

**Is anything uploaded?** A solo library stays on your computer. What an AI reads is passed to the model you chose, like any other tool result. Features that go through our servers — sharing links, pairing a phone, teams, sync between computers — need a sign-in and are encrypted end to end where content is involved. See the [privacy policy](https://nuttle.dev/privacy/).

**Is it free?** The desktop app is free, with no login needed for its features. Teams are free up to three members.

**Will my account on those platforms get banned?** Nuttle sends no extra requests and never scrolls for you; it keeps what the page already loaded while you browsed. Platform rules are up to each platform.

**What if a site isn't listed?** Turn on Discover for that site, or write a mapping card — see the [developer guide](https://nuttle.dev/developers/).

**Is it open source?** Yes. The desktop app in this repository is licensed under the [AGPL-3.0](LICENSE); platform packs and mapping cards are at [shiyue1250/nuttle-registry](https://github.com/shiyue1250/nuttle-registry). The website, the account and team servers and the mobile app are not open source. Names and logos are covered separately, see [TRADEMARKS.md](TRADEMARKS.md).

## Build from source

```bash
git clone --recursive https://github.com/shiyue1250/nuttle
cd nuttle/src-tauri
cargo test --lib
NUTTLE_DIR=/path/to/an/empty/folder NUTTLE_UI_FILE=../server/ui.html cargo run
```

Prerequisites, tests and how to send changes: [CONTRIBUTING.md](CONTRIBUTING.md). How the code is laid out: [src-tauri/ARCHITECTURE.md](src-tauri/ARCHITECTURE.md). Third-party software: [THIRD-PARTY.md](THIRD-PARTY.md). The [`mcp/`](mcp/) bridge keeps its own MIT licence.
