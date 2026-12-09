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

IDE check status: manual check pending (allow the plugin, confirm the optional `process:powershell`
capability on macOS does not block the install dialog, and that the "Run Configurations" icon appears
on the right tool-window stripe and opens an empty window).
