//! Go: `go run`, `go test`, `go build`, `go install` or a custom `go` command.
//! Port of `src/adapters/go/GoAdapter.ts` (detect, detectStreaming, buildCommand, prepareLaunch)
//! with `findGoMains.ts` ([`mains`]); the installations come from the IDE's Go SDKs
//! ([`toolchains`], replacing `detectGos.ts` / `probeGosStreaming.ts` / `probeGoVersion.ts`).
//!
//! Launching never probes: the executable is derived from `goPath`. Debugging (`run` and `test`):
//! the IDE's Debug attaches Delve to the binary `go` builds; the tree's Debug runs `go run`
//! under `dlv debug --headless` for the user to attach to. Not ported: the `goExtensionMissing`
//! context key and its banner.

use openidea_plugin::{host, LogLevel, Project};
use serde_json::{json, Value};

use super::java_shared::fs::Fs;
use super::java_shared::{args_of, path_word, sub_path};
use super::{Adapter, Detection, FieldError, StreamingPatch};
use crate::launch::{debug_port, DebugKind, LaunchCtx, LaunchSpec};
use crate::model::RunConfig;
use crate::util::shell::{Seg, Word};
use crate::vars::{resolve, VarCtx};

pub mod mains;
pub mod toolchains;

pub struct Go;

const GO_FIELD: &str = "typeOptions.goPath";
const PACKAGE_FIELD: &str = "typeOptions.packagePath";
const BUILD_ROOT_FIELD: &str = "typeOptions.buildRoot";

const LAUNCH_MODES: [&str; 5] = ["run", "test", "build", "install", "custom"];

/// `replace(/[/\\]$/, '')`: one trailing separator.
pub(crate) fn without_trailing_sep(mut w: Word) -> Word {
    if let Some(Seg::Lit(l)) = w.0.last_mut() {
        if l.ends_with(['/', '\\']) {
            l.pop();
        }
    }
    w
}

impl Adapter for Go {
    fn kind(&self) -> &'static str {
        "go"
    }

    fn label(&self) -> &'static str {
        "Go"
    }

    /// `detect()`: the defaults; the module, main packages and installations stream in
    /// ([`Adapter::detect_slow`]).
    fn detect(&self, _project: &Project, _folder: &str) -> Detection {
        Detection {
            defaults: json!({
                "type": "go",
                "typeOptions": {
                    "launchMode": "run",
                    "goPath": "",
                    "packagePath": "",
                    "testArgs": "./...",
                    "outputPath": "",
                    "customArgs": "",
                    "buildRoot": "",
                    "race": false,
                    "colorOutput": true,
                }
            }),
            context: json!({"gos": [], "mainPackages": [], "moduleName": ""}),
            pending: vec![BUILD_ROOT_FIELD.into(), PACKAGE_FIELD.into(), GO_FIELD.into()],
        }
    }

    /// `detectStreaming`: `go.mod`'s module, the main packages, then the installations (paths,
    /// then versions).
    fn detect_slow(&self, project: &Project, folder: &str, emit: &mut dyn FnMut(StreamingPatch)) {
        let fs = Fs::new(project);
        let dir = fs.abs(folder);
        // The module root is the project folder (blank): its spinner ends at once.
        emit(StreamingPatch { context_patch: json!({}), defaults_patch: None, resolved: vec![BUILD_ROOT_FIELD.into()] });
        if let Some(module) = fs.read_in(&dir, "go.mod").as_deref().and_then(mains::module_name) {
            host::log(LogLevel::Debug, &format!("go: module={module}"));
            emit(StreamingPatch { context_patch: json!({"moduleName": module}), defaults_patch: None, resolved: vec![] });
        }

        let found_mains = mains::find_go_mains(&fs, &dir, &mut mains::ReadBudget::new());
        host::log(LogLevel::Debug, &format!("go: mainPackages={}", found_mains.len()));
        emit(StreamingPatch {
            context_patch: json!({"mainPackages": found_mains}),
            defaults_patch: (found_mains.len() == 1).then(|| json!({"typeOptions": {"packagePath": found_mains[0]}})),
            resolved: vec![PACKAGE_FIELD.into()],
        });
        let options: Vec<Value> = found_mains.iter().map(|m| json!({"value": m, "label": m})).collect();
        emit(StreamingPatch { context_patch: json!({"mainPackageOptions": options}), defaults_patch: None, resolved: vec![] });

        let found = toolchains::detect_gos(project);
        emit(StreamingPatch {
            context_patch: json!({"gos": found.iter().map(toolchains::GoInstall::path_only).collect::<Vec<_>>()}),
            defaults_patch: found.first().map(|g| json!({"typeOptions": {"goPath": g.path}})),
            resolved: vec![],
        });
        if found.is_empty() {
            emit(StreamingPatch { context_patch: json!({}), defaults_patch: None, resolved: vec![GO_FIELD.into()] });
            return;
        }
        let enriched: Vec<Value> = toolchains::probe_versions(project, &found).iter().map(toolchains::GoInstall::to_json).collect();
        emit(StreamingPatch { context_patch: json!({"gos": enriched}), defaults_patch: None, resolved: vec![GO_FIELD.into()] });
    }

    /// `GoLaunchModeSchema`.
    fn validate(&self, cfg: &RunConfig) -> Vec<FieldError> {
        let mode = cfg.opt("launchMode").and_then(Value::as_str).unwrap_or("");
        if LAUNCH_MODES.contains(&mode) {
            return vec![];
        }
        vec![FieldError { field_key: "typeOptions.launchMode".into(), message: "Launch mode must be run, test, build, install or custom".into() }]
    }

    /// `buildCommand` + `prepareLaunch` (colour variables, `GOROOT`, `PATH`) + `buildCwd`.
    fn launch(&self, cfg: &RunConfig, ctx: &LaunchCtx) -> Result<LaunchSpec, String> {
        let p = ctx.platform;
        let project_dir = p.join(&ctx.root, cfg.project_path());
        let vars = VarCtx { workspace_folder: ctx.root.clone(), cwd: project_dir.clone(), platform: p };

        let mut env: Vec<(String, Word)> = Vec::new();
        // `colorOutput !== false`
        if cfg.opt("colorOutput").and_then(Value::as_bool) != Some(false) {
            for (k, v) in [("FORCE_COLOR", "1"), ("CLICOLOR_FORCE", "1"), ("TERM", "xterm-256color")] {
                env.push((k.to_string(), Word::lit(v)));
            }
        }
        let go_path = cfg.opt_str("goPath").trim();
        let mut path_prepend = Vec::new();
        let program = if go_path.is_empty() {
            Word::lit(&p.tool("go"))
        } else {
            let root = without_trailing_sep(path_word(go_path, &vars));
            env.push(("GOROOT".to_string(), root.clone()));
            path_prepend.push(sub_path(&root, "bin", p));
            sub_path(&root, &format!("bin/{}", p.tool("go")), p)
        };

        let race: Vec<Word> = if cfg.opt_bool("race") { vec![Word::lit("-race")] } else { vec![] };
        let tool_flags = args_of(cfg.vm_args(), &vars);
        let package = || {
            let pkg = cfg.opt_str("packagePath").trim();
            resolve(if pkg.is_empty() { "." } else { pkg }, &vars)
        };
        let mut args = Vec::new();
        match cfg.opt("launchMode").and_then(Value::as_str).unwrap_or("") {
            "run" => {
                args.push(Word::lit("run"));
                args.extend(race);
                args.extend(tool_flags);
                args.push(package());
                args.extend(args_of(cfg.program_args(), &vars));
            }
            "test" => {
                let test_args = cfg.opt_str("testArgs");
                args.push(Word::lit("test"));
                args.extend(race);
                args.extend(tool_flags);
                args.extend(args_of(if test_args.trim().is_empty() { "./..." } else { test_args }, &vars));
            }
            "build" => {
                args.push(Word::lit("build"));
                args.extend(race);
                let out = cfg.opt_str("outputPath").trim();
                if !out.is_empty() {
                    args.extend([Word::lit("-o"), resolve(out, &vars)]);
                }
                args.extend(tool_flags);
                args.push(package());
            }
            "install" => {
                args.push(Word::lit("install"));
                args.extend(tool_flags);
                args.push(package());
            }
            "custom" => args.extend(args_of(cfg.opt_str("customArgs"), &vars)),
            other => return Err(format!("unknown Go launch mode \"{other}\" (expected run, test, build, install or custom)")),
        }

        let build_root = cfg.opt_str("buildRoot");
        let cwd = if build_root.trim().is_empty() { Word::lit(&project_dir) } else { path_word(build_root, &vars) };
        Ok(LaunchSpec { cwd, env, path_prepend, program, args, files: vec![], on_exit: None })
    }

    /// `run` and `test` start a binary the debugger can attach to.
    fn debugger(&self, cfg: &RunConfig) -> Option<DebugKind> {
        matches!(launch_mode(cfg), "run" | "test").then(|| DebugKind::Go { port: debug_port(cfg, 2345) })
    }

    /// `dlv debug <package> --headless --listen 127.0.0.1:<port>` (`run` only): Delve builds and
    /// starts the program and waits for a client (`--continue` starts it right away).
    fn debug_launch(&self, cfg: &RunConfig, ctx: &LaunchCtx) -> Option<Result<LaunchSpec, String>> {
        if self.debugger(cfg).is_none() {
            return None;
        }
        if launch_mode(cfg) != "run" {
            return Some(Err("Debug of go test from the Run Configurations window is not supported: use the IDE's Debug action on the configuration.".into()));
        }
        Some(self.launch(cfg, ctx).map(|spec| dlv_launch(cfg, ctx, spec)))
    }
}

fn launch_mode(cfg: &RunConfig) -> &str {
    cfg.opt("launchMode").and_then(Value::as_str).unwrap_or("")
}

/// `go run [-race] <flags> <pkg> <args>` as `dlv debug <pkg> --headless … [--build-flags=…] -- <args>`.
fn dlv_launch(cfg: &RunConfig, ctx: &LaunchCtx, mut spec: LaunchSpec) -> LaunchSpec {
    let p = ctx.platform;
    let project_dir = p.join(&ctx.root, cfg.project_path());
    let vars = VarCtx { workspace_folder: ctx.root.clone(), cwd: project_dir, platform: p };
    let mut build: Vec<Word> = Vec::new();
    if cfg.opt_bool("race") {
        build.push(Word::lit("-race"));
    }
    build.extend(args_of(cfg.vm_args(), &vars));
    let pkg = cfg.opt_str("packagePath").trim();
    let mut args = vec![
        Word::lit("debug"),
        resolve(if pkg.is_empty() { "." } else { pkg }, &vars),
        Word::lit("--headless"),
        Word::lit(&format!("--listen=127.0.0.1:{}", debug_port(cfg, 2345))),
        Word::lit("--api-version=2"),
        Word::lit("--accept-multiclient"),
        Word::lit("--continue"),
    ];
    if !build.is_empty() {
        args.push(super::java_shared::prefixed("--build-flags=", super::java_shared::joined(build, " ")));
    }
    let program_args = args_of(cfg.program_args(), &vars);
    if !program_args.is_empty() {
        args.push(Word::lit("--"));
        args.extend(program_args);
    }
    // `go install` puts dlv into `~/go/bin`, which is often not on the IDE's PATH.
    spec.path_prepend.push(Word(vec![Seg::Env(p.home_var().into()), Seg::Lit(if p.is_windows() { "\\go\\bin".into() } else { "/go/bin".into() })]));
    LaunchSpec { program: Word::lit("dlv"), args, ..spec }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_detect;
