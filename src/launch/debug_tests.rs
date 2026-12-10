//! The debug branch of the launch script.

use super::*;
use crate::util::shell::Word;

fn spec(program: &str, args: &[&str]) -> LaunchSpec {
    LaunchSpec {
        cwd: Word::lit("/tmp"),
        env: vec![],
        path_prepend: vec![],
        program: Word::lit(program),
        args: args.iter().map(|a| Word::lit(a)).collect(),
        files: vec![],
        on_exit: None,
    }
}

fn in_order(hay: &str, needles: &[&str]) {
    let mut at = 0;
    for n in needles {
        let i = hay[at..].find(n).unwrap_or_else(|| panic!("{n:?} not found in order in:\n{hay}"));
        at += i + n.len();
    }
}

#[test]
fn unix_branch_comes_before_the_main_launch() {
    let t = render_launch_with_debug(&spec("echo", &["main"]), Some(&spec("echo", &["debug"])), "T", Platform::Mac, None);
    in_order(&t, &["#!/bin/sh\n# T\n", "if [ \"${1:-}\" = '--rcm-debug' ]; then", "exec 'echo' 'debug'", "fi", "exec 'echo' 'main'"]);
}

#[test]
fn windows_branch_comes_before_the_main_launch() {
    let t = render_launch_with_debug(&spec("echo", &["main"]), Some(&spec("echo", &["debug"])), "T", Platform::Windows, None);
    in_order(
        &t,
        &["\u{feff}# T", "Legacy", "if ($args.Count -gt 0 -and $args[0] -eq '--rcm-debug') {", "& 'echo' 'debug'", "exit $LASTEXITCODE\n}", "& 'echo' 'main'"],
    );
}

#[test]
fn without_a_branch_the_script_is_unchanged() {
    let s = spec("echo", &["main"]);
    assert_eq!(render_launch_with_debug(&s, None, "T", Platform::Mac, None), render_script(&s, "T", Platform::Mac));
    assert!(!render_script(&s, "T", Platform::Windows).contains("rcm-debug"));
}

#[test]
fn agent_and_ports() {
    assert_eq!(jdwp_agent(5005), "-agentlib:jdwp=transport=dt_socket,server=y,suspend=n,address=127.0.0.1:5005");
    let cfg = |extra: serde_json::Value| {
        let mut v = serde_json::json!({"id":"a","name":"a","type":"java","projectPath":"","workspaceFolder":"p","typeOptions":{"launchMode":"java-main"}});
        v["typeOptions"].as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        crate::model::RunConfig::from_value(v).unwrap()
    };
    assert_eq!(debug_port(&cfg(serde_json::json!({"debugPort": 8787})), 5005), 8787);
    assert_eq!(debug_port(&cfg(serde_json::json!({})), 5005), 5005);
    assert_eq!(debug_port(&cfg(serde_json::json!({"debugPort": 0})), 5005), 5005);
    assert_eq!(debug_port(&cfg(serde_json::json!({"debugPort": 70000})), 5005), 5005);
}

#[test]
fn init_script_targets_the_selected_tasks_only() {
    let s = gradle_agent_init_script("it.name == 'bootRun'", &["-agentlib:jdwp=a'b".to_string()]);
    in_order(&s, &["allprojects {", "afterEvaluate {", "tasks.matching { it.name == 'bootRun' }.configureEach {", "jvmArgs '-agentlib:jdwp=a\\'b'"]);
    let two = gradle_agent_init_script("it instanceof JavaExec", &["-a".to_string(), "-Db=c".to_string()]);
    assert!(two.contains("jvmArgs '-a', '-Db=c'"), "{two}");
}

#[test]
fn variants_add_the_agent_and_the_jmx_flags() {
    assert_eq!(jvm_extras(Variant::default(), 5005), Vec::<String>::new());
    assert_eq!(jvm_extras(Variant::DEBUG, 5005), vec![jdwp_agent(5005)]);
    let both = jvm_extras(Variant::monitor(true, 41234), 8000);
    assert_eq!(both[0], jdwp_agent(8000));
    assert_eq!(&both[1..], jmx_flags(41234).as_slice());
    assert!(jmx_flags(41234).contains(&"-Dcom.sun.management.jmxremote.rmi.port=41234".to_string()));
    assert!(jmx_flags(1).contains(&"-Dcom.sun.management.jmxremote.local.only=true".to_string()));
    assert!(jmx_flags(1).contains(&"-Dcom.sun.management.jmxremote.host=127.0.0.1".to_string()));
    assert!(configured_jmx_flags(1).contains(&"-Dcom.sun.management.jmxremote.host=127.0.0.1".to_string()));
}

#[test]
fn debuggers_of_the_kinds() {
    use openidea_plugin::Debugger;
    assert_eq!(DebugKind::Node.debugger(), Some(Debugger::Launch { language: "javascript".into() }));
    assert_eq!(DebugKind::Jvm { port: 1 }.debugger(), None, "OpenIDEA's Debug cannot debug a JVM a script starts");
    assert_eq!(DebugKind::Python { port: 1 }.debugger(), Some(Debugger::AttachChild { kind: "python".into(), command_contains: None }));
    assert_eq!(DebugKind::Go { port: 1 }.debugger(), Some(Debugger::AttachChild { kind: "go".into(), command_contains: Some("go-build".into()) }));
    assert!(!DebugKind::Node.listens());
    assert!(DebugKind::Jvm { port: 1 }.listens());
}

#[cfg(unix)]
#[test]
fn real_sh_runs_the_branch_only_with_the_argument() {
    let dir = std::env::temp_dir().join(format!("rcm-debug-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("s.sh");
    let script = render_launch_with_debug(&spec("echo", &["main"]), Some(&spec("echo", &["debug"])), "T", Platform::Mac, None);
    std::fs::write(&file, script).unwrap();
    let run = |args: &[&str]| {
        let out = std::process::Command::new("/bin/sh").arg(&file).args(args).output().unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    assert_eq!(run(&[]), "main");
    assert_eq!(run(&["--rcm-debug"]), "debug");
    assert_eq!(run(&["--other"]), "main");
}
