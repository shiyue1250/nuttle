# For AI coding agents

Read `src-tauri/ARCHITECTURE.md` first: it maps the directories, the data flow and the local database.

Ground rules for changes in this repository:

- **Find the code before writing code.** Modules are grouped by capability under `src-tauri/src/` (`base`, `capture`, `organize`, `workbench`, `ai`, `devices`, `collab`), HTTP handlers under `src-tauri/src/api/`. Reuse what is there.
- **Small, surgical diffs.** Change only what the task needs and keep the surrounding style, including formatting.
- **The console is one page in many files**, `server/ui/`: joined end to end in the order of `server/ui/parts.rs`, no bundler, all functions global. A new file only counts once it is listed there. New styles go into `css/look/`. Run the app with `NUTTLE_UI_FILE=../server/ui` to see edits on refresh; `node server/ui-page.cjs <line>` turns a line number of the page into file and line.
- **User-facing text is bilingual.** UI strings go through `L(['中文', 'English'])`; add both. Error text returned by Rust stays Chinese; its English goes into `server/i18n-en-err.json` (key: the same sentence, value: `$1`, `$2` for the `{…}` parts). `node server/en-audit.mjs` lists what is missing.
- **Comments state facts** about why the code is the way it is. No names, dates, ticket numbers or quotes.
- **Never use a real data directory for tests.** Set `NUTTLE_DIR` to an empty folder.
- **Optional features**: `gui` (Tauri window, tray, updater, notifications; off in the Docker build) and `team`, `enterprise`, `phone`, which have stand-in modules (`*_off.rs`). Keep `cargo check --no-default-features` passing.
- **Verify before you report.** `cargo test --lib` from `src-tauri/`; for UI changes, load the page and look.

Not in this repository: the website, account and sync servers, team and enterprise servers, and the mobile app.
