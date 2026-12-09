# Run Configuration Manager (OpenIDEA)

Port of the VS Code extension "Run Configuration Manager" to the OpenIDEA IDE, written in Rust and
compiled to a `wasm32-wasip2` plugin. Plugin id: `bigbasti.run-config-manager`.

## Development

Requirements: Rust with the `wasm32-wasip2` target and the `openidea-plugin` CLI
(`cargo install --locked --git https://github.com/l0ng-ai/openidea --tag v0.1.59 ide-host --bin openidea-plugin`).

- Test: `cargo test`
- Build: `./build.sh` (builds `web-src/` with pnpm if present, then `openidea-plugin build`; ends with `ok`)
- Link into the IDE: `openidea-plugin link` (once), then allow the plugin in Settings > Plugins.
- Reload after a rebuild: run `./build.sh`, then reload the plugin from Settings > Plugins.

`web/` and `dist/` are build output and git-ignored. `openidea-plugin check` needs `web/tree.html` and
`web/editor.html` to exist because the manifest references them.

## Permissions

Required: `project.read`, `project.write`, `events`, `storage`. Optional: `process:sh` (macOS/Linux)
or `process:powershell` (Windows) to run configurations, `run.output` (readiness detection),
`build.read` (SDK lists), and `ide.commands`: reloads OpenIDEA's run configuration list (action
Reload Run Configurations) so configurations from `.vscode/run.json` can be started right after
they change. Without it, run **Reload Run Configurations** (Find Action) yourself after editing
run.json; the plugin shows this hint when a configuration is not listed yet.

IDE check status: Verified 2026-12-09 on OpenIDEA 0.1.59 (macOS): linked plugin appears after Settings › Plugins › gear › Rescan Plugins; the right-stripe icon opens an empty Run Configurations window; optional `process:powershell` is accepted on macOS without blocking (no executable resolved), `process:sh` resolves to /bin/sh.
