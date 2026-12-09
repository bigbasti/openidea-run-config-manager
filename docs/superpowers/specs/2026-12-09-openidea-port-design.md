# OpenIDEA Run Configuration Manager — Port Design

Date: 2026-12-09
Source project: `/Users/Sebastian-Gross/git/run-config-manager` (VS Code extension v1.1.0)
Target IDE: OpenIDEA 0.1.59, plugin API **1.22** (`/Applications/OpenIDEA.app`, data in
`~/Library/Application Support/ai.l0ng.openidea`). Upstream: https://github.com/l0ng-ai/openidea
(docs: `docs/en/plugins/**`, `plugins/README.md`, SDK: `sdk/rust/openidea-plugin`).

## 1. Goal

Port the core of the VS Code extension: a tool window listing the run configurations of
`.vscode/run.json` (same file, same format, readable and writable by both tools), the same
create/edit form with the same auto-detection, and running configurations with log output,
readiness detection, the Spring Boot/Tomcat rebuild watcher, dependencies and groups, and the
quick build actions (Maven/Gradle clean/build/test, npm install/update/prune, Python pip
actions, Go mod/build/test) run in IDE terminal tabs (`host::open_terminal_session`).

Out of scope for this port: find blocking ports, performance monitor, network monitor, MCP
server, debugging, JDK/Maven/Gradle/Node/Tomcat download dialogs, build-tool proxy settings
panel, VS Code `launch:`/`task:`
dependency refs. macOS, Linux and Windows are all supported (D8).

## 2. What OpenIDEA gives us (research summary)

| Need | OpenIDEA facility | Notes |
| --- | --- | --- |
| Plugin runtime | Rust → `wasm32-wasip2` component, `openidea-plugin` CLI (`new`, `build`, `check`, `link`) | No Node/TS runtime for plugin code. Every call ≤ 5 s (60 s inside `host::begin_task`), 256 MiB. Instance reclaimed after 5 min idle: keep state in `host::storage_*`. |
| Config list UI | `[[contributes.views]]` with `web = …` on the right stripe (see D7) | A native `Body::Tree` exists but cannot match the VS Code look. |
| Create/edit form | `[[contributes.dialogs]]` web page (API 1.18), `openidea.postMessage/onMessage` ↔ `Views::handle(ViewEvent::Message)` / `host::post_view_message` | Sandboxed iframe, no network, Vite `base: "./"`. Theme CSS vars `--openidea-*`. Existing React form is reused. |
| Running + logs | `ExecutionConfigurations` export (API 1.18) + `host::start_run_with_options` / `host::stop_run` (1.21) | Runs appear in the IDE's **Run tool window** (console, Stop, Rerun) and in its Run configuration list. Events `run-started` (1.21), `run-exited`, `run-output` (needs `run.output` capability). |
| Delayed steps | `host::schedule(id, after_ms)` → `Event::Timer(id)` (API 1.21) | Dependency delays, heartbeat, slow detection. |
| File watching | `files-changed` event + `host::subscribe_paths` | Reload on external `run.json` edits. |
| JDK/Node/Python/Go/Maven discovery | `Project::sdks(kind)` (`build.read`, API 1.21), kinds `jdk`, `maven`, `node`, `python`, `go` | Replaces most of `detectJdks`/`detectNodes`/`detectPythons`/`detectGos`. Gradle is not an SDK kind. |
| Process probes | `host::run_command(&Command, Some(&project), stdin)` | Only programs granted as `process:<name>`. |
| Folder/file pickers | `host::pick_directory(title, initial)`, `host::pick_file(title, &FileDialog)` | Commands/view events only. |
| Tests | SDK `MockHost` (`add_file`, `on_process`, `set_sdks`, `configuration_runs`, `stopped_runs`, `view_messages`, `storage`, `timers`, `fire_timer`) | `cargo test` natively. |

Host rules that shape the design (verified in `crates/ide-host/src/plugins/execution.rs`):

1. The IDE validates the **whole** list returned by `execution_configurations`; one invalid
   entry (id not `[a-z0-9][a-z0-9._-]*` ≤ 64, name > 128 chars, program with whitespace,
   > 256 args, an arg > 4096 bytes or containing NUL, cwd outside the project, > 64 env vars,
   an env var the IDE environment already has such as `PATH`) discards the plugin's entire list.
2. The list is refreshed only when the IDE lists configurations (2 s budget); `start_run`
   launches from the cached list.
3. Every program must be granted as `process:<name>` and is pinned by content hash.

## 3. Architecture decisions

**D1 — Rust core + reused TypeScript UI.** All logic that touches files, processes or the
IDE is Rust (`src/`). The form stays the existing React app (`web-src/`), with
`vscodeApi.ts` replaced by an OpenIDEA bridge. Form *schemas* (`getFormSchema`) move into
the web page as pure TS (copied from the adapters); Rust sends detection `context` with the
exact keys the TS adapters' `detect()` produced, and the page turns it into a schema. The
JSON `context` per type is the cross-language contract, pinned by golden files.

**D2 — Everything runs through one generated launch script per configuration.** Each run.json
configuration becomes one IDE execution configuration `{ program: <platform shell>, args:
<launcher args + script path>, output_mode: Pty }` — `sh <script>.sh` on macOS/Linux,
`powershell -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File <script>.ps1` on
Windows (D8). The script (`<plugin_dir>/launch/<root-hash>/<ide-id>.<sh|ps1>`) changes
directory, sets the env (env files, config env, adapter env, PATH prepends) and runs the
command. This sidesteps host rules 1–3: only the platform shell's `process:` grant is needed, custom JDK/Node paths and
`./gradlew` work, PATH can be changed, long classpaths are not argv entries, and the script is
regenerated right before every launch so env files and edits are always fresh while the
IDE's cached args (just the script path) never go stale. Pty matches the VS Code terminal
behaviour (colours, combined stream).

**D3 — run.json stays the source of truth, round-trip safe.** Configurations are kept as
`serde_json` objects (`preserve_order`); typed accessors read them. Saving replaces only keys
the port knows (base fields + per-type `typeOptions` keys from `src/shared/schema.ts`) and
keeps every other key and the file's `version` untouched. Output is
`JSON.stringify(file, null, 2) + "\n"`-identical. New files get `"version": "1.1.0"`.
`workspaceFolder` of new configs is the project root's folder name (VS Code's `folder.name`).

**D4 — Capabilities.** Required: `project.read`, `project.write`, `events`, `storage`.
Optional: `process:sh` (macOS/Linux), `process:powershell` (Windows) — optional because each
exists on only one family of systems; the plugin needs the one for its platform and, when it
is missing, shows a message with a button to `host::open_permissions()` instead of the list —
plus `run.output` (readiness detection; without it a run is "running" as soon as it starts)
and `build.read` (SDK lists; without it only PATH tools are offered), and `ide.commands`
(High risk; user decision 2026-12-09: auto-reload of the IDE run configuration list) —
"Reloads OpenIDEA's run configuration list (action Reload Run Configurations) so
configurations from .vscode/run.json can be started right after they change. Without it, run
Reload Run Configurations yourself." `host::start_run` only finds configurations the IDE has
listed, and the IDE re-lists them only through that action; with the grant the plugin runs
`run.reloadConfigs` when run.json changes, when the tool window opens, and when a start
reports NotFound (then it retries up to 3 times, 700 ms apart); without it the user gets a
hint with a button to the permissions. All probes of tools
outside the project (`java -version`, `docker ps`, listing `~/.gradle/...`) run through the
platform shell via typed probe helpers, so no `fs.read:` or other `process:` grants are
requested.

**D5 — Run state survives idle reclaim, not IDE restarts.** Run records live in storage. While
any record exists a 60 s heartbeat timer writes `heartbeat_ms`; on activation records whose
heartbeat is older than 150 s are discarded (the IDE was restarted, runs are gone).

**D6 — IDE ids.** IDE configuration id = `rcm-` + config id lowercased with every char
outside `[a-z0-9._-]` replaced by `-`, cut to 56 chars, `-2`, `-3`… on collision (file order).
Rebuild watcher side run: `<ide-id>.watch`.

## 4. Supported configuration types

All twelve: `npm`, `spring-boot`, `tomcat`, `quarkus`, `java`, `python`, `maven-goal`,
`gradle-task`, `custom-command`, `docker`, `http-request` (via `curl`), `go`. Detection,
schema and command building follow the TS adapters; their jest tests are the expected
behaviour and are ported case by case.

**D7 — Tool window looks like the VS Code view.** (User request, 2026-12-09.) The list is a
web-view tool window on the right stripe with its own icon (`location = "right"`,
`header = "none"`), drawn in React to match VS Code's "Run Configurations" view: brand
SVG icons from `media/icons`, the same state descriptions, hover inline buttons, title
toolbar and right-click menu, coloured with `--openidea-*` variables. The IDE's native
`Body::Tree` was rejected: no hover inline buttons, no SVG item icons, and web views get
no `viewItem.context` menus, so menus are rendered by the page.

**D8 — Platform detection and per-platform commands.** (User request, 2026-12-09.) The SDK
exposes no OS API, so `Platform` (`Mac`, `Linux`, `Windows`) is derived once per instance from
`host::fs::plugin_dir()`, an absolute path on the machine that runs the project (also correct
for remote projects): a drive letter (`C:\`/`C:/`) or UNC prefix → `Windows`; a path containing
`/Library/Application Support/` → `Mac`; otherwise `Linux`. Every place the TS code branches on
`process.platform` branches on `Platform` with the mapping `darwin`→`Mac`, `linux`→`Linux`,
`win32`→`Windows` (tool file names such as `mvn.cmd`/`gradlew.bat`/`python.exe`, venv
`Scripts\` vs `bin/`, `;` vs `:` PATH separator, candidate install directories). Unix scripts
are POSIX `sh`; Windows scripts are PowerShell 5.1-compatible (`powershell.exe` ships with
every Windows; `$PSNativeCommandArgumentPassing = 'Legacy'` at the top keeps native-argument
quoting identical under PowerShell 7), written as UTF-8 with BOM. Adapters never write raw
shell text: they produce `LaunchSpec`s and call typed probe helpers, and the renderer/probe
layer emits the platform's syntax.
