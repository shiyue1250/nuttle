# Contributing

Thanks for looking at the code. This repository holds the Nuttle desktop app: the Rust backend (`src-tauri/`), the console UI (`server/ui.html`), the browser extension (`extension/`) and the built-in capture plugins (`plugins/`). Platform packs and mapping cards live in the [`registry`](https://github.com/shiyue1250/nuttle-registry) submodule.

## Build

Clone with submodules — the build embeds files from `registry/`:

```bash
git clone --recursive https://github.com/shiyue1250/nuttle
cd nuttle/src-tauri
cargo build            # debug build of the app
cargo test --lib       # unit tests
```

You need a recent stable Rust toolchain, Node.js 22 (a few tests start small Node scripts), and the usual Tauri 2 prerequisites for your system (WebView2 on Windows, Xcode command line tools on macOS). See <https://tauri.app/start/prerequisites/>.

Run the debug build from `src-tauri/`:

```bash
NUTTLE_DIR=/path/to/an/empty/folder NUTTLE_UI_FILE=../server/ui.html cargo run
```

- `NUTTLE_DIR` keeps your test data away from a real installation.
- `NUTTLE_UI_FILE` makes the app read the console from disk, so UI edits show up on refresh without a rebuild.

`src-tauri/ARCHITECTURE.md` explains how the source is laid out and how data flows through it.

## Tests

- `cargo test --lib` — all Rust unit tests. A few of them need server-side fixtures that are not in this repository; those are reported as *ignored* with the reason.
- `node --test extension/content.test.js` — the extension's embedded-JSON extraction.
- `server/smoke.py` and `server/ui_test.py` drive a running debug build end to end (Python 3.11+, `pip install websockets`). Point `NUTTLE_DIR` at an empty folder first; they create and delete data.

## Pull requests

- Keep a change to one thing. Say what it fixes or adds and how you checked it.
- Match the surrounding style. Comments state facts about the code — why it is this way — not history or attribution.
- Optional parts sit behind Cargo features (`gui`, `team`, `enterprise`, `phone`). `gui` is the window, tray, updater and notifications (Tauri); without it only the command-line entries such as `nuttle mcp` remain, which is how the `Dockerfile` builds. Code that needs the window goes behind `#[cfg(feature = "gui")]`, and `base/win.rs` has a windowless version of each window function the rest of the app calls. If you add a function that other modules call into one of those parts, add the same function to its stand-in file (`*_off.rs`) so the build still passes with the feature off: `cargo check --no-default-features`.
- By opening a pull request you agree to the [Contributor License Agreement](CLA.md).

## What is not here

The website, account service, sync relay, team and enterprise servers, and the mobile app are separate and not open source. The desktop app talks to them over HTTPS for the features that need a server (sharing links, pairing a phone, teams); everything else runs locally.

## Reporting problems

Open an issue with what you did, what you expected and what happened. For anything security-related, use GitHub's private report (the repository's **Security** tab → **Report a vulnerability**) instead of a public issue.
