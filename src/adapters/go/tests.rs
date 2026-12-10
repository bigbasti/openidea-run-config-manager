//! Launch and validation: `GoAdapter.buildCommand` and `prepareLaunch` (env), run for every
//! platform. The TS repository has no jest file for the Go adapter, so the cases follow the code.

use serde_json::{json, Value};

use super::*;
use crate::launch::render_script;
use crate::util::platform::Platform;
use crate::util::shell::Seg;

const PLATFORMS: [Platform; 3] = [Platform::Mac, Platform::Linux, Platform::Windows];

fn cfg_with(type_options: Value, extra: Value) -> RunConfig {
    let mut to = json!({
        "launchMode": "run", "goPath": "", "packagePath": "", "testArgs": "./...", "outputPath": "",
        "customArgs": "", "buildRoot": "", "race": false, "colorOutput": true
    });
    for (k, v) in type_options.as_object().unwrap() {
        to[k] = v.clone();
    }
    let mut c = json!({
        "id": "bbbbbbbb-1111-2222-3333-444444444444", "name": "x", "type": "go",
        "projectPath": "api", "workspaceFolder": "", "env": {}, "programArgs": "", "vmArgs": "", "typeOptions": to
    });
    for (k, v) in extra.as_object().unwrap() {
        c[k] = v.clone();
    }
    RunConfig::from_value(c).unwrap()
}

fn cfg(type_options: Value) -> RunConfig {
    cfg_with(type_options, json!({}))
}

fn ctx_for(p: Platform) -> LaunchCtx {
    let root = if p.is_windows() { "C:\\ws" } else { "/ws" };
    LaunchCtx { ide_id: "rcm-x".into(), root: root.into(), workspace_folder_name: "ws".into(), platform: p }
}

fn launch(c: &RunConfig, p: Platform) -> LaunchSpec {
    Go.launch(c, &ctx_for(p)).unwrap()
}

fn lits(ws: &[&str]) -> Vec<Word> {
    ws.iter().map(|w| Word::lit(w)).collect()
}

fn args_of_mode(options: Value, extra: Value) -> Vec<Word> {
    launch(&cfg_with(options, extra), Platform::Mac).args
}

fn env_of(s: &LaunchSpec, key: &str) -> Option<Word> {
    s.env.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
}

// ---- buildCommand ----

#[test]
fn run_mode_defaults_to_the_current_package() {
    for p in PLATFORMS {
        assert_eq!(launch(&cfg(json!({})), p).args, lits(&["run", "."]));
    }
    assert_eq!(args_of_mode(json!({"packagePath": "  "}), json!({})), lits(&["run", "."]));
}

#[test]
fn run_mode_orders_race_tool_flags_package_and_program_args() {
    let a = args_of_mode(
        json!({"race": true, "packagePath": " ./cmd/server "}),
        json!({"vmArgs": "-ldflags \"-X main.version=1.0\" -tags prod", "programArgs": "--port 8080 --config \"a b.yaml\""}),
    );
    assert_eq!(
        a,
        lits(&["run", "-race", "-ldflags", "-X main.version=1.0", "-tags", "prod", "./cmd/server", "--port", "8080", "--config", "a b.yaml"])
    );
}

#[test]
fn test_mode_uses_test_args_or_all_packages() {
    assert_eq!(args_of_mode(json!({"launchMode": "test"}), json!({})), lits(&["test", "./..."]));
    assert_eq!(args_of_mode(json!({"launchMode": "test", "testArgs": "  "}), json!({})), lits(&["test", "./..."]));
    assert_eq!(
        args_of_mode(json!({"launchMode": "test", "testArgs": "./internal/... -run TestAuth -v"}), json!({"programArgs": "--ignored"})),
        lits(&["test", "./internal/...", "-run", "TestAuth", "-v"])
    );
    assert_eq!(
        args_of_mode(json!({"launchMode": "test", "race": true, "testArgs": "-bench=."}), json!({"vmArgs": "-count=1"})),
        lits(&["test", "-race", "-count=1", "-bench=."])
    );
}

#[test]
fn build_mode_adds_the_output_before_tool_flags() {
    assert_eq!(args_of_mode(json!({"launchMode": "build"}), json!({})), lits(&["build", "."]));
    assert_eq!(
        args_of_mode(json!({"launchMode": "build", "race": true, "outputPath": " ./bin/server ", "packagePath": "./cmd/server"}), json!({"vmArgs": "-trimpath", "programArgs": "--ignored"})),
        lits(&["build", "-race", "-o", "./bin/server", "-trimpath", "./cmd/server"])
    );
}

#[test]
fn install_mode_has_no_race_flag() {
    assert_eq!(args_of_mode(json!({"launchMode": "install", "race": true}), json!({"vmArgs": "-trimpath"})), lits(&["install", "-trimpath", "."]));
    assert_eq!(args_of_mode(json!({"launchMode": "install", "packagePath": "./cmd/..."}), json!({})), lits(&["install", "./cmd/..."]));
}

#[test]
fn custom_mode_passes_only_the_custom_arguments() {
    assert_eq!(
        args_of_mode(json!({"launchMode": "custom", "customArgs": "env GOARCH=arm64 build .", "race": true}), json!({"vmArgs": "-x", "programArgs": "--y"})),
        lits(&["env", "GOARCH=arm64", "build", "."])
    );
    assert_eq!(args_of_mode(json!({"launchMode": "custom", "customArgs": ""}), json!({})), Vec::<Word>::new());
}

// ---- the go binary (`goBin`) ----

#[test]
fn blank_go_path_uses_go_from_path() {
    for p in [Platform::Mac, Platform::Linux] {
        assert_eq!(launch(&cfg(json!({})), p).program, Word::lit("go"));
    }
    assert_eq!(launch(&cfg(json!({})), Platform::Windows).program, Word::lit("go.exe"));
    assert_eq!(launch(&cfg(json!({"goPath": "  "})), Platform::Mac).program, Word::lit("go"));
}

#[test]
fn go_path_names_the_install_root() {
    for p in [Platform::Mac, Platform::Linux] {
        assert_eq!(launch(&cfg(json!({"goPath": "/usr/local/go"})), p).program, Word::lit("/usr/local/go/bin/go"));
        assert_eq!(launch(&cfg(json!({"goPath": "/usr/local/go/"})), p).program, Word::lit("/usr/local/go/bin/go"));
    }
    assert_eq!(launch(&cfg(json!({"goPath": "C:\\Program Files\\Go"})), Platform::Windows).program, Word::lit("C:\\Program Files\\Go\\bin\\go.exe"));
    assert_eq!(launch(&cfg(json!({"goPath": "C:\\Go\\"})), Platform::Windows).program, Word::lit("C:\\Go\\bin\\go.exe"));
}

#[test]
fn home_and_variables_in_go_path() {
    let s = launch(&cfg(json!({"goPath": "~/.gvm/gos/go1.22.3"})), Platform::Mac);
    assert_eq!(s.program, Word(vec![Seg::Env("HOME".into()), Seg::Lit("/.gvm/gos/go1.22.3/bin/go".into())]));
    assert_eq!(s.env.iter().find(|(k, _)| k == "GOROOT").unwrap().1, Word(vec![Seg::Env("HOME".into()), Seg::Lit("/.gvm/gos/go1.22.3".into())]));
    let s = launch(&cfg(json!({"goPath": "~\\scoop\\apps\\go\\current"})), Platform::Windows);
    assert_eq!(s.program, Word(vec![Seg::Env("USERPROFILE".into()), Seg::Lit("\\scoop\\apps\\go\\current\\bin\\go.exe".into())]));
    let s = launch(&cfg(json!({"goPath": "${workspaceFolder}/sdk/go"})), Platform::Mac);
    assert_eq!(s.program, Word::lit("/ws/sdk/go/bin/go"));
}

// ---- prepareLaunch: environment ----

#[test]
fn colour_environment_is_on_unless_switched_off() {
    for p in PLATFORMS {
        let s = launch(&cfg(json!({})), p);
        assert_eq!(env_of(&s, "FORCE_COLOR"), Some(Word::lit("1")));
        assert_eq!(env_of(&s, "CLICOLOR_FORCE"), Some(Word::lit("1")));
        assert_eq!(env_of(&s, "TERM"), Some(Word::lit("xterm-256color")));
        assert_eq!(s.env.len(), 3);
        assert!(s.path_prepend.is_empty());
    }
    // `colorOutput !== false`: absent means on, only `false` turns it off.
    assert_eq!(env_of(&launch(&cfg(json!({"colorOutput": null})), Platform::Mac), "TERM"), Some(Word::lit("xterm-256color")));
    let s = launch(&cfg(json!({"colorOutput": false})), Platform::Mac);
    assert!(s.env.is_empty());
}

#[test]
fn go_path_sets_goroot_and_prepends_its_bin_directory() {
    let s = launch(&cfg(json!({"goPath": "/usr/local/go/", "colorOutput": false})), Platform::Mac);
    assert_eq!(s.env, vec![("GOROOT".to_string(), Word::lit("/usr/local/go"))]);
    assert_eq!(s.path_prepend, vec![Word::lit("/usr/local/go/bin")]);
    let s = launch(&cfg(json!({"goPath": "C:\\Go\\", "colorOutput": false})), Platform::Windows);
    assert_eq!(s.env, vec![("GOROOT".to_string(), Word::lit("C:\\Go"))]);
    assert_eq!(s.path_prepend, vec![Word::lit("C:\\Go\\bin")]);
}

#[test]
fn goroot_follows_the_colour_variables() {
    let s = launch(&cfg(json!({"goPath": "/opt/go"})), Platform::Linux);
    let keys: Vec<&str> = s.env.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(keys, ["FORCE_COLOR", "CLICOLOR_FORCE", "TERM", "GOROOT"]);
}

#[test]
fn cwd_is_the_project_directory_unless_a_module_root_is_set() {
    for p in PLATFORMS {
        let s = launch(&cfg(json!({})), p);
        assert_eq!(s.cwd, Word::lit(&p.join(&ctx_for(p).root, "api")));
        assert!(s.files.is_empty() && s.on_exit.is_none());
    }
    let s = launch(&cfg(json!({"buildRoot": "/mono/backend"})), Platform::Mac);
    assert_eq!(s.cwd, Word::lit("/mono/backend"));
    let s = launch(&cfg(json!({"buildRoot": "C:\\mono\\backend"})), Platform::Windows);
    assert_eq!(s.cwd, Word::lit("C:\\mono\\backend"));
}

#[test]
fn variables_resolve_per_argument() {
    let c = cfg_with(json!({"packagePath": "${workspaceFolder}/cmd/x"}), json!({"programArgs": "--token ${env:TOKEN} \"a b\""}));
    let s = launch(&c, Platform::Mac);
    assert_eq!(s.args, vec![Word::lit("run"), Word::lit("/ws/cmd/x"), Word::lit("--token"), Word(vec![Seg::Env("TOKEN".into())]), Word::lit("a b")]);
}

#[test]
fn rendered_scripts_run_the_selected_go() {
    let s = launch(&cfg_with(json!({"goPath": "/usr/local/go", "race": true}), json!({"programArgs": "--x"})), Platform::Mac);
    let script = render_script(&s, "x", Platform::Mac);
    assert!(script.contains("cd '/ws/api' || exit 1"), "{script}");
    assert!(script.contains("export GOROOT='/usr/local/go'"), "{script}");
    assert!(script.contains("/usr/local/go/bin"), "{script}");
    assert!(script.contains("exec '/usr/local/go/bin/go' 'run' '-race' '.' '--x'"), "{script}");
    let s = launch(&cfg(json!({"goPath": "C:\\Go", "launchMode": "test"})), Platform::Windows);
    let script = render_script(&s, "x", Platform::Windows);
    assert!(script.contains("$env:GOROOT = 'C:\\Go'"), "{script}");
    assert!(script.contains("$env:PATH = 'C:\\Go\\bin' + ';' + $env:PATH"), "{script}");
    assert!(script.contains("& 'C:\\Go\\bin\\go.exe' 'test' './...'"), "{script}");
}

#[test]
fn an_unknown_launch_mode_does_not_launch() {
    assert!(Go.launch(&cfg(json!({"launchMode": "debug"})), &ctx_for(Platform::Mac)).is_err());
}

// ---- validate ----

#[test]
fn launch_mode_is_an_enum() {
    for mode in LAUNCH_MODES {
        assert!(Go.validate(&cfg(json!({"launchMode": mode}))).is_empty(), "{mode}");
    }
    let errs = Go.validate(&cfg(json!({"launchMode": "debug"})));
    assert_eq!(errs.len(), 1);
    assert_eq!(errs[0].field_key, "typeOptions.launchMode");
    assert_eq!(Go.validate(&cfg(json!({"launchMode": ""}))).len(), 1);
}

#[test]
fn registered_for_go() {
    let a = crate::adapters::adapter("go").unwrap();
    assert_eq!((a.kind(), a.label()), ("go", "Go"));
    assert!(a.needs_folder_pick());
    assert!(a.editor_actions().is_none());
    assert!(a.watch_launch(&cfg(json!({})), &ctx_for(Platform::Mac)).is_none());
}

#[test]
fn debug_run_starts_headless_delve() {
    use crate::launch::DebugKind;
    let c = cfg_with(json!({"packagePath": "./cmd/server", "race": true}), json!({"vmArgs": "-tags dev", "programArgs": "--port 1"}));
    let s = Go.debug_launch(&c, &ctx_for(Platform::Mac)).unwrap().unwrap();
    assert_eq!(s.program, Word::lit("dlv"));
    assert_eq!(
        s.args,
        lits(&["debug", "./cmd/server", "--headless", "--listen=127.0.0.1:2345", "--api-version=2", "--accept-multiclient", "--continue", "--build-flags=-race -tags dev", "--", "--port", "1"])
    );
    assert_eq!(s.path_prepend.last(), Some(&Word(vec![Seg::Env("HOME".into()), Seg::Lit("/go/bin".into())])));
    assert_eq!(Go.debugger(&c), Some(DebugKind::Go { port: 2345 }));
}

#[test]
fn debug_of_test_is_the_ides_and_build_has_none() {
    let test = cfg(json!({"launchMode": "test"}));
    assert!(Go.debugger(&test).is_some());
    assert!(Go.debug_launch(&test, &ctx_for(Platform::Mac)).unwrap().is_err());
    for mode in ["build", "install", "custom"] {
        assert!(Go.debugger(&cfg(json!({"launchMode": mode}))).is_none(), "{mode}");
    }
}
