//! npm / yarn / pnpm scripts: `<pm> run <script> [-- args]`, with an optional Node install put first on `PATH`.
//! Port of `src/adapters/npm/NpmAdapter.ts` (detect, detectStreaming, buildCommand, prepareLaunch).

use openidea_plugin::{host, LogLevel, Project};
use serde_json::{json, Value};

use super::{Adapter, Detection, FieldError, StreamingPatch};
use crate::launch::{DebugKind, LaunchCtx, LaunchSpec};
use crate::model::RunConfig;
use crate::util::platform::Platform;
use crate::util::shell::{Seg, Word};
use crate::vars::{resolve, split_args, VarCtx};

pub mod framework;
pub mod nodes;
pub mod package_json;

use framework::detect_npm_port;
use package_json::read_package_json_info;

pub struct Npm;

const PACKAGE_MANAGERS: [&str; 3] = ["npm", "yarn", "pnpm"];

/// The field whose options stream in (the spinner of the form).
const NODE_FIELD: &str = "typeOptions.nodePath";

/// `<node install>/bin` (Unix) or the install itself (Windows: `node.exe` is at the root).
/// A leading `~` is the user's home; `${VAR}`s stay environment references.
pub(crate) fn node_bin_dir(node_path: &str, vars: &VarCtx) -> Word {
    let p = vars.platform;
    let mut segs: Vec<Seg> = Vec::new();
    match node_path.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => {
            segs.push(Seg::Env(p.home_var().to_string()));
            segs.extend(resolve(rest, vars).0);
        }
        _ => segs.extend(resolve(node_path, vars).0),
    }
    if !p.is_windows() {
        match segs.last_mut() {
            Some(Seg::Lit(last)) => {
                let kept = last.trim_end_matches('/').len();
                last.truncate(kept);
                last.push_str("/bin");
            }
            _ => segs.push(Seg::Lit("/bin".to_string())),
        }
    }
    Word(segs)
}

impl Adapter for Npm {
    fn kind(&self) -> &'static str {
        "npm"
    }

    fn label(&self) -> &'static str {
        "npm / Node.js"
    }

    fn detect(&self, project: &Project, folder: &str) -> Detection {
        let info = read_package_json_info(project, folder);
        // Without a usable package.json the form still opens, with blank script and the default manager.
        let (scripts, script, pm) = match &info {
            Some(i) => (i.scripts.clone(), i.default_script.clone(), i.package_manager),
            None => (Vec::new(), String::new(), "npm"),
        };
        let mut defaults = json!({
            "type": "npm",
            "typeOptions": {"scriptName": script, "packageManager": pm, "nodePath": ""}
        });
        if info.is_some() {
            if let Some(port) = detect_npm_port(project, folder, &script).filter(|p| *p > 0) {
                defaults["port"] = json!(port);
            }
        }
        Detection { defaults, context: json!({"scripts": scripts}), pending: vec![NODE_FIELD.to_string()] }
    }

    fn detect_slow(&self, project: &Project, folder: &str, emit: &mut dyn FnMut(StreamingPatch)) {
        // Phase 1: the scripts and framework, so the Script dropdown is populated on first paint.
        if let Some(info) = read_package_json_info(project, folder) {
            let fw = framework::detect_npm_framework(project, folder, &info.scripts, &info.pkg_scripts, &info.dependencies);
            let port = detect_npm_port(project, folder, &info.default_script).filter(|p| *p > 0).or(fw.default_port.map(u32::from));
            let mut defaults = json!({"typeOptions": {"scriptName": info.default_script, "packageManager": info.package_manager}});
            if let Some(port) = port {
                defaults["port"] = json!(port);
            }
            emit(StreamingPatch {
                context_patch: json!({"scripts": info.scripts, "npmFramework": fw.to_json()}),
                defaults_patch: Some(defaults),
                resolved: vec![],
            });
        }

        // Phase 2: Node installs, paths first, then their versions.
        let found = nodes::detect_nodes(project);
        host::log(LogLevel::Debug, &format!("npm: {} Node install(s) detected", found.len()));
        let paths_only: Vec<Value> = found.iter().map(|n| json!({"path": n.path})).collect();
        emit(StreamingPatch {
            context_patch: json!({"nodes": paths_only}),
            defaults_patch: found.first().map(|n| json!({"typeOptions": {"nodePath": n.path}})),
            resolved: vec![],
        });
        if found.is_empty() {
            emit(StreamingPatch { context_patch: json!({}), defaults_patch: None, resolved: vec![NODE_FIELD.to_string()] });
            return;
        }
        let enriched: Vec<Value> = nodes::probe_versions(project, &found).iter().map(nodes::NodeInfo::to_json).collect();
        emit(StreamingPatch { context_patch: json!({"nodes": enriched}), defaults_patch: None, resolved: vec![NODE_FIELD.to_string()] });
    }

    fn validate(&self, cfg: &RunConfig) -> Vec<FieldError> {
        let mut errors = Vec::new();
        if cfg.opt_str("scriptName").is_empty() {
            errors.push(FieldError { field_key: "typeOptions.scriptName".into(), message: "Script is required".into() });
        }
        if !PACKAGE_MANAGERS.contains(&cfg.opt_str("packageManager")) {
            errors.push(FieldError {
                field_key: "typeOptions.packageManager".into(),
                message: "Package manager must be npm, yarn or pnpm".into(),
            });
        }
        errors
    }

    /// `getDebugConfig`: js-debug launches the script (`pwa-node` with `npm run <script>` in VS Code)
    /// and attaches to every Node process it starts; the script needs no debug branch.
    fn debugger(&self, _cfg: &RunConfig) -> Option<DebugKind> {
        Some(DebugKind::Node)
    }

    /// `buildCommand` + `prepareLaunch`: `<pm> run <script> [-- <args>]` in the project directory.
    fn launch(&self, cfg: &RunConfig, ctx: &LaunchCtx) -> Result<LaunchSpec, String> {
        let pm = cfg.opt_str("packageManager");
        if !PACKAGE_MANAGERS.contains(&pm) {
            return Err(format!("unknown package manager \"{pm}\" (expected npm, yarn or pnpm)"));
        }
        let script = cfg.opt_str("scriptName");
        if script.is_empty() {
            return Err("npm script name is empty".to_string());
        }
        let p: Platform = ctx.platform;
        let project_dir = p.join(&ctx.root, cfg.project_path());
        let vars = VarCtx { workspace_folder: ctx.root.clone(), cwd: project_dir.clone(), platform: p };

        let mut args = vec![Word::lit("run"), resolve(script, &vars)];
        // Quotes group an argument first; variables then expand inside the argument they stand in.
        let extra = split_args(cfg.program_args());
        if !extra.is_empty() {
            args.push(Word::lit("--"));
            args.extend(extra.iter().map(|a| resolve(a, &vars)));
        }

        // Child tools strip ANSI when stdout is not a TTY; these flip their auto-detection back on.
        let env = [("FORCE_COLOR", "1"), ("CLICOLOR_FORCE", "1"), ("COLORTERM", "truecolor"), ("npm_config_color", "always")]
            .iter()
            .map(|(k, v)| (k.to_string(), Word::lit(v)))
            .collect();
        let node_path = cfg.opt_str("nodePath").trim();
        let path_prepend = if node_path.is_empty() { vec![] } else { vec![node_bin_dir(node_path, &vars)] };
        Ok(LaunchSpec { cwd: Word::lit(&project_dir), env, path_prepend, program: Word::lit(&p.tool(pm)), args, files: vec![], on_exit: None })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::platform::{self, Platform};
    use crate::util::shell::{Seg, Word};
    use openidea_plugin::mock::MockHost;
    use openidea_plugin::{ProcessOutput, SdkInfo};
    use serde_json::{json, Value};

    fn cfg_with(type_options: Value, extra: Value) -> RunConfig {
        let mut to = json!({"scriptName": "start", "packageManager": "npm", "nodePath": ""});
        for (k, v) in type_options.as_object().unwrap() {
            to[k] = v.clone();
        }
        let mut c = json!({
            "id": "aaaaaaaa-1111-2222-3333-444444444444", "name": "x", "type": "npm",
            "projectPath": "frontend", "workspaceFolder": "", "env": {}, "programArgs": "", "vmArgs": "",
            "typeOptions": to
        });
        for (k, v) in extra.as_object().unwrap() {
            c[k] = v.clone();
        }
        RunConfig::from_value(c).unwrap()
    }

    fn cfg(type_options: Value) -> RunConfig {
        cfg_with(type_options, json!({}))
    }

    fn args_cfg(args: &str) -> RunConfig {
        cfg_with(json!({}), json!({"programArgs": args}))
    }

    fn ctx_for(p: Platform) -> LaunchCtx {
        let root = if p.is_windows() { "C:\\ws" } else { "/ws" };
        LaunchCtx { ide_id: "rcm-x".into(), root: root.into(), workspace_folder_name: "ws".into(), platform: p }
    }

    fn launch(c: &RunConfig, p: Platform) -> LaunchSpec {
        Npm.launch(c, &ctx_for(p)).unwrap()
    }

    fn lits(ws: &[&str]) -> Vec<Word> {
        ws.iter().map(|w| Word::lit(w)).collect()
    }

    const PLATFORMS: [Platform; 3] = [Platform::Mac, Platform::Linux, Platform::Windows];

    fn tool(p: Platform, pm: &str) -> Word {
        Word::lit(&p.tool(pm))
    }

    // ---- ports of test/NpmAdapter.build.test.ts (buildCommand) ----

    #[test]
    fn builds_npm_run_start_with_no_args() {
        for p in PLATFORMS {
            let s = launch(&cfg(json!({})), p);
            assert_eq!(s.program, tool(p, "npm"));
            assert_eq!(s.args, lits(&["run", "start"]));
        }
    }

    #[test]
    fn windows_runs_the_cmd_shims() {
        assert_eq!(launch(&cfg(json!({})), Platform::Windows).program, Word::lit("npm.cmd"));
        assert_eq!(launch(&cfg(json!({"packageManager": "yarn"})), Platform::Windows).program, Word::lit("yarn.cmd"));
        assert_eq!(launch(&cfg(json!({})), Platform::Mac).program, Word::lit("npm"));
    }

    #[test]
    fn passes_program_args_after_double_dash() {
        for p in PLATFORMS {
            assert_eq!(launch(&args_cfg("--port 5000 --ssl"), p).args, lits(&["run", "start", "--", "--port", "5000", "--ssl"]));
        }
    }

    #[test]
    fn yarn_and_pnpm_executables() {
        for p in PLATFORMS {
            for pm in ["yarn", "pnpm"] {
                let s = launch(&cfg(json!({"scriptName": "dev", "packageManager": pm})), p);
                assert_eq!(s.program, tool(p, pm));
                assert_eq!(s.args, lits(&["run", "dev"]));
            }
        }
    }

    #[test]
    fn quoted_program_args_with_spaces_are_preserved() {
        for p in PLATFORMS {
            assert_eq!(
                launch(&args_cfg(r#"--title "Hello World" --x 1"#), p).args,
                lits(&["run", "start", "--", "--title", "Hello World", "--x", "1"])
            );
        }
    }

    #[test]
    fn blank_program_args_add_no_separator() {
        assert_eq!(launch(&args_cfg("   "), Platform::Mac).args, lits(&["run", "start"]));
    }

    #[test]
    fn program_args_resolve_variables_per_argument() {
        let s = launch(&args_cfg(r#"--config=${workspaceFolder}/cfg --token ${env:TOKEN} "a b""#), Platform::Mac);
        assert_eq!(
            s.args[3..],
            [
                Word::lit("--config=/ws/cfg"),
                Word::lit("--token"),
                Word(vec![Seg::Env("TOKEN".into())]),
                Word::lit("a b"),
            ]
        );
        // An environment value is one argument, whatever it contains.
        assert_eq!(s.args[5].render_arg(Platform::Mac), "\"${TOKEN}\"");
    }

    #[test]
    fn script_name_resolves_variables() {
        let s = launch(&cfg(json!({"scriptName": "dev:${env:MODE}"})), Platform::Mac);
        assert_eq!(s.args[1], Word(vec![Seg::Lit("dev:".into()), Seg::Env("MODE".into())]));
    }

    #[test]
    fn cwd_is_the_project_directory() {
        assert_eq!(launch(&cfg(json!({})), Platform::Mac).cwd.render(Platform::Mac), "'/ws/frontend'");
        assert_eq!(launch(&cfg(json!({})), Platform::Windows).cwd, Word::lit("C:\\ws\\frontend"));
        assert_eq!(launch(&cfg_with(json!({}), json!({"projectPath": ""})), Platform::Mac).cwd, Word::lit("/ws"));
    }

    // ---- ports of test/NpmAdapter.prepareLaunch.test.ts (env, PATH prepend) ----

    #[test]
    fn color_environment_always_set() {
        let s = launch(&cfg(json!({})), Platform::Mac);
        assert_eq!(
            s.env,
            vec![
                ("FORCE_COLOR".to_string(), Word::lit("1")),
                ("CLICOLOR_FORCE".to_string(), Word::lit("1")),
                ("COLORTERM".to_string(), Word::lit("truecolor")),
                ("npm_config_color".to_string(), Word::lit("always")),
            ]
        );
        assert!(s.env.iter().all(|(k, _)| k != "PATH"), "PATH never travels as an env var");
    }

    #[test]
    fn blank_node_path_does_not_touch_path() {
        for p in PLATFORMS {
            assert!(launch(&cfg(json!({"nodePath": ""})), p).path_prepend.is_empty());
            assert!(launch(&cfg(json!({"nodePath": "  "})), p).path_prepend.is_empty());
        }
    }

    #[test]
    fn node_path_prepends_bin() {
        for p in [Platform::Mac, Platform::Linux] {
            assert_eq!(launch(&cfg(json!({"nodePath": "/opt/node"})), p).path_prepend, vec![Word::lit("/opt/node/bin")]);
            assert_eq!(launch(&cfg(json!({"nodePath": "/opt/node-20/"})), p).path_prepend, vec![Word::lit("/opt/node-20/bin")]);
        }
    }

    #[test]
    fn windows_node_path_is_prepended_itself() {
        let s = launch(&cfg(json!({"nodePath": "C:\\nodejs"})), Platform::Windows);
        assert_eq!(s.path_prepend, vec![Word::lit("C:\\nodejs")]);
    }

    #[test]
    fn node_path_expands_home_and_variables() {
        let s = launch(&cfg(json!({"nodePath": "~/.nvm/versions/node/v20.10.0"})), Platform::Mac);
        assert_eq!(s.path_prepend[0].render(Platform::Mac), "\"${HOME}\"'/.nvm/versions/node/v20.10.0/bin'");
        let s = launch(&cfg(json!({"nodePath": "${env:NODE_ROOT}"})), Platform::Linux);
        assert_eq!(s.path_prepend[0].render(Platform::Linux), "\"${NODE_ROOT}\"'/bin'");
        let s = launch(&cfg(json!({"nodePath": "${userHome}\\nodejs"})), Platform::Windows);
        assert_eq!(s.path_prepend[0].render(Platform::Windows), "($env:USERPROFILE + '\\nodejs')");
    }

    #[test]
    fn rendered_script_prepends_path_per_platform() {
        let c = cfg_with(json!({"nodePath": "/opt/node"}), json!({"programArgs": "--port 5000"}));
        let text = crate::launch::render_script(&launch(&c, Platform::Mac), "t", Platform::Mac);
        assert!(text.contains("export PATH='/opt/node/bin':\"$PATH\"\n"), "{text}");
        assert!(text.contains("exec 'npm' 'run' 'start' '--' '--port' '5000'\n"), "{text}");
        assert!(text.contains("cd '/ws/frontend' || exit 1"), "{text}");
        let c = cfg(json!({"nodePath": "C:\\nodejs"}));
        let text = crate::launch::render_script(&launch(&c, Platform::Windows), "t", Platform::Windows);
        assert!(text.contains("$env:PATH = 'C:\\nodejs' + ';' + $env:PATH"), "{text}");
        assert!(text.contains("& 'npm.cmd' 'run' 'start'"), "{text}");
    }

    /// Runs the rendered launch script with the real /bin/sh against a fake node install.
    #[test]
    fn script_really_runs_the_package_manager_from_the_node_install() {
        let _host = MockHost::install();
        let dir = std::env::temp_dir().join(format!("rcm-npm-{}", std::process::id()));
        let bin = dir.join("node/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(dir.join("ws/frontend")).unwrap();
        let fake = bin.join("npm");
        std::fs::write(&fake, "#!/bin/sh\necho \"pwd=$(basename \"$PWD\") args=$* color=$FORCE_COLOR\"\n").unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let node_path = dir.join("node").to_string_lossy().into_owned();
        let c = cfg_with(json!({"nodePath": node_path}), json!({"programArgs": r#"--port 5000 --title "Hello World""#}));
        let ctx = LaunchCtx { ide_id: "rcm-x".into(), root: dir.join("ws").to_string_lossy().into(), workspace_folder_name: "ws".into(), platform: Platform::Mac };
        let spec = Npm.launch(&c, &ctx).unwrap();
        let script = dir.join("run.sh");
        std::fs::write(&script, crate::launch::render_script(&spec, "t", Platform::Mac)).unwrap();
        let out = std::process::Command::new("/bin/sh").arg(&script).output().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "pwd=frontend args=run start -- --port 5000 --title Hello World color=1");
    }

    #[test]
    fn unusable_options_do_not_launch() {
        assert!(Npm.launch(&cfg(json!({"scriptName": ""})), &ctx_for(Platform::Mac)).is_err());
        assert!(Npm.launch(&cfg(json!({"packageManager": "bun"})), &ctx_for(Platform::Mac)).is_err());
        assert!(Npm.launch(&cfg(json!({"packageManager": ""})), &ctx_for(Platform::Mac)).is_err());
    }

    // ---- validate (NpmTypeOptionsSchema) ----

    #[test]
    fn validate_requires_a_script_and_a_known_package_manager() {
        assert!(Npm.validate(&cfg(json!({}))).is_empty());
        assert_eq!(
            Npm.validate(&cfg(json!({"scriptName": ""}))),
            vec![FieldError { field_key: "typeOptions.scriptName".into(), message: "Script is required".into() }]
        );
        assert_eq!(
            Npm.validate(&cfg(json!({"packageManager": "bun"}))),
            vec![FieldError { field_key: "typeOptions.packageManager".into(), message: "Package manager must be npm, yarn or pnpm".into() }]
        );
        assert_eq!(Npm.validate(&cfg(json!({"scriptName": "", "packageManager": ""}))).len(), 2);
    }

    // ---- detect / detect_slow ----

    fn fixture_host() -> MockHost {
        let host = MockHost::install().with_capabilities(&["project.read", "process:sh", "build.read"]);
        platform::set_for_test(Platform::Mac);
        host.add_file("app/package.json", include_str!("../../../tests/fixtures/npm/app/package.json"));
        host.add_file("app/angular.json", include_str!("../../../tests/fixtures/npm/app/angular.json"));
        host.add_file("app/yarn.lock", "");
        host
    }

    fn files_host(files: &[(&str, &str)]) -> MockHost {
        let host = MockHost::install().with_capabilities(&["project.read", "process:sh", "build.read"]);
        platform::set_for_test(Platform::Mac);
        for (p, t) in files {
            host.add_file(p, t);
        }
        host
    }

    fn detect(host: &MockHost, folder: &str) -> Detection {
        Npm.detect(&host.invocation().project().unwrap(), folder)
    }

    #[test]
    fn detect_reads_scripts_and_defaults() {
        let host = files_host(&[("proj/package.json", r#"{"scripts":{"build":"tsc","start":"node server.js","dev":"node --inspect server.js"}}"#)]);
        let d = detect(&host, "proj");
        assert_eq!(d.defaults["type"], "npm");
        assert_eq!(d.defaults["typeOptions"], json!({"scriptName": "start", "packageManager": "npm", "nodePath": ""}));
        assert_eq!(d.context, json!({"scripts": ["build", "start", "dev"]}));
        assert!(d.defaults.get("port").is_none());
        assert_eq!(d.pending, ["typeOptions.nodePath"]);
    }

    #[test]
    fn detect_package_manager_and_port() {
        let host = fixture_host();
        let d = detect(&host, "app");
        assert_eq!(d.defaults["typeOptions"]["packageManager"], "yarn");
        assert_eq!(d.defaults["typeOptions"]["scriptName"], "start");
        assert_eq!(d.defaults["port"], 4300, "angular.json declares the port");
        assert_eq!(d.context, json!({"scripts": ["ng", "start", "build", "test"]}));
    }

    #[test]
    fn detect_without_a_usable_package_json_offers_blank_defaults() {
        for files in [&[][..], &[("proj/package.json", "not json {")][..]] {
            let host = files_host(files);
            let d = detect(&host, "proj");
            assert_eq!(d.defaults["type"], "npm");
            assert_eq!(d.defaults["typeOptions"], json!({"scriptName": "", "packageManager": "npm", "nodePath": ""}));
            assert_eq!(d.context, json!({"scripts": []}));
        }
    }

    #[test]
    fn detect_with_no_scripts_has_an_empty_script_name() {
        let host = files_host(&[("proj/package.json", r#"{"name":"x"}"#)]);
        let d = detect(&host, "proj");
        assert_eq!(d.context, json!({"scripts": []}));
        assert_eq!(d.defaults["typeOptions"]["scriptName"], "");
    }

    fn run_slow(host: &MockHost, folder: &str) -> Vec<StreamingPatch> {
        let mut out = Vec::new();
        Npm.detect_slow(&host.invocation().project().unwrap(), folder, &mut |p| out.push(p));
        out
    }

    fn quiet_shell(host: &MockHost, env: &'static str) {
        host.on_process("sh", move |args, _| {
            let script = args.last().unwrap();
            let stdout = if script == "env" { env.to_string() } else { String::new() };
            Ok(ProcessOutput { status: Some(if script == "env" { 0 } else { 1 }), stdout, stderr: String::new() })
        });
    }

    #[test]
    fn slow_detection_emits_package_json_then_nodes_then_versions() {
        let host = fixture_host();
        quiet_shell(&host, "HOME=/Users/u\n");
        host.set_sdks(vec![
            SdkInfo { kind: "node".into(), name: "node".into(), path: "/opt/node-20".into(), version: Some("20.10.0".into()), source: "idea".into(), home: None, active: true },
            SdkInfo { kind: "node".into(), name: "node".into(), path: "/opt/node-18".into(), version: None, source: "idea".into(), home: None, active: false },
        ]);
        let patches = run_slow(&host, "app");
        assert_eq!(patches.len(), 3);
        // 1: scripts + framework, with the defaults the package.json implies (port from angular.json).
        assert_eq!(patches[0].context_patch["scripts"], json!(["ng", "start", "build", "test"]));
        assert_eq!(
            patches[0].context_patch["npmFramework"],
            json!({"name": "angular", "source": "angular.json", "defaultScript": "start", "defaultPort": 4200})
        );
        assert_eq!(
            patches[0].defaults_patch,
            Some(json!({"typeOptions": {"scriptName": "start", "packageManager": "yarn"}, "port": 4300}))
        );
        assert!(patches[0].resolved.is_empty());
        // 2: node paths only, the first is the default and the spinner stays up.
        assert_eq!(patches[1].context_patch, json!({"nodes": [{"path": "/opt/node-20"}, {"path": "/opt/node-18"}]}));
        assert_eq!(patches[1].defaults_patch, Some(json!({"typeOptions": {"nodePath": "/opt/node-20"}})));
        assert!(patches[1].resolved.is_empty());
        // 3: versions, the spinner is cleared.
        assert_eq!(patches[2].context_patch, json!({"nodes": [{"path": "/opt/node-20", "version": "20.10.0"}, {"path": "/opt/node-18"}]}));
        assert_eq!(patches[2].defaults_patch, None);
        assert_eq!(patches[2].resolved, ["typeOptions.nodePath"]);
    }

    #[test]
    fn slow_detection_without_nodes_resolves_the_spinner() {
        let host = files_host(&[("proj/package.json", r#"{"scripts":{"start":"node x.js"}}"#)]);
        quiet_shell(&host, "HOME=/Users/u\n");
        let patches = run_slow(&host, "proj");
        assert_eq!(patches.len(), 3);
        assert_eq!(patches[0].defaults_patch, Some(json!({"typeOptions": {"scriptName": "start", "packageManager": "npm"}})));
        assert_eq!(patches[0].context_patch["npmFramework"]["name"], Value::Null);
        assert_eq!(patches[1].context_patch, json!({"nodes": []}));
        assert_eq!(patches[1].defaults_patch, None);
        assert_eq!(patches[2].context_patch, json!({}));
        assert_eq!(patches[2].resolved, ["typeOptions.nodePath"]);
    }

    #[test]
    fn slow_detection_without_package_json_still_probes_nodes() {
        let host = files_host(&[]);
        quiet_shell(&host, "HOME=/Users/u\n");
        let patches = run_slow(&host, "proj");
        assert_eq!(patches.len(), 2);
        assert!(patches[0].context_patch.get("scripts").is_none());
        assert_eq!(patches[1].resolved, ["typeOptions.nodePath"]);
    }

    #[test]
    fn framework_default_port_is_used_when_no_port_is_declared() {
        let host = files_host(&[("p/package.json", r#"{"scripts":{"start":"react-scripts start"},"dependencies":{"react-scripts":"5"}}"#)]);
        quiet_shell(&host, "");
        let patches = run_slow(&host, "p");
        assert_eq!(patches[0].defaults_patch.as_ref().unwrap()["port"], 3000);
        assert_eq!(detect(&host, "p").defaults["port"], 3000);
    }

    /// The editor's context after detection and every streaming patch.
    #[test]
    fn npm_context_golden() {
        let host = fixture_host();
        host.set_sdks(vec![
            SdkInfo { kind: "node".into(), name: "node".into(), path: "/opt/node-20".into(), version: Some("20.10.0".into()), source: "idea".into(), home: None, active: true },
            SdkInfo { kind: "node".into(), name: "node".into(), path: "/Users/u/.nvm/versions/node/v18.19.1".into(), version: Some("18.19.1".into()), source: "idea".into(), home: None, active: false },
        ]);
        quiet_shell(&host, "HOME=/Users/u\n");
        let mut ctx = detect(&host, "app").context;
        for p in run_slow(&host, "app") {
            for (k, v) in p.context_patch.as_object().unwrap() {
                ctx[k] = v.clone();
            }
        }
        let text = serde_json::to_string_pretty(&ctx).unwrap() + "\n";
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/npm.context.json");
        if std::env::var("UPDATE_GOLDEN").is_ok_and(|v| v == "1") {
            std::fs::write(path, &text).unwrap();
        }
        assert_eq!(text, std::fs::read_to_string(path).expect("run with UPDATE_GOLDEN=1 to create the golden file"));
    }

    #[test]
    fn registered_for_npm() {
        let a = crate::adapters::adapter("npm").unwrap();
        assert_eq!((a.kind(), a.label()), ("npm", "npm / Node.js"));
        assert!(a.needs_folder_pick());
        assert!(a.watch_launch(&cfg(json!({})), &ctx_for(Platform::Mac)).is_none());
    }
}
