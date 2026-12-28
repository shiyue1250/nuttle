# Pi package integration regression

Run from the repository root using the managed Node 22.23.2 after preparing Pi 1.12.0:

```text
<managed-node> src-tauri/pi-runtime/tests/packages.cjs
```

The default SDK entry is `data/pi/runtime/1.12.0/node_modules/@earendil-works/pi-coding-agent/dist/index.js`. Override it with `NUTTLE_PI_TEST_SDK`; `NUTTLE_PI_TEST_PYTHON` selects Python, and `NUTTLE_PI_TEST_OUTPUT` selects a private evidence directory (default: a new OS temporary directory).

The test uses the actual production adapter and the actual SDK. Only module resolution is rewritten in its temporary copy to select the explicit SDK fixture. It creates its own local and npm tarball packages, a loopback npm registry, model endpoint and approval host. It never installs community code, calls a paid model, modifies the application's live package configuration, or writes into a user project. The result JSON records the adapter SHA and every check, including failures.

Coverage: four resource kinds discovered; immutable local updates; exact-version installation through managed npm; invalid packages; actual extension tool invocation and exact approval/denial; skill visibility and actual reading from a separate workspace; Windows canonical path handling; unrelated file reads and package writes denied; prompt expansion; disabled tools absent; unrelated host skills excluded. Terminal themes are discovered only and are not applied to Nuttle.

The full SDK host regression is a separate command using the same managed Node and SDK override:

```text
<managed-node> src-tauri/pi-runtime/tests/runtime.cjs
```

It exercises native session control, extension select/confirm/input/editor, a synthetic OAuth provider with persistent credentials, real model requests to a loopback endpoint, automatic retry, steering/follow-up, compaction, native MCP and actual codemode/tool_search calls. Main Bot turns run on scripted model replies: the tools active from the start, answers kept whole when the model goes on after them, a retried call, and when the to-do reminder arrives. It does not log in to a real subscription or send credentials to an external provider. Native API and complete desktop verification are recorded separately under `docs/evidence/2026-11-21-pi-sdk-complete/`.
