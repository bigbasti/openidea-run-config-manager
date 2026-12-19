# HTTP Request Placeholders Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `{NAME:DEFAULT}` placeholders in every text field of an HTTP request, asked for in a dialog before a tree Run, last values remembered.

**Architecture:** A pure module finds and substitutes placeholders in a config's `typeOptions`. Values come from one place, the per-project remembered map in plugin storage, falling back to defaults; the adapter's `launch` / copy preview and the response panel's URL substitute with it, so every start path (tree, IDE widget, groups) agrees. A tree Run of a request with placeholders opens a new web dialog instead; its Run stores the values and starts the request through the normal start.

**Tech Stack:** Rust (wasm plugin, `openidea_plugin` SDK, `regex`, `serde_json`), React + Vite + vitest pages.

**Spec:** `docs/superpowers/specs/2026-12-19-http-placeholders-design.md`

## Global Constraints

- Pattern: `(?:^|[^$])\{([A-Za-z_][A-Za-z0-9_.-]*):([^}]*)\}` semantics — a `{` right after `$` is no placeholder; colon required; default ends at the first `}`.
- Remembered values: plugin storage key `http-placeholders:<root>`, JSON object name → value. Never written to run.json.
- Dialog id `placeholders`, page `web/placeholders.html`, title "Request Placeholders".

## Review Focus

- JSON body `{"a":1}` and `${env:X}` must stay untouched (Task 1 test).
- The same name in URL and header with different defaults: one row, first default wins (Task 1 test).
- A remembered value for a name no longer in the request is kept in storage but not shown (Task 2 test).
- Placeholders inside query rows / header keys / nested auth objects are substituted (Task 1 test).
- Cancel / closing the dialog starts nothing and keeps old remembered values (Task 3 test).

---

### Task 1: Placeholder parsing and substitution

**Files:**
- Create: `src/adapters/http_request/placeholders.rs` (+ `mod placeholders;` in `mod.rs`, `pub`)

**Interfaces:**
- Produces:
  - `pub struct Placeholder { pub name: String, pub default: String }`
  - `pub fn find(cfg: &RunConfig) -> Vec<Placeholder>` — distinct names, first-seen order, over all strings of `typeOptions` (walk the JSON in key order serde gives; `url` first is enough for tests).
  - `pub fn substitute(cfg: &RunConfig, values: &HashMap<String, String>) -> RunConfig` — every string in `typeOptions` with placeholders replaced (missing name → its default).
  - `pub fn substitute_str(s: &str, values: &HashMap<String,String>) -> String`.

- [ ] Tests (in the module): `find` on URL `https://a-{ENV:dev}.x.de/{ENV:prod}/{ID:}` → `[ENV/dev, ID/""]`; body `{"a":1}` and `${env:HOME}` → none; header value `Bearer {TOKEN:abc}`, query value `{PAGE:1}`, `authBasic.username` `{USER:me}` found; `substitute` with `{ENV:"prod"}` gives `https://a-prod.x.de/prod/` and keeps `${env:HOME}` literal.
- [ ] Run `cargo test --lib placeholders` → FAIL; implement; → PASS.

### Task 2: Remembered values and use at launch

**Files:**
- Modify: `src/adapters/http_request/placeholders.rs`, `src/adapters/http_request/mod.rs` (`launch`, copy preview at ~263), `src/httpview/mod.rs` (`begin` URL)

**Interfaces:**
- Produces: `pub fn remembered(root: &str) -> HashMap<String,String>`, `pub fn remember(root: &str, values: &HashMap<String,String>)` (merges into the stored map), `pub fn resolved(root: &str, cfg: &RunConfig) -> RunConfig` (= `substitute(cfg, &remembered(root))`, cfg unchanged when `find` is empty).

- [ ] Test (`src/adapters/http_request/tests.rs`): with `remember("/p", {ENV:"prod"})`, the launch spec / script of a request with URL `https://a-{ENV:dev}.de` contains `https://a-prod.de`; without remembering it contains `https://a-dev.de`; remembering `{OLD:"x"}` then `{ENV:"y"}` keeps both keys.
- [ ] Test (`src/httpview/tests.rs`): a panel request with `{ENV:dev}` in the URL shows the substituted URL in the response.
- [ ] Implement: `launch` and the preview build from `resolved(&ctx.root, cfg)`; `httpview::begin` uses `resolved(root, cfg)` for `url_of`.
- [ ] `cargo test --lib` → PASS.

### Task 3: The dialog (plugin side) and the tree gate

**Files:**
- Create: `src/adapters/http_request/dialog.rs` (or `src/placeholders_dialog.rs`)
- Modify: `src/lib.rs` (render/handle routing), `src/view/commands.rs` (`"run"` action), `plugin.toml` (`[[contributes.dialogs]] id="placeholders" title="Request Placeholders" web="web/placeholders.html" width=560 height=480`)

**Interfaces:**
- Produces: `pub const DIALOG: &str = "placeholders"`; `pub fn open(project: &Project, cfg: &RunConfig) -> Result<(), String>`; `pub fn on_view_event(event: ViewEvent, ctx: &Invocation)`.
- Protocol: page → `{cmd:"ready"}`, `{cmd:"run", values:{name:value}}`, `{cmd:"cancel"}`; plugin → `{cmd:"placeholders", name:<config name>, rows:[{name, default, value}]}` where `value` = remembered else default. Pending `{root, configId}` kept in storage key `placeholders-dialog`.
- On `run`: `remember`, `host::close_view(DIALOG)` if the SDK has it (else the page closes itself via the bridge), then `runs::start_with_deps(project, id)`; errors → notification. On `cancel` / closed: clear pending.

- [ ] Tests: tree action `run` on a request with placeholders reveals `placeholders` and starts nothing (RunState has no record); `ready` posts rows with remembered/default values; `run` with values stores them and starts (record exists, script has the values); `cancel` starts nothing and leaves storage unchanged; a request without placeholders starts right away.
- [ ] Implement; `cargo test --lib` → PASS.

### Task 4: The dialog page

**Files:**
- Create: `web-src/placeholders.html`, `web-src/src/placeholders/{main.tsx,PlaceholdersApp.tsx,placeholders.css,PlaceholdersApp.test.tsx}`
- Modify: `web-src/vite.config.ts` (input `placeholders`), `web-src/src/schemas/http-request.ts` (URL help mentions `{NAME:DEFAULT}`)

- [ ] Test: posts `ready`; on `placeholders` message shows one labelled input per row prefilled with `value`; editing and clicking Run posts `{cmd:"run", values}`; Enter in an input submits; Cancel posts `cancel`.
- [ ] Implement following `ports` (bridge `onMessage`/`post`, theme-bridge CSS); `pnpm test` and `pnpm build` → PASS.

### Task 5: Verify and commit
- [ ] `cargo test --lib`, `cd web-src && pnpm test && pnpm build`, `./build.sh` if it is the packaging step; commit.
