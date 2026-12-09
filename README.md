# Run Configuration Manager (OpenIDEA)

Port of the VS Code extension "Run Configuration Manager" to the OpenIDEA IDE, written in Rust and
compiled to a `wasm32-wasip2` plugin. Plugin id: `bigbasti.run-config-manager`.

## Development

Requirements: Rust with the `wasm32-wasip2` target and the `openidea-plugin` CLI
(`cargo install --locked --git https://github.com/l0ng-ai/openidea --tag v0.1.59 ide-host --bin openidea-plugin`).

- Test: `cargo test`
- Build: `./build.sh` (builds `web-src/` with pnpm if present, then `openidea-plugin build`; ends with `ok`)
- Link into the IDE through a stage directory. OpenIDEA reloads a linked plugin whenever anything in
  the linked folder changes, and a reload drops the plugin's run operations (runs it started can then
  no longer be stopped from the tree). Link a staged copy of the package instead of the worktree:
  - Once: `openidea-plugin unlink <worktree>`, then `scripts/stage.sh`, then
    `openidea-plugin link ~/.rcm-openidea-dev/bigbasti.run-config-manager`, and allow the plugin in
    Settings > Plugins.
  - When the IDE should pick up a new build: run `scripts/stage.sh` (it runs `./build.sh`, copies only
    the package files — `plugin.toml`, `dist/plugin.wasm`, `web/`, `icons/`, `icon.svg`, `LICENSE`,
    `README.md` — to `<stage>.tmp`, then swaps them into the stage directory in one step), then
    reload the plugin from disk (Settings > Plugins).
  - `RCM_STAGE_DIR` overrides the stage directory (default
    `$HOME/.rcm-openidea-dev/bigbasti.run-config-manager`). It must be missing, empty, or an earlier
    stage of this plugin, and may neither contain the worktree nor lie inside it; anything else is
    refused before anything is built or deleted.

`web/` and `dist/` are build output and git-ignored. `openidea-plugin check` needs `web/tree.html` and
`web/editor.html` to exist because the manifest references them.

## Permissions

Required: `project.read`, `project.write`, `events`, `storage`. Optional: `process:sh` (macOS/Linux)
or `process:powershell` (Windows) to run configurations, `run.output` (readiness detection),
`build.read` (SDK lists). No `ide.commands`: user decision 2026-12-09 (revised): plugin-triggered reload deadlocks the host (the IDE refresh re-enters the busy plugin), so no `ide.commands`; not-yet-listed configs get a reload hint and a terminal fallback. OpenIDEA lists
configurations from `.vscode/run.json` when it reloads its run configurations; when you start one it
has not loaded yet, run **Reload Run Configurations** (Find Action) and start it again, or press
**Run in Terminal** in the notification (also in the tree's context menu) to run it in a Terminal tab now.

IDE check status: Verified 2026-12-09 on OpenIDEA 0.1.59 (macOS): linked plugin appears after Settings › Plugins › gear › Rescan Plugins; the right-stripe icon opens an empty Run Configurations window; optional `process:powershell` is accepted on macOS without blocking (no executable resolved), `process:sh` resolves to /bin/sh.
