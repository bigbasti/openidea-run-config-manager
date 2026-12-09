# OpenIDEA Run Configuration Manager Port — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** An OpenIDEA plugin that lists, creates, edits and runs the run configurations of `.vscode/run.json`, sharing that file and its format with the VS Code extension.

**Architecture:** Rust plugin compiled to a `wasm32-wasip2` component (all file, process and IDE logic) plus two React web pages: a tool window on the **right stripe** that reproduces the VS Code tree (brand icons, state descriptions, hover inline buttons, title toolbar, right-click menu) and the existing React form reused as an IDE dialog. Each run.json configuration is handed to the IDE as an execution configuration `sh <generated script>`, so the IDE's own Run tool window does console, Stop and Rerun.

**Tech Stack:** Rust (edition 2024), `openidea-plugin` SDK tag `v0.1.59` (plugin API 1.22), `serde_json` (`preserve_order`), `regex`; web page: TypeScript, React 18, Vite, Vitest, pnpm.

**Spec:** `docs/superpowers/specs/2026-12-09-openidea-port-design.md` (decisions D1–D6 are referenced below). Behavioural source of truth for every ported function: the VS Code extension at `/Users/Sebastian-Gross/git/run-config-manager` (`src/**`, its jest tests in `test/**`, run `npx jest test/<file>` there to see a case).

## Global Constraints

- Repository: `/Users/Sebastian-Gross/git/openidea-run-config-manager` (already `git init`ed, branch `main`, no remote).
- Plugin id `bigbasti.run-config-manager`, name `Run Configuration Manager`, `engines.openidea = "^1.22"`, `wasm = "dist/plugin.wasm"`.
- SDK dependency: `openidea-plugin = { git = "https://github.com/l0ng-ai/openidea", tag = "v0.1.59" }`.
- Capabilities (D4): required `project.read`, `project.write`, `events`, `storage`; optional `process:sh`, `process:powershell`, `run.output`, `build.read` (no `ide.commands`: user decision 2026-12-09 (revised): plugin-triggered reload deadlocks the host (the IDE refresh re-enters the busy plugin), so no `ide.commands`; not-yet-listed configs get a reload hint and a terminal fallback.) No other capability may be added. Every probe of a tool goes through the typed helpers of `src/probe.rs`, which run the platform shell via `host::run_command` (the long classpath recompute runs via `host::start`, polled under a task, `src/proc.rs`).
- Platforms (D8): macOS, Linux and Windows. `util::platform::current()` decides; adapters never contain shell text. Every test that renders a script or builds a command runs for `Platform::Mac` and `Platform::Windows` (and `Linux` where the TS code distinguishes it).
- run.json location: `<project root>/.vscode/run.json`. Output text must equal `JSON.stringify(file, null, 2) + "\n"`; never change an existing file's `version`; new files use `"version": "1.1.0"`; unknown keys survive every write (D3).
- IDE configuration id rule (D6): `rcm-` + sanitized id (lowercase, chars outside `[a-z0-9._-]` → `-`, max 56 chars), collisions suffixed `-2`, `-3`… in file order; watcher side run id `<ide-id>.watch`.
- Launch script path: `<host::fs::plugin_dir()>/launch/<fnv1a64-hex of project root>/<ide-id>.<sh|ps1>`; every execution configuration is `program = platform.shell_program()` (`sh` / `powershell`), `args = platform.launcher_args(script path)`, `cwd None`, `output_mode Pty`, no `env`, no `debugger`.
- Tool window: `[[contributes.views]] id = "configs"`, `location = "right"` (its own button on the right tool-window stripe), `icon = "icons/toolwindow.svg"` (+ dark variant derived from the TS repo's `media/icon.svg`, monochrome 16×16 like the other stripe icons), `web = "web/tree.html"`, `header = "none"`. It must look like the VS Code "Run Configurations" view (reference: TS repo `src/ui/RunConfigTreeProvider.ts`, `media/live_run_state_example.gif`, `media/example_menu_run_configs.jpg`), drawn with `--openidea-*` theme colours. Native `Body::Tree` is not used: it has no hover inline buttons and no SVG item icons.
- Every host call that can wait on a process runs inside `host::begin_task` (60 s budget) and reports progress.
- Debug and the features listed as out of scope in the spec §1 (quick build actions are **in** scope, Task 22) are not implemented; UI entries for them are removed, not stubbed.
- Commit after every task with a conventional-commit message ending in `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Review Focus

1. **A run.json written by the VS Code extension with fields this port does not model** (monitoring options, `closeTerminalOnExit`, future keys, `groups`) must come back byte-identical after an OpenIDEA edit of an unrelated config, and the VS Code extension must still load it. → Task 2 test `preserves_unknown_keys_and_version`, Task 3 test `edit_keeps_untouched_config_bytes`.
2. **One broken configuration** (bad id, missing `type`, value with NUL, a 10 000-char classpath, env var named `PATH`) must not empty the IDE's whole list (host rule 1) — the others stay runnable and the broken one shows as invalid in the tree. → Task 2 `invalid_entry_isolated`, Task 5 `one_bad_config_does_not_drop_others`, `huge_classpath_stays_in_script`.
3. **run.json edited by hand or by VS Code while OpenIDEA is open** (including a syntax error mid-edit) — tree reloads, a syntax error shows one error node and keeps the last good list runnable, the plugin never overwrites the user's broken file. → Task 3 `syntax_error_keeps_last_good_and_never_writes`, Task 8 `files_changed_rerenders`.
4. **IDE restarted while configs were running** — after restart nothing shows as running. → Task 6 `stale_records_dropped_after_restart`.
5. **Values with quotes, spaces, `$`, backticks, newlines, `%`, `;` and `${env:X}` references** in args, env and paths must reach the program exactly as typed on every platform (env refs expanded by the shell at launch, everything else literal), and Windows run.json paths written by VS Code on Windows (`C:\\work\\api`, `sub\\module`) must resolve. → Task 4 `sh_word_quoting_roundtrip` (real `sh`), `ps_word_quoting_roundtrip` (real `pwsh`, skipped with a printed notice when absent), `windows_paths_join`.

---

## File Structure

```
plugin.toml                      manifest: views, dialog, commands, menus, capabilities
Cargo.toml                       cdylib crate
build.sh                         pnpm build of web-src → web/, then `openidea-plugin build`
src/lib.rs                       Main plugin struct; Plugin, Views, ExecutionConfigurations impls; dispatch only
src/util/hash.rs                 fnv1a64 hex
src/util/platform.rs             Platform detection and per-platform names/paths
src/util/shell.rs                Word/Seg model, sh and PowerShell rendering
src/model/config.rs              RunConfig (JSON object + typed accessors), DependencyEntry
src/model/run_file.rs            RunFile parse / stringify / mutate / merge (D3)
src/model/keys.rs                known base keys and per-type typeOptions keys
src/store.rs                     ConfigStore: read/write .vscode/run.json via Project, last-good cache
src/vars.rs                      ${...} resolution into shell Words
src/envfile.rs                   .env parsing
src/launch/mod.rs                LaunchSpec, LaunchCtx, script rendering
src/launch/ids.rs                IDE id mapping (D6)
src/launch/scripts.rs            script files in plugin_dir, execution configuration list
src/runs/state.rs                RunRecord persistence in storage, heartbeat (D5)
src/runs/controller.rs           start / stop / restart / watcher side runs / run events
src/runs/ready.rs                ready / failure / rebuild patterns (port of readyPatterns.ts)
src/runs/orchestrator.rs         dependsOn + group runs
src/view/tree.rs                 tree model (JSON) sent to the tree page
src/view/commands.rs             handlers for toolbar / inline / context-menu actions and Find Action commands
src/editor/session.rs            dialog session state (storage-backed)
src/editor/bridge.rs             dialog message protocol
src/probe.rs                     typed probes (list_dir, read_text, which, env, run) over the platform shell + Project::sdks
src/adapters/mod.rs              Adapter trait, registry, Detection, StreamingPatch
src/adapters/<type>/…            one module per configuration type
tests/fixtures/<name>/…          sample projects for detection tests (copied from the TS repo's test fixtures where they exist)
tests/golden/<type>.context.json detection context contract (written by Rust tests, read by Vitest)
web-src/                         Vite + React, two pages: tree.html (tool window) and editor.html (dialog)
web-src/src/tree/*.tsx           VS Code-look tree: TreeView, TreeRow, Toolbar, ContextMenu
web-src/src/tree/icons/*.svg     brand icons copied from run-config-manager/media/icons (+ -light variants)
web-src/src/editor/…             form copied from run-config-manager/webview/src
web-src/src/bridge/openidea.ts   replacement for vscodeApi.ts (shared by both pages)
web-src/src/schemas/*.ts         getFormSchema per type (copied from TS adapters)
web-src/src/theme-bridge.css     --vscode-* → --openidea-* variable mapping
web/                             build output (gitignored, packaged)
```

---

### Task 1: Scaffold, toolchain, manifest, empty plugin loads in the IDE

**Files:**
- Create: `Cargo.toml`, `plugin.toml`, `src/lib.rs`, `.gitignore`, `build.sh`, `README.md`, `icon.svg` (copy `media/icon.svg` of the TS repo), `LICENSE` (MIT, copy)

**Interfaces:**
- Produces: `pub struct Main` (`#[derive(Default)]`) implementing `openidea_plugin::Plugin`, registered with `register_plugin!(Main, views, execution_configurations)`; empty `Views` and `ExecutionConfigurations` impls that later tasks fill.

- [ ] **Step 1: Install toolchain** — `curl https://sh.rustup.rs -sSf | sh -s -- -y`, `rustup target add wasm32-wasip2`, `cargo install --locked --git https://github.com/l0ng-ai/openidea --tag v0.1.59 ide-host --bin openidea-plugin`. Expected: `openidea-plugin --version` prints API `1.22`. (Rust is not installed on this machine yet; ask the user before running the rustup installer.)
- [ ] **Step 2: Write the manifest** with the Global Constraints identity/capabilities (both shell capabilities optional, each with a `reasons` line: "Runs your run configurations and probes installed tools on macOS/Linux" / "… on Windows"), `activation = ["on-view:configs", "on-event:files-changed", "on-event:run-exited", "on-event:run-started", "on-event:run-output", "on-startup-finished"]`, `[capabilities.reasons]` one sentence each, and:
  - `[[contributes.views]] id="configs" title="Run Configurations" location="right" icon="icons/toolwindow.svg" web="web/tree.html" header="none"` (create `icons/toolwindow.svg` and `icons/toolwindow_dark.svg`: the play-triangle-in-list motif of `media/icon.svg`, single colour, 16×16 viewBox, ≤ 16 KiB, no scripts)
  - `[[contributes.dialogs]] id="editor" title="Run Configuration" web="web/editor.html" width=1100 height=820`
  - `[[contributes.runConfigurations]] files=[".vscode/run.json"]`
  - commands (all `category = "Run Configurations"`, visible in Find Action): `add`, `refresh`, `open-run-json`, `stop-all`, `auto-create`, `show` (reveals the tool window). The per-item actions are not manifest commands: they arrive as messages from the tree page (web views get no `viewItem.context` menus).
- [ ] **Step 3: Failing test** in `src/lib.rs`: `activate_succeeds` — `MockHost::install(); Main::default().activate(&host.context("bigbasti.run-config-manager")).unwrap();`
- [ ] **Step 4:** `cargo test` → PASS. `mkdir -p web && for p in tree editor; do echo '<!doctype html><title>stub</title>' > web/$p.html; done`; `./build.sh` (runs `[ -d web-src ] && (cd web-src && pnpm install && pnpm build)`; then `openidea-plugin build`) → output ends with `ok` and lists the 4 required and 4 optional capabilities.
- [ ] **Step 5:** `openidea-plugin link`; in OpenIDEA Settings › Plugins allow it; check that the install dialog accepts the optional `process:powershell` on macOS without blocking (record the behaviour in README); the plugin's icon appears on the right tool-window stripe (below the built-in ones, as in the user's screenshot) and opens an empty "Run Configurations" window. Note the result in README "Development" section.
- [ ] **Step 6: Commit** `chore: scaffold OpenIDEA plugin`.

---

### Task 2: run.json model (round-trip safe)

**Files:**
- Create: `src/model/mod.rs`, `src/model/config.rs`, `src/model/run_file.rs`, `src/model/keys.rs`, `tests/fixtures/runjson/vscode-written.json` (a real multi-type run.json: take configs from the TS repo's `test/ConfigStore*.test.ts`/`schema.test.ts` fixtures, add one config with unknown keys `monitoring`, `futureKey`, a `groups` array and `closeTerminalOnExit`)

**Interfaces:**
- Produces:
  - `pub const SCHEMA_VERSION: &str = "1.1.0"`; `pub const KNOWN_TYPES: [&str; 12]`
  - `pub struct RunConfig` wrapping `serde_json::Map<String, Value>`: `from_value(Value) -> Result<RunConfig, String>`, `to_value(&self) -> Value`, `id() -> &str`, `name() -> &str`, `kind() -> &str`, `project_path() -> &str`, `workspace_folder() -> &str`, `env() -> Vec<(String, String)>` (file order), `env_files() -> Vec<String>`, `program_args() -> &str`, `vm_args() -> &str`, `port() -> Option<u16>`, `group() -> Option<&str>`, `depends_on() -> Vec<DependencyEntry>`, `opt_str(key) -> &str` (`""` when absent), `opt_bool(key) -> bool`, `opt_u32(key) -> Option<u32>`, `opt(key) -> Option<&Value>`
  - `pub struct DependencyEntry { pub reference: String, pub delay_seconds: u32 }` (JSON `ref`, `delaySeconds`, clamp 0..=600)
  - `pub struct InvalidConfig { pub index: usize, pub id: Option<String>, pub name: Option<String>, pub reason: String }`
  - `pub struct RunFile`: `empty() -> RunFile`, `parse(&str) -> Result<RunFile, String>`, `to_text(&self) -> String`, `configs(&self) -> (Vec<RunConfig>, Vec<InvalidConfig>)`, `find(&self, id) -> Option<RunConfig>`, `upsert(&mut self, edited: Value) -> Result<RunConfig, String>`, `insert_new(&mut self, cfg: Value)`, `remove(&mut self, id) -> bool`, `set_group(&mut self, id, Option<&str>)`, `rename_group(&mut self, from, to)`, `delete_group(&mut self, path)`, `groups(&self) -> Vec<String>`, `add_group(&mut self, path)`
  - `keys.rs`: `pub const BASE_KEYS: &[&str]` and `pub fn type_option_keys(kind: &str) -> &'static [&'static str]`, transcribed from the zod objects in `src/shared/schema.ts` and `src/shared/types.ts`.

Validity (mirrors zod, only what the port needs): object; `id` non-empty string; `name` non-empty string; `type` in `KNOWN_TYPES`; `typeOptions` object; `env` object of strings when present. Anything else is accepted and preserved.

Merge (`upsert`, D3): starting from the stored object, every key in `BASE_KEYS` and every `typeOptions` key in `type_option_keys(kind)` takes the edited value or is removed when absent from the edit; all other keys stay as stored. A new id appends.

Group semantics: port `src/services/GroupService.ts` and `src/shared/folderPath.ts` (rename/delete apply to the path and every sub-path; deleting a group clears `group` on members, configs survive).

- [ ] **Step 1: Failing tests** in `src/model/run_file.rs`:
  - `roundtrip_is_byte_identical`: `assert_eq!(RunFile::parse(FIXTURE).unwrap().to_text(), FIXTURE)`.
  - `preserves_unknown_keys_and_version`: upsert config A with an edited `name`; config B text slice and `version` unchanged; A still has `monitoring` and `futureKey`.
  - `clearing_known_optional_field_removes_it`: edit without `port` → `port` key gone.
  - `invalid_entry_isolated`: configurations `[valid, {"id":"x"}, valid]` → 2 configs, 1 `InvalidConfig { index: 1, id: Some("x"), reason: <contains "name"> }`.
  - `empty_file_text`: `RunFile::empty().to_text() == "{\n  \"version\": \"1.1.0\",\n  \"configurations\": []\n}\n"`.
  - group tests ported from `test/GroupService.test.ts` and `test/folderPath.test.ts`.
- [ ] **Step 2:** `cargo test model::` → FAIL (not defined).
- [ ] **Step 3: Implement.** `to_text` = `serde_json::to_string_pretty` + `"\n"`; check `JSON.stringify` parity for non-ASCII (no escaping) and `/` (not escaped) — add a fixture value `"Café / ü"`.
- [ ] **Step 4:** `cargo test model::` → PASS.
- [ ] **Step 5: Commit** `feat(model): round-trip safe run.json model`.

---

### Task 3: ConfigStore

**Files:**
- Create: `src/store.rs`

**Interfaces:**
- Consumes: `RunFile`, `RunConfig` (Task 2).
- Produces: `pub enum Loaded { Missing, Ok(RunFile), Broken { error: String, last_good: Option<RunFile> } }`; `pub struct ConfigStore;` with `ConfigStore::load(project: &Project) -> Loaded`, `ConfigStore::save(project: &Project, file: &RunFile) -> Result<(), Error>` and `ConfigStore::mutate(project: &Project, f: impl FnOnce(&mut RunFile) -> Result<(), String>) -> Result<RunFile, String>`. Last good parse cached in storage key `last-good/<fnv(root)>`.

Rules: `save` skips the write when the file already has exactly that text; `mutate` on `Missing` starts from `RunFile::empty()` (creating `.vscode/`); `mutate` on `Broken` returns `Err("run.json has a syntax error: …")` and never writes.

- [ ] **Step 1: Failing tests** (MockHost, root `/p`): `load_missing`, `mutate_creates_file`, `noop_save_does_not_write` (file text unchanged and mock records no write), `syntax_error_keeps_last_good_and_never_writes` (load good, overwrite with `{`, `load` → `Broken{ last_good: Some(..) }`, `mutate` → Err, file still `{`), `edit_keeps_untouched_config_bytes`.
- [ ] **Step 2:** `cargo test store::` → FAIL.
- [ ] **Step 3: Implement** with `Project::read_file` / `exists` / `write_file`.
- [ ] **Step 4:** `cargo test store::` → PASS.
- [ ] **Step 5: Commit** `feat(store): read and write .vscode/run.json`.

---

### Task 4: Platform, shell words, variables, env files

**Files:**
- Create: `src/util/hash.rs`, `src/util/platform.rs`, `src/util/shell.rs`, `src/vars.rs`, `src/envfile.rs`

**Interfaces:**
- Produces:
  - `pub fn fnv1a64_hex(s: &str) -> String` (16 lowercase hex chars)
  - `platform.rs`: `pub enum Platform { Mac, Linux, Windows }` (`Copy`, `Eq`); `Platform::from_plugin_dir(path: &str) -> Platform` (rule D8); `pub fn current() -> Platform` (cached from `host::fs::plugin_dir()`; `#[cfg(test)] pub fn set_for_test(Platform)`); methods `shell_program() -> &'static str` (`"sh"`/`"powershell"`), `shell_capability() -> &'static str` (`"process:sh"`/`"process:powershell"`), `script_ext()` (`"sh"`/`"ps1"`), `launcher_args(script: &str) -> Vec<String>` (Unix `[script]`; Windows `["-NoLogo","-NoProfile","-NonInteractive","-ExecutionPolicy","Bypass","-File",script]`), `probe_args(script: &str) -> Vec<String>` (`["-c",script]` / `["-NoLogo","-NoProfile","-NonInteractive","-Command",script]`), `path_list_sep()` (`':'`/`';'`), `home_var()` (`"HOME"`/`"USERPROFILE"`), `tool(name: &str) -> String` (Windows: `java`→`java.exe`, `node`→`node.exe`, `npm`/`npx`/`yarn`/`pnpm`→`.cmd`, `mvn`/`mvnw`→`.cmd`, `gradle`/`gradlew`→`.bat`, `python`→`python.exe`, `go`→`go.exe`, `docker`→`docker.exe`, `curl`→`curl.exe`, anything else unchanged; Unix unchanged), `venv_bin()` (`"bin"`/`"Scripts"`), `join(base: &str, rel: &str) -> String` (accepts `/` and `\` in `rel`, absolute `rel` wins, Windows output uses `\`, drive-letter absolute detection), `from_ts(name: &str)` mapping `darwin`/`linux`/`win32`.
  - `pub enum Seg { Lit(String), Env(String) }`; `pub struct Word(pub Vec<Seg>)` with `Word::lit(&str)`, `render(&self, p: Platform) -> String`. Unix: literals single-quoted with `'\''`, env as `"${NAME}"`, segments concatenated, empty word `''`. Windows (PowerShell): literals single-quoted with `''`, env as `$env:NAME`, a multi-segment word as `('lit' + $env:NAME + 'lit')`, empty word `''`, and — because native-argument passing is `Legacy` — every `"` in a literal used as a native-program argument is emitted as `\"` with preceding backslashes doubled (MSVCRT rule); `render_arg` applies that, `render` (assignments) does not.
  - `pub struct VarCtx { pub workspace_folder: String, pub cwd: String, pub platform: Platform }`; `pub fn resolve(input: &str, ctx: &VarCtx) -> Word` — `${workspaceFolder}`, `${cwd}`, `${projectPath}` literal; `${userHome}` → `Env(platform.home_var())`; `${VAR}` / `${env:VAR}` → `Env(VAR)`; malformed text stays literal. Same token grammar as `src/utils/resolveVars.ts`.
  - `pub fn split_args(s: &str) -> Vec<String>` — port of `src/adapters/npm/splitArgs.ts`
  - `pub fn parse_dotenv(text: &str) -> Vec<(String, String)>` — port of `parseDotEnv` in `src/services/EnvFileLoader.ts`

- [ ] **Step 1: Failing tests:** ported cases of `test/resolveVars.test.ts` (expectations expressed as rendered words), `test/EnvFileLoader.test.ts` (parse cases), split-args cases from `test/NpmAdapter.build.test.ts`; plus:
  - `platform_detection`: `/Users/x/Library/Application Support/ai.l0ng.openidea/plugins/.data/p` → Mac, `/home/x/.local/share/ai.l0ng.openidea/…` → Linux, `C:\Users\x\AppData\Roaming\ai.l0ng.openidea\…` and `C:/Users/…` and `\\?\C:\…` → Windows.
  - `windows_paths_join`: `join("C:\\work", "api/sub")` → `C:\work\api\sub`; `join("C:\\work", "D:\\other")` → `D:\other`; `join("/w", "sub\\m")` on Mac → `/w/sub/m`.
  - `tool_names`: `Windows.tool("gradlew") == "gradlew.bat"`, `Mac.tool("gradlew") == "gradlew"`.
  - `sh_word_quoting_roundtrip`: for inputs `a b`, `it's`, `$HOME`, `` `x` ``, `line1\nline2`, `50%`, `a;b`, `""`, render for Mac, run `std::process::Command::new("sh").args(["-c", &format!("printf %s {}", w.render_arg(Platform::Mac))])`, assert stdout == input; `${env:RCM_T}` with `RCM_T=v` set on the command → `v`.
  - `ps_word_quoting_roundtrip`: same inputs (plus `say "hi"`) rendered with `render(Platform::Windows)` and evaluated by `pwsh -NoProfile -Command "[Console]::Out.Write(<rendered>)"`, stdout == input; skipped with an `eprintln!` notice when `pwsh` is not on PATH (`brew install powershell` to run it on macOS).
  - `ps_native_arg_escaping`: `render_arg(Windows)` of `say "hi"` → `'say \"hi\"'`, of `a\"b` → `'a\\\"b'`, of `C:\dir\` → `'C:\dir\'` (string assertions; MSVCRT rule).
- [ ] **Step 2:** `cargo test util:: vars:: envfile::` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** → PASS.
- [ ] **Step 5: Commit** `feat: shell words, variable resolution, env files`.

---

### Task 5: Launch scripts and the IDE execution configuration list

**Files:**
- Create: `src/launch/mod.rs`, `src/launch/ids.rs`, `src/launch/scripts.rs`, `src/adapters/mod.rs`, `src/adapters/custom_command.rs` (launch part only; detection in Task 11)
- Modify: `src/lib.rs` (ExecutionConfigurations impl)

**Interfaces:**
- Consumes: Tasks 2–4.
- Produces:
  - `pub struct LaunchCtx { pub root: String, pub workspace_folder_name: String, pub platform: Platform }`
  - `pub struct LaunchSpec { pub cwd: Word, pub env: Vec<(String, Word)>, pub path_prepend: Vec<Word>, pub program: Word, pub args: Vec<Word>, pub files: Vec<(String, String)>, pub on_exit: Option<(Word, Vec<Word>)> }` (`files`: absolute paths under `plugin_dir` + contents, written by the plugin before the script — Tomcat's CATALINA_BASE; `on_exit`: a command run when the run ends or is stopped — Docker's `docker stop`)
  - `pub fn render_script(spec: &LaunchSpec, title: &str, p: Platform) -> String`.
    Unix: `#!/bin/sh`, `# <title>` line, `cd <cwd> || exit 1`, `export K=<word>` per env (in order), `export PATH=<p1>:<p2>:"$PATH"` when prepends exist, then `exec <program> <args…>`; with `on_exit`: `<program> <args…> & child=$!`, `trap 'kill "$child" 2>/dev/null; <on_exit>' TERM INT HUP`, `wait "$child"; status=$?`, `<on_exit>`, `exit $status`.
    Windows: UTF-8 BOM, `# <title>`, `$PSNativeCommandArgumentPassing = 'Legacy'`, `Set-Location -LiteralPath <cwd>`, `$env:K = <word>` per env, `$env:PATH = <p1> + ';' + <p2> + ';' + $env:PATH`, `& <program> <args…>`, `exit $LASTEXITCODE`; with `on_exit`: the call wrapped in `try { … } finally { & <on_exit> }`.
  - `pub trait Adapter { fn kind(&self) -> &'static str; fn label(&self) -> &'static str; fn icon(&self) -> &'static str; fn needs_folder_pick(&self) -> bool { true } fn detect(&self, project: &Project, folder: &str) -> Detection; fn detect_slow(&self, project: &Project, folder: &str, emit: &mut dyn FnMut(StreamingPatch)) {} fn validate(&self, cfg: &RunConfig) -> Vec<FieldError> { vec![] } fn launch(&self, cfg: &RunConfig, ctx: &LaunchCtx) -> Result<LaunchSpec, String>; fn watch_launch(&self, cfg: &RunConfig, ctx: &LaunchCtx) -> Option<LaunchSpec> { None } }`
  - `pub struct Detection { pub defaults: Value, pub context: Value, pub pending: Vec<String> }`, `pub struct StreamingPatch { pub context_patch: Value, pub defaults_patch: Option<Value>, pub resolved: Vec<String> }`, `pub struct FieldError { pub field_key: String, pub message: String }` — JSON shapes identical to `DetectionResult` / `StreamingPatch` in `src/adapters/RuntimeAdapter.ts` and `fieldErrors` in `src/shared/protocol.ts`
  - `pub fn registry() -> &'static [&'static dyn Adapter]`; `pub fn adapter(kind: &str) -> Option<&'static dyn Adapter>`
  - `ids.rs`: `pub fn ide_ids(configs: &[RunConfig]) -> Vec<(String /*config id*/, String /*ide id*/)>`
  - `scripts.rs`: `pub fn script_path(root: &str, ide_id: &str, p: Platform) -> Result<String, Error>`; `pub fn write_script(cfg: &RunConfig, ide_id: &str, ctx: &LaunchCtx, watch: bool) -> Result<String /*path*/, String>`; `pub fn env_for(cfg: &RunConfig, project: &Project, spec_env: Vec<(String, Word)>) -> Vec<(String, Word)>` (order: env files in order, then config `env`, then adapter env; later wins; values through `vars::resolve`; missing env file → skipped and logged); `pub fn execution_list(project: &Project) -> Vec<PluginExecutionConfiguration>`

`execution_list`: empty when `caps::granted(platform.shell_capability())` is false (`src/caps.rs`, created here: `pub fn set(caps: &[String])` called from `Plugin::activate` with `ctx.capabilities`, `pub fn granted(cap: &str) -> bool`; every new instance is activated, so a thread-local is enough); otherwise load store (Broken → last good), write `spec.files`, map ids, write each script (a config whose `launch` errs is left out and logged), emit one entry per config plus `<ide-id>.watch` for configs whose `watch_launch` is `Some`; names truncated to 128 chars (watch entry name: `<name> (watch)`).

Custom command launch (port `src/adapters/custom-command/CustomCommandAdapter.ts` `buildCommand`, which already branches on `process.platform`): Unix program `sh`, args `-c <line>`; Windows program `powershell`, args `-NoProfile -Command <line>` — the configured line resolved through `vars::resolve`. (The user's line is shell text in the user's platform syntax by design, as in VS Code.)

- [ ] **Step 1: Failing tests:**
  - `ids_sanitized_and_unique`: ids `ABC_1`, `abc-1`, 70×`a` → `rcm-abc-1`, `rcm-abc-1-2`, `rcm-` + 56×`a`.
  - `script_renders_env_order_and_path` (Mac): env file `A=1\nB=1`, config env `B=2`, prepend `/opt/node/bin` → script contains, in order, `export A='1'`, `export B='1'`, `export B='2'`, `export PATH='/opt/node/bin':"$PATH"`.
  - `script_renders_env_order_and_path_windows`: same input, prepend `C:\node` → starts with `\u{feff}`, contains in order `$env:A = '1'`, `$env:B = '1'`, `$env:B = '2'`, `$env:PATH = 'C:\node' + ';' + $env:PATH`, ends with `exit $LASTEXITCODE`.
  - `windows_entries_use_powershell`: `set_for_test(Windows)` → every entry `program == "powershell"`, `args[..6] == ["-NoLogo","-NoProfile","-NonInteractive","-ExecutionPolicy","Bypass","-File"]`, script path ends `.ps1`.
  - `on_exit_unix_traps_and_windows_finally`.
  - `missing_shell_capability_gives_empty_list`.
  - `one_bad_config_does_not_drop_others`: run.json with a valid custom-command, an unknown-type entry and a custom-command with an empty command → `execution_list` has exactly the 1 valid entry; each entry (Mac) has `program == "sh"`, `args.len() == 1`, `output_mode == OutputMode::Pty`, `env.is_empty()`.
  - `huge_classpath_stays_in_script`: a custom command line of 20 000 chars → entry args are only the script path, script contains the line.
  - `script_paths_live_in_plugin_dir`: path starts with `host::fs::plugin_dir()` and contains `/launch/<fnv1a64_hex("/p")>/`.
- [ ] **Step 2:** `cargo test launch::` → FAIL.
- [ ] **Step 3: Implement**; wire `ExecutionConfigurations::execution_configurations(root)` to `execution_list` for the project whose root equals `root` (`host::projects()`), returning an empty list for any error.
- [ ] **Step 4:** `cargo test` → PASS. Manual: in a test project write a custom-command config by hand; it appears in OpenIDEA's Run configuration dropdown and runs with output in the Run tool window.
- [ ] **Step 5: Commit** `feat(launch): generated launch scripts as IDE execution configurations`.

---

### Task 6: Run controller and persistent run state

**Files:**
- Create: `src/runs/mod.rs`, `src/runs/state.rs`, `src/runs/controller.rs`
- Modify: `src/lib.rs` (`handle_events`, `activate`)

**Interfaces:**
- Consumes: `scripts::write_script`, `ids::ide_ids`, `ConfigStore`.
- Produces:
  - `pub enum RunPhase { Queued, Preparing, Starting, Running, Rebuilding, Failed, Skipped, Stopping }` (serde lowercase; `Preparing` while the script is generated / classpath recomputed, `Queued`/`Skipped` are set by Task 9, `Rebuilding` by Task 7)
  - `pub struct RunRecord { pub config_id: String, pub ide_id: String, pub op_id: String, pub run_id: Option<String>, pub phase: RunPhase, pub started_ms: u64, pub watch_op_id: Option<String>, pub restart_pending: bool }`
  - `pub struct RunState` (storage key `runs/<fnv(root)>`, JSON array) with `load(root) -> RunState`, `save(&self)`, `get(config_id) -> Option<&RunRecord>`, `upsert(RunRecord)`, `remove_by_op(op_id) -> Option<RunRecord>`, `by_ide_id(ide_id) -> Option<&RunRecord>`
  - `pub fn start(project: &Project, config_id: &str) -> Result<String /*op id*/, String>` — regenerates the script, then `host::start_run_with_options(ide_id, &[], &RunStartOptions { debug: false, output_mode: None })`; a second start of a running config is refused with "already running"
  - `pub fn stop(project: &Project, config_id: &str) -> Result<(), String>` — `host::stop_run(op_id)` for main and watch op; a `NotFound` result drops the record
  - `pub fn restart(project: &Project, config_id: &str)` — stop + `restart_pending = true`; start again on its `run-exited`
  - `pub fn on_event(event: &Event)` — `run-started` → set `run_id`, phase `Running` unless `run.output` is granted (then stays `Starting` for Task 7); `run-exited` → remove record (stop its watch op), start again when `restart_pending`, phase `Failed` kept for 1 render when status ≠ 0 and not killed (tree shows "exited with <code>")
  - Heartbeat (D5): timer id `heartbeat`, 60 000 ms, re-armed while any record exists; storage key `heartbeat-ms`; on `activate`, records are discarded when `now - heartbeat-ms > 150 000`.

- [ ] **Step 1: Failing tests** (MockHost; events built as `Event::Other { kind: "run-started"|"run-exited", data: <json> }`):
  - `start_records_and_launches`: `configuration_runs()[0].1 == "rcm-<id>"`, record phase `Starting`.
  - `double_start_refused`.
  - `exit_removes_record_and_stops_watch`.
  - `restart_starts_again_after_exit`: 2 entries in `configuration_runs()`, 1 in `stopped_runs()`.
  - `stop_unknown_run_drops_record` (mock `stop_run` returning NotFound — if the mock cannot, assert via a record whose op id was never started).
  - `stale_records_dropped_after_restart`: storage `heartbeat-ms` = now − 200 000 plus one record → after `activate`, `RunState::load` is empty; with now − 30 000 the record survives.
  - `heartbeat_rearmed_while_running`: `timers()` contains `heartbeat` after start; `fire_timer("heartbeat")` handled updates `heartbeat-ms`.
- [ ] **Step 2:** `cargo test runs::` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** → PASS.
- [ ] **Step 5: Commit** `feat(runs): start, stop, restart with persistent run state`.

---

### Task 7: Readiness detection and the rebuild watcher

**Files:**
- Create: `src/runs/ready.rs`
- Modify: `src/runs/controller.rs`

**Interfaces:**
- Produces: `pub fn ready_patterns(cfg: &RunConfig) -> Vec<Regex>`, `pub fn failure_patterns(cfg: &RunConfig) -> Vec<Regex>`, `pub fn rebuild_patterns(cfg: &RunConfig) -> Vec<Regex>`, `pub fn signals(text: &str, patterns: &[Regex]) -> bool` — ports of `src/services/readyPatterns.ts` (patterns using JS-only syntax such as lookarounds are rewritten to equivalent `regex` crate syntax; each keeps its jest case). Controller: `run-output` events (`{ runId, configId, stream, text }`, `configId` = IDE id) for a `Starting` record → `Running` on a ready match, `Failed` on a failure match; per-record carry-over of the last partial line (≤ 4 KiB) so a pattern split across chunks still matches. `rebuild_patterns` matches on a `Running` record → `Rebuilding`, the next ready match → `Running`. Watcher: after a successful main start, when `adapter.watch_launch` is `Some`, start `<ide-id>.watch` and store `watch_op_id`; stopping or exit of the main run stops it.

- [ ] **Step 1: Failing tests:** every case of `test/readyPatterns.test.ts`; `ready_match_split_across_chunks`; `without_run_output_capability_running_on_start` (`MockHost::install().with_capabilities(&[…all but run.output])`); `watch_side_run_started_and_stopped` (spring-boot gradle config with `rebuildOnSave: true` — uses Task 13's adapter, so here use a test-only adapter registered via `#[cfg(test)]` hook returning a watch spec).
- [ ] **Step 2:** `cargo test runs::ready runs::controller` → FAIL.
- [ ] **Step 3: Implement**; subscribe `run-output` in `activate` only when `ctx.has("run.output")`.
- [ ] **Step 4:** → PASS.
- [ ] **Step 5: Commit** `feat(runs): readiness detection and rebuild watcher`.

---

### Task 8: Run Configurations tool window (VS Code look)

**Files:**
- Create: `src/view/mod.rs`, `src/view/tree.rs`, `src/view/commands.rs`; `web-src/` (Vite + React 18 + Vitest + pnpm, multi-page: `tree.html`, `editor.html` stub), `web-src/src/bridge/openidea.ts`, `web-src/src/theme-bridge.css`, `web-src/src/tree/{main.tsx,TreeView.tsx,TreeRow.tsx,Toolbar.tsx,ContextMenu.tsx,tree.css,types.ts}`, `web-src/src/tree/icons/` (all `media/icons/*.svg` of the TS repo), `web-src/src/tree/TreeView.test.tsx`
- Modify: `src/lib.rs` (`Views::handle` for view `configs`, `run_command` dispatch), `build.sh` (pnpm build before `openidea-plugin build`)

**Interfaces:**
- Consumes: `ConfigStore`, `RunState`, `runs::controller`, `adapters::adapter(kind)`.
- Produces:
  - Rust: `pub fn tree_model(project: &Project) -> Value`; `pub fn push_tree(project: &Project)` = `host::post_view_message("configs", {cmd:"tree", model})`; every mutation, run event, `files-changed` event and page `ready` ends with `push_tree`. `pub fn on_tree_message(msg: &Value, ctx: &Invocation) -> Result<(), Error>`.
  - Tree model JSON (`web-src/src/tree/types.ts` mirrors it):
    `{ status: { kind: "ok"|"missing"|"broken"|"no-shell", error? }, platform: "mac"|"linux"|"windows", anyRunning: bool, nodes: Node[] }` (`no-shell`: the page shows "Running configurations needs permission to run `sh`" (or `powershell`) with a button posting `{cmd:"toolbar", id:"permissions"}` → `host::open_permissions()`; the list is still shown below it) where
    `Node = { key, kind: "group"|"config"|"invalid"|"dep", label, description?, tooltip?, icon, state?, parent?, children: bool, actions: string[], buildActions: { id, label }[] }` (`buildActions` empty until Task 22 fills it).
    - `icon`: brand name = `computeBrand` of `src/ui/iconForConfig.ts` (npm resolves `npm`/`react`/`vue`/`angular`/`nextjs`/`svelte`/`vite`/`node` from the project's package.json exactly like the TS code), `folder` for groups, `warning` for invalid.
    - `state` / `description` per run phase, same words as `RunConfigTreeProvider.ts`: queued → `Queued` (clock icon), preparing → `Preparing…` (spinning sync, blue), starting → `Starting…` (spinning loader), running → no description, running indicator (green play), rebuilding → `Rebuilding…` (spinning sync, yellow), failed → `Failed` (red error), skipped → `Skipped`; groups `(<count>)`; invalid `(invalid — <short error>)` with tooltip error + first 400 chars of the raw entry.
    - `actions` (inline, in this order, same as VS Code `inline@n`): idle config `run, edit, clone, delete`; running config `restart, stop, edit, clone, delete`; invalid `fix, open, edit, delete`; group `add-item, run-group-sequential`; dep row idle `run`, running `stop`.
    - dep rows: children of a config, one per `dependsOn` entry (`rcm:` refs show the referenced config's name/icon/state; other refs show the ref with description `Not supported in OpenIDEA`).
  - Page → Rust messages: `{cmd:"ready"}`, `{cmd:"action", action, key}`, `{cmd:"toolbar", id}` with `id` in `add, auto-create, stop-all, refresh, open-run-json`, `{cmd:"toggle", key, expanded}` (expansion persisted in storage key `expanded/<fnv(root)>`, port of `CollapseStateStore.ts`).
  - Context-menu entries (right click; same groups and order as the TS `view/item/context` menus, minus debug, monitoring, build/npm/python/go quick actions): config `Run, Stop, Restart | <buildActions of the node, if any> | Edit, Clone, Delete | Add to Group…, Remove from Group` (a build entry posts `{cmd:"action", action:"build:<id>", key}`); group `Run Sequentially, Run in Parallel, Stop Group | Rename…, Delete Group | Add Configuration…`; invalid `Fix…, Open run.json, Delete`.

Look: VS Code tree metrics with IDE colours — 22 px rows, 8 px indent per level + twistie, 16 px brand icon, label then muted description, inline action buttons right-aligned and shown only on row hover/selection (icon buttons 16 px, codicon-like SVGs bundled under `web-src/src/tree/icons/actions/`), selection with `--openidea-bg-selected`, hover `--openidea-bg-hover`. Own top bar (because `header = "none"`): title `RUN CONFIGURATIONS` left, toolbar icons right in the VS Code order `add, auto-create, stop-all (only when anyRunning), refresh, open-run-json`, padded by `--openidea-corner-inset-width/height`. Light/dark brand icon variant chosen from `openidea.theme.dark` and updated on `openidea.onThemeChange`. Keyboard: Up/Down move, Left/Right collapse/expand, Enter runs, F2 edits, Delete deletes (with confirm). Double-click runs.

Handlers (Rust): `run`/`stop`/`restart` → controller; `edit`/`fix` → Task 10 entry point (until then: notify "not yet"); `clone` → `host::input("Name", "<name> (copy)")`, new uuid v4, `insert_new`; `delete` → `host::confirm`; `add-to-group` → `host::pick` over groups + "New group…" (`host::input`); `remove-from-group`; group actions per `GroupService.ts`; `open`/`open-run-json` → `host::open_editor(".vscode/run.json", <selection of that entry when known>)`; `add-item` → Task 10 create flow with the group preset. `activate` calls `host::subscribe_paths("files-changed", &[".vscode/run.json"])`.

- [ ] **Step 1: Failing Rust tests** (`view_messages()` decoded): `tree_groups_nested_and_ordered`, `tree_shows_invalid_and_broken`, `no_shell_status_when_capability_missing`, `state_descriptions_match_vscode` (each phase → exact description string and actions list above), `npm_brand_from_package_json` (react dependency → `react`), `dep_rows_under_config`, `clone_creates_copy_with_new_id` (`answer_next_prompt(Some(&["Copy A"]))`), `delete_requires_confirm`, `group_rename_moves_subgroups`, `files_changed_pushes_tree`, `ready_pushes_tree`, `expansion_persisted`.
- [ ] **Step 2: Failing Vitest tests** `TreeView.test.tsx` (Testing Library, stubbed `window.openidea`): `renders_rows_with_icon_label_description`, `inline_actions_visible_only_on_hover`, `inline_click_posts_action` (`{cmd:"action",action:"run",key:"cfg:1"}`), `context_menu_entries_for_group`, `stop_all_hidden_when_nothing_running`, `enter_runs_selected`, `dark_theme_uses_dark_icon`.
- [ ] **Step 3:** `cargo test view::` and `pnpm vitest run` → FAIL.
- [ ] **Step 4: Implement.**
- [ ] **Step 5:** both PASS; `./build.sh` → `ok`. Manual, side by side with VS Code on the TS repo's sample run.json: stripe icon on the right, same rows/icons/descriptions/inline buttons/toolbar; run and stop a config, output in the Run tool window; edit run.json externally and see the update. Save a screenshot to `docs/screenshots/tree.png`.
- [ ] **Step 6: Commit** `feat(view): VS Code-style run configuration tool window`.

---

### Task 9: Dependencies and group runs

**Files:**
- Create: `src/runs/orchestrator.rs`
- Modify: `src/runs/controller.rs`, `src/view/commands.rs`

**Interfaces:**
- Produces: `pub enum PlanResult { Ok(Vec<String /*config ids in start order*/>), Cycle(Vec<String>), Missing(String) }`; `pub fn plan(root_id: &str, configs: &[RunConfig]) -> PlanResult` (port of the planning half of `src/services/DependencyOrchestrator.ts`, refs `rcm:<id>` only; `launch:`/`task:` refs → `Missing` with message "VS Code launch/task dependencies are not supported in OpenIDEA"); `pub fn start_with_deps(project, config_id)`; group: `run_group(project, path, sequential: bool)`, `stop_group`.

Stepping: an orchestration (storage key `orch/<fnv(root)>`: queue, current step, delay) starts each dependency not already running, waits until its record is `Running` (run event) then arms timer `orch:<root-hash>:<step>` for `delaySeconds * 1000` ms (immediately for 0), and starts the next on the timer. A dependency that exits or turns `Failed` aborts the chain with a notification naming it. `run` of a config with `dependsOn` goes through `start_with_deps`. Sequential group = chain without delays in tree order; parallel = start all.

- [ ] **Step 1: Failing tests:** all cases of `test/DependencyOrchestrator.plan.test.ts` and `test/DependencyOrchestrator.failure.test.ts` (rcm refs); `delay_uses_timer` (`timers()["orch:…"] == 5000` after dep reaches Running); `already_running_dep_not_restarted`; `group_sequential_waits_for_ready`.
- [ ] **Step 2:** `cargo test runs::orchestrator` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** → PASS.
- [ ] **Step 5: Commit** `feat(runs): dependency chains and group runs`.

---

### Task 10: Editor dialog — web page reuse and message bridge

**Files:**
- Create: `web-src/src/editor/` (copy from TS repo `webview/src`: `App.tsx`, `ConfigForm.tsx`, `form/**`, `HelpPanel.tsx`, `LoadingDialog.tsx`, `state.ts`, `styles.css`, `main.tsx`), `web-src/editor.html` (replaces the Task 8 stub), `web-src/src/shared/` (copy `src/shared/{types,formSchema,protocol,folderPath,buildCommandPreview}.ts`), `web-src/src/schemas/index.ts`, `src/editor/mod.rs`, `src/editor/session.rs`, `src/editor/bridge.rs`
- Modify: `web-src/src/bridge/openidea.ts` and `web-src/src/theme-bridge.css` (both created in Task 8)
- Modify: `src/lib.rs` (`Views::handle` for view `editor`, timer `detect-slow`), `src/view/commands.rs` (`add` toolbar/command, `edit`/`fix`/`add-item` actions)
- Do not copy: monitor/network views, `*DownloadDialog.tsx`, `BuildToolSettingsPanel.tsx`, `vscodeApi.ts`. Remove their branches from `App.tsx` and their message variants from the copied `protocol.ts`.

**Interfaces:**
- Consumes: `Adapter::detect/detect_slow/validate`, `ConfigStore::mutate`.
- Produces:
  - Rust → page messages (JSON strings): `{cmd:"init", mode, config, kind, context, pending, workspaceFolderPath}`, `{cmd:"schemaUpdate", kind, context, pending}`, `{cmd:"configPatch", patch, force?}`, `{cmd:"fieldErrors", errors}`, `{cmd:"folderPicked", path}`, `{cmd:"envFilePicked", path}`, `{cmd:"envFilesLoaded", …}` (shape of the TS reply to `loadEnvFiles`), `{cmd:"variablesTested", unresolved, builtins}`, `{cmd:"saved"}`, `{cmd:"error", message}`. Per-type actions (e.g. `recomputeClasspath`, `loadTasks`, `refreshContainers`, `detectPort`, `validateProjectPath`) are added by the adapter tasks via `pub trait EditorActions { fn on_message(&self, cmd: &str, msg: &Value, session: &mut EditorSession) -> Option<Vec<Value>>; }` implemented by adapters that need them.
  - `web-src/src/schemas/index.ts`: `export function schemaFor(kind: RunConfigType, context: Record<string, unknown>): FormSchema` — dispatches to `schemas/<kind>.ts` (added per adapter task).
  - `bridge/openidea.ts` (extended) exports `getVsCodeApi()` with the same `VsCodeApi` interface so `App.tsx` imports change only their path: `postMessage(obj)` → `openidea.postMessage(JSON.stringify(obj))`; incoming text is parsed, `init`/`schemaUpdate` get `schema = schemaFor(kind, context)` added, `saved` calls `openidea.dialog.close()`, then the message is dispatched as `window.dispatchEvent(new MessageEvent("message", { data }))`; `getState`/`setState` keep an in-memory value.
  - `EditorSession` (storage key `editor-session`): `{ mode: "create"|"edit", kind, folder, config_id: Option, context: Value, pending: Vec<String> }`.

Flow: `add` → `host::pick` over registry labels → if `needs_folder_pick`, `host::pick_directory("Project folder", Some(root))` (must be inside the project root, else error notification) → save session → `host::reveal_view("editor")`. `edit`/`fix` tree action (key `cfg:<id>` / `bad:<i>`) → session from the stored config (invalid entries open with their raw object so the user can repair them). `add-item` on a group presets `group`. Page `ready` → `detect` → `init` (create: `defaults` merged with `{ id: uuid, name: <derived>, type, projectPath: <folder relative to root>, workspaceFolder: <root folder name>, env: {}, programArgs: "", vmArgs: "" }`; edit: stored config) → `host::schedule("detect-slow", 1)`; timer → `detect_slow` inside `begin_task`, each patch merged into the session and posted as `schemaUpdate` (+ `configPatch` with `defaults_patch` only for fields still blank, `force: false`). `save` → `validate` → `fieldErrors` or `mutate(upsert)` + `saved` + `push_tree`. `pickFolder` / `pickEnvFile` → `pick_directory` / `pick_file` (paths returned relative to the root when inside it). `testVariables` → one `probe::env` call; unresolved = env refs neither in that output nor in the config's env/env files; builtins `{workspaceFolder: root, userHome: probe::home, cwd}`. `closed` view event → delete session.

Theme: `theme-bridge.css` (started in Task 8 for the tree) defines every `--vscode-*` variable used in `web-src/src/**` (`grep -ohE 'var\(--vscode-[a-zA-Z0-9-]+' -r web-src/src | sort -u`, 75 today) as the closest `--openidea-*` variable (surfaces → `bg*`, text → `fg*`, borders/focus → `border`/`focus-ring`, buttons → `accent`/`fg-on-accent`, errors/warnings → `danger`/`warning`, fonts → `font-ui`/`font-mono`/`font-size`); imported before `styles.css`. Vite (configured in Task 8): `base: "./"`, `build.outDir: "../web"`, `emptyOutDir: true`, inputs `tree.html` and `editor.html`.

- [ ] **Step 1: Failing Rust tests** (MockHost; `view_messages()` decoded as JSON): `add_opens_dialog_after_pick` (`revealed_views() == ["editor"]`), `ready_posts_init_with_context`, `slow_detection_posts_schema_update_on_timer`, `save_validation_errors_posted`, `save_writes_and_closes`, `folder_outside_project_rejected`, `closed_clears_session`.
- [ ] **Step 2: Failing Vitest tests** `web-src/src/bridge/openidea.test.ts`: `init_gets_schema_from_context` (stub `window.openidea`, deliver `{cmd:"init",kind:"custom-command",context:{}}`, assert the dispatched event's `data.schema` equals `schemaFor("custom-command", {})`), `saved_closes_dialog`, `post_message_stringifies`.
- [ ] **Step 3:** `cargo test editor::` and `cd web-src && pnpm vitest run` → FAIL.
- [ ] **Step 4: Implement** (custom-command schema arrives in Task 11; until then `schemaFor` throws for unknown kinds and the test uses a stub registration).
- [ ] **Step 5:** both suites PASS; `./build.sh` → `ok`; manual: Add → Custom Command opens the dialog styled with the IDE theme (light and dark).
- [ ] **Step 6: Commit** `feat(editor): reuse the React form in an IDE dialog`.

---

### Adapter tasks (11–22): shared pattern

Each adapter task ports one type from `/Users/Sebastian-Gross/git/run-config-manager/src/adapters/<type>/` and produces:

1. `src/adapters/<type>/mod.rs` implementing `Adapter` (+ `EditorActions` when the TS editor handled type-specific messages), registered in `registry()`.
2. `detect` / `detect_slow` returning `context` with **exactly** the keys and value shapes of the TS adapter's `detect()` / `detectStreaming()` (read the TS code; the context keys are the contract). File reads via `Project` inside the project; anything outside the project (JDK homes, `~/.m2`, `~/.gradle`, Tomcat homes, nvm/nvm-windows) via the typed `probe::*` helpers. Every `process.platform` branch of the TS code becomes a `Platform` branch (D8); tool file names come from `Platform::tool`, paths from `Platform::join`. Installed tools: `probe::sdks(project, kind)` first (requires `build.read`; when denied fall back to the PATH probe the TS code uses).
3. `validate` = the type's `superRefine` rules in `src/shared/schema.ts`.
4. `launch` = TS `buildCommand` + `prepareLaunch` (env, cwd, extra args) translated into a `LaunchSpec`; JDK/Node selection becomes `path_prepend` / `JAVA_HOME` env exactly as the TS code sets them.
5. `web-src/src/schemas/<type>.ts` = the TS adapter's `getFormSchema(context)` body copied verbatim, with every action/field for out-of-scope features (download buttons, monitoring, network, ports finder, build-tool settings) removed.
6. Fixtures under `tests/fixtures/<type>/…` — reuse the TS tests' inline fixtures.
7. Golden contract: a Rust test `<type>_context_golden` writes the detection context of the main fixture to `tests/golden/<type>.context.json` when `UPDATE_GOLDEN=1` and otherwise asserts equality; `web-src/src/schemas/contract.test.ts` iterates `tests/golden/*.context.json` and asserts `schemaFor(kind, ctx)` matches a stored Vitest snapshot and every `dependsOn.key` in the schema names an existing field.

`src/probe.rs` (created in Task 11, extended later):
- `fn shell(project: &Project, script: &str) -> Result<ProcessOutput, Error>` (private) — `host::run_command(&Command::new(p.shell_program()).args(p.probe_args(script)), Some(project), None)`
- `pub fn run(project: &Project, program: &str, args: &[&str]) -> Result<ProcessOutput, Error>` — one quoted command line through `shell` (Words rendered with `render_arg`)
- `pub fn list_dir(project: &Project, path: &str) -> Vec<String>` — Unix `ls -1A -- <p> 2>/dev/null`; Windows `Get-ChildItem -Force -Name -LiteralPath <p> -ErrorAction SilentlyContinue`; `~` / `%USERPROFILE%`-relative input expanded via `home`
- `pub fn read_text(project: &Project, path: &str) -> Option<String>` — `cat -- <p>` / `Get-Content -Raw -LiteralPath <p>`
- `pub fn which(project: &Project, name: &str) -> Option<String>` — `command -v <n>` / `(Get-Command <n> -ErrorAction SilentlyContinue).Source`
- `pub fn env(project: &Project) -> Vec<(String, String)>` — `env` / `Get-ChildItem env: | ForEach-Object { "$($_.Name)=$($_.Value)" }`
- `pub fn home(project: &Project) -> Option<String>` — from `env`, `HOME` / `USERPROFILE`
- `pub fn sdks(project: &Project, kind: &str) -> Vec<SdkInfo>` — `Project::sdks(Some(kind))`, empty on `Denied`
- `pub fn tool_version(project: &Project, path_or_name: &str, flag: &str) -> Option<String>` — first line of combined stdout/stderr

Every adapter task has the same five steps; each lists only its specifics.

- [ ] Step 1: Failing tests — port every case of the listed jest files (same inputs, same expected command/args/env/context), plus the golden test and the listed extra tests.
- [ ] Step 2: `cargo test adapters::<type>` and `pnpm vitest run` → FAIL.
- [ ] Step 3: Implement Rust module and TS schema.
- [ ] Step 4: Both suites PASS; manual: create, edit and run one config of the type in the IDE against the fixture project.
- [ ] Step 5: Commit `feat(adapters): <type>`.

### Task 11: custom-command (establishes the pattern)

- Port: `custom-command/CustomCommandAdapter.ts` (detection + schema; launch exists since Task 5).
- Tests: `test/CustomCommandAdapter.test.ts`. Create `src/probe.rs` here with tests `probes_use_sh_on_mac` (`on_process("sh", …)` sees `["-c", "ls -1A -- '/x' 2>/dev/null"]` for `list_dir("/x")`) and `probes_use_powershell_on_windows` (`on_process("powershell", …)` sees `-Command` + the `Get-ChildItem` line), one each for `read_text`, `which`, `env`.
- `needs_folder_pick` = false.

### Task 12: npm

- Port: `npm/NpmAdapter.ts`, `detectPackageJson.ts`, `detectNpmFramework.ts`, `splitArgs.ts`; Node installs from `probe::sdks("node")` replacing `detectNodes.ts` / `probeNodesStreaming.ts`, nvm installs via `detectNvm.ts` logic over `probe::list_dir("~/.nvm/versions/node")` on Mac/Linux and the nvm-windows `NVM_HOME` directory (from `probe::env`) on Windows; `nodePath` → `path_prepend` of `<nodePath>/bin` (Unix) or `<nodePath>` (Windows), as in the TS code.
- Tests: `test/NpmAdapter.build.test.ts`, `test/NpmAdapter.detect.test.ts`, `test/NpmAdapter.prepareLaunch.test.ts`, `test/detectNpmFramework.test.ts`, `test/detectNvm.test.ts`; extra `node_path_prepends_bin` (`nodePath: "/opt/node"` → `path_prepend == ["/opt/node/bin"]`).

### Task 13: spring-boot

- Port: `spring-boot/*` (`SpringBootAdapter.ts`, `detectSpringBoot.ts`, `detectBuildTools.ts`, `findBuildRoot.ts`, `findProfiles.ts`, `readServerPort.ts`, `detectDevTools.ts`, `detectCustomLogback.ts`, `recomputeClasspath.ts`, `suggestClasspath.ts`), `java-shared/findMainClasses.ts`, `utils/javaProjectName.ts`. JDKs from `probe::sdks("jdk")` replacing `detectJdks.ts`/`probeJdksStreaming.ts`; Maven from `probe::sdks("maven")`; Gradle via wrapper detection (`gradlew` / `gradlew.bat`) + `probe::list_dir("~/.gradle/wrapper/dists")`.
- `watch_launch` = the `gradle -t :<module>:classes` side task of `startRebuildWatcher`/`shouldStartWatcher` in `ExecutionService.ts`. `recomputeClasspath` action and `recomputeClasspathOnRun` (recompute inside `start` before the script is written, under `begin_task`).
- Tests: `test/SpringBootAdapter.test.ts`, `test/SpringBootAdapter.javaMain.test.ts` (non-netmon cases), `test/findSpringProfiles.test.ts`, `test/findMainClasses.test.ts`, `test/readServerPort.test.ts`, `test/detectDevTools.test.ts`, `test/detectCustomLogback.test.ts`, `test/migrateSpringBoot.test.ts` (only to keep reading legacy shapes), `test/validateBuildProjectPath.test.ts`; extra `jdk_path_sets_java_home_and_path`, `watch_spec_for_gradle_rebuild_on_save`.

### Task 14: java

- Port: `java/JavaAdapter.ts`, `java/detectJavaApp.ts` (reuses Task 13's main-class and JDK helpers — move shared helpers to `src/adapters/java_shared.rs` in this task).
- Tests: `test/JavaAdapter.build.test.ts`, `test/JavaAdapter.detect.test.ts`, `test/resolveJavaProjectName.test.ts`.

### Task 15: quarkus

- Port: `quarkus/QuarkusAdapter.ts`, `detectQuarkus.ts`, `findQuarkusProfiles.ts`.
- Tests: `test/QuarkusAdapter.build.test.ts`, `test/QuarkusAdapter.detect.test.ts`, `test/findQuarkusProfiles.test.ts`.

### Task 16: maven-goal and gradle-task

- Port: `maven-goal/*`, `gradle-task/*` including the `loadTasks` editor action (`discoverGradleTasks.ts`, `discoverMavenGoals.ts`; task discovery runs the build tool via `probe::run` inside `begin_task`). `needs_folder_pick` = false.
- Tests: `test/MavenGoalAdapter.build.test.ts`, `test/GradleTaskAdapter.build.test.ts`, `test/discoverGradleTasks.test.ts`, `test/discoverMavenGoals.test.ts`, `test/gradleConfigCacheAutofix.test.ts`; extra `load_tasks_posts_task_list`.

### Task 17: tomcat

- Port: `tomcat/TomcatAdapter.ts`, `detectTomcat.ts`, `tomcatRuntime.ts`. CATALINA_BASE setup that the TS `prepareLaunch` does with file writes becomes `LaunchSpec.files` under `<plugin_dir>/tomcat/<ide-id>/` (written by the plugin; `plugin_dir` needs no capability). Tomcat is started through `bin/catalina.sh run` / `bin\catalina.bat run` per platform, as the TS runtime does. Tomcat homes are found via `probe::list_dir` over the TS candidate directories for the current platform. `watch_launch` as in Task 13.
- Tests: `test/detectTomcat.test.ts` and the Tomcat cases of `test/ExecutionService.test.ts`; extra `catalina_base_files` (`spec.files` contains `<plugin_dir>/tomcat/<ide-id>/conf/server.xml` with the configured `httpPort`), `windows_uses_catalina_bat`.

### Task 18: python

- Port: `python/*` (`PythonAdapter.ts`, `buildPythonCommand.ts`, `detectFrameworks.ts`, `findEntryPoints.ts`, `findAsgiApps.ts`, `detectPythonPort.ts`, `checkDependencies.ts`, `frameworkCommands.ts`). Interpreters from `probe::sdks("python")` plus project venvs (`.venv`, `venv`) replacing `detectPythons.ts`/`probePythonsStreaming.ts`. Keep the `createVenv` / `pipInstall` editor actions (they run `<python> -m venv` / `-m pip install` via `probe::run` inside `begin_task`; venv interpreter at `<venv>/bin/python` or `<venv>\Scripts\python.exe`); drop `detectPipProxy`.
- Tests: `test/PythonAdapter.build.test.ts`, `test/PythonAdapter.detect.test.ts`, `test/buildPythonCommand.test.ts`, `test/detectFrameworks.test.ts`, `test/findEntryPoints.test.ts`, `test/detectPythonPort.test.ts`, `test/probePythonVersion.test.ts`.

### Task 19: go

- Port: `go/GoAdapter.ts`, `findGoMains.ts`; toolchains from `probe::sdks("go")` replacing `detectGos.ts`/`probeGosStreaming.ts`/`probeGoVersion.ts`.
- Tests: the Go jest files in `test/` (`grep -l GoAdapter test/*`).

### Task 20: docker

- Port: `docker/DockerAdapter.ts`, the container listing/inspect parts of `services/DockerService.ts`, `services/containerMatch.ts`, `services/dockerConfigHealer.ts` (auto-relink by container name, always on — there is no settings page in this port). Container list via `probe::run("docker", &["ps", "-a", "--format", "{{json .}}"])`; `refreshContainers` / `inspectContainer` editor actions. Launch: `docker start -a <id>` (as the TS adapter's attach semantics); Stop of the run must also `docker stop` the container — implement with `LaunchSpec.on_exit = docker stop <id>` (Unix trap / PowerShell `finally`, Task 5).
- Tests: `test/DockerAdapter.test.ts`, `test/DockerService.test.ts` (listing/parsing cases), `test/containerMatch.test.ts`, `test/dockerConfigHealer.test.ts`; extra `stop_stops_container_both_platforms` (Mac script has the trap with the quoted id; Windows script has the `finally` block).

### Task 21: http-request

- Port: `http-request/HttpRequestAdapter.ts` schema/validation, `services/buildCurlCommand.ts`, `shared/curl.ts`. Launch runs the `curl` argv built by `buildCurlCommand` (`-i` for status line and headers) — the response is the run's console output. `copyCurl` action → `host::copy_to_clipboard` is **not** available (no `clipboard` capability): the action posts the command back and the page shows it in a read-only box with its own copy button (web `navigator.clipboard` also needs `clipboard`, so the user selects + copies). `needs_folder_pick` = false.
- Tests: `test/HttpRequestAdapter.test.ts`, `test/buildCurlCommand.test.ts`, `test/curl.test.ts`, `test/httpHeaderSuggestions.test.ts` (schema side, Vitest).

### Task 22: Quick build actions

**Files:**
- Create: `src/build_actions.rs`
- Modify: `src/view/tree.rs` (fill `buildActions`), `src/view/commands.rs` (`build:<id>` action), `web-src/src/tree/ContextMenu.tsx` (render the build section), `src/launch/scripts.rs` (shared script writer)

**Interfaces:**
- Consumes: `RunConfig`, adapters' `launch` (for cwd / env / JDK, Node, Python, Go selection), `scripts::env_for`, `render_script`.
- Produces:
  - `pub struct BuildAction { pub id: &'static str, pub label: &'static str }`
  - `pub fn actions_for(cfg: &RunConfig, project: &Project) -> Vec<BuildAction>` — which menu a config gets, port of `resolveBuildContext` / `resolveNpmContext` / `resolvePythonContext` / `resolveGoContext` in `src/services/buildActions.ts`: Maven configs `maven.clean`, `maven.build`, `maven.test`; Gradle configs `gradle.clean`, `gradle.build`, `gradle.test`; npm `npm.install`, `npm.update`, `npm.prune`; python `python.installEditable`, `python.installRequirements`, `python.upgrade`, `python.freeze`, `python.list` (only the ones the TS code offers for the detected manifest); go `go.modTidy`, `go.modDownload`, `go.build`, `go.test`; none for docker, custom-command, http-request and tomcat with build tool `none`. Labels = `buildActionLabel` / `npmActionLabel` / `pythonActionLabel` / `goActionLabel`.
  - `pub fn action_spec(cfg: &RunConfig, action: &str, project: &Project) -> Result<LaunchSpec, String>` — binary + args from `buildCommandFor` / `npmCommandFor` / `pythonCommandFor` / `goCommandFor`, cwd and env (incl. `JAVA_HOME`, Node/Python/Go PATH prepends, env files) as the TS `runBuildActionFor` passes them to `ShellExecution`.
  - `pub fn run_action(cfg_id: &str, action: &str, project: &Project) -> Result<(), String>` — writes `<plugin_dir>/launch/<root-hash>/<ide-id>.action.<action>.sh` and opens it with `host::open_terminal_session(key, title, &Command::new(p.shell_program()).args(p.launcher_args(&script)))` (`.ps1` on Windows), key `action:<ide-id>:<action>` (a still-running action of the same key is focused, not started twice), title `<config name> · <label>` (same as the VS Code task name).

- [ ] **Step 1: Failing tests:** every case of `test/buildActions.test.ts` (context resolution and argv), plus `menu_entries_per_type` (one config of each of the 12 types → expected `actions_for` ids), `maven_build_uses_config_jdk` (script contains `export JAVA_HOME='<jdkPath>'` and the `mvn`/`mavenPath` argv), `action_opens_terminal_once_per_key` (second call with the same key opens no second session), `tree_node_carries_build_actions`, and Vitest `context_menu_shows_build_section` (entries between Restart and Edit, separated).
- [ ] **Step 2:** `cargo test build_actions view::` and `pnpm vitest run` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** PASS; manual: right-click a Gradle Spring Boot config → Clean/Build/Test open a terminal tab running `./gradlew :<module>:clean` with the config's JDK; npm Install, Python Freeze and Go Test likewise.
- [ ] **Step 5: Commit** `feat: quick build actions`.

### Task 23: Auto-create configurations, packaging, docs

**Files:**
- Create: `src/scanner.rs`; Modify: `src/view/commands.rs`, `README.md`, `build.sh`

**Interfaces:**
- Consumes: every adapter's `detect`.
- Produces: `pub fn scan(project: &Project) -> Vec<Value /*new configs*/>` — port of `src/services/ProjectScanner.ts` (same candidate folders, skip folders already covered by a config of the same type, same naming via `deriveDefaultName`), run under `begin_task`; command `auto-create` shows `host::pick_many` of the found configs and inserts the chosen ones.

- [ ] **Step 1: Failing tests:** cases of `test/ProjectScanner.test.ts` and `test/deriveDefaultName.test.ts`; `auto_create_inserts_only_picked`.
- [ ] **Step 2:** `cargo test scanner::` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4:** → PASS. `./build.sh` then `openidea-plugin pack` (see upstream `docs/en/plugins/publishing/packaging.mdx` for the exact subcommand) → `bigbasti.run-config-manager-0.1.0.oiplugin`; install it from disk into the IDE and smoke-test: open the TS repo, list, add a Spring Boot and an npm config, run both, stop, run a quick build action, edit run.json externally, see the tree update. Repeat the same smoke test on a Windows machine (or VM) with OpenIDEA installed — the user provides it; record the results in README, and file any Windows-only failure as a follow-up task rather than skipping it silently. README: features, capabilities and why, shared-file compatibility notes, out-of-scope list, development loop.
- [ ] **Step 5: Commit** `feat: auto-create configurations; packaging and docs`.
