//! Port scanning, the ports of a configuration, the pre-start check and the ports dialog.

use std::cell::RefCell;
use std::rc::Rc;

use openidea_plugin::mock::MockHost;
use openidea_plugin::views::{ViewEvent, Views};
use openidea_plugin::{ProcessOutput, Project};
use serde_json::{json, Value};

use super::dialog::{enrich, DIALOG};
use super::*;
use crate::caps;
use crate::launch::scripts::execution_list;
use crate::model::RunConfig;
use crate::util::platform::{self, Platform};
use crate::Main;

const LSOF: &str = "\
COMMAND     PID USER   FD   TYPE             DEVICE SIZE/OFF NODE NAME
java      84427 me    4u  IPv4 0xa11cc7976837cae6      0t0  TCP 127.0.0.1:8000 (LISTEN)
java      84427 me    5u  IPv6 0xa11cc7976837cae7      0t0  TCP *:8080 (LISTEN)
node        512 me   22u  IPv4 0xa11cc7976837cae8      0t0  TCP *:3000 (LISTEN)
node        512 me   23u  IPv4 0xa11cc7976837cae8      0t0  TCP *:3000 (LISTEN)
Code\\x20H  900 me   10u  IPv6 0xa11cc7976837cae9      0t0  TCP [::1]:5432 (LISTEN)
";

fn entry(port: u16, address: &str, pid: u32, name: &str, protocol: &'static str) -> PortEntry {
    PortEntry { port, address: address.into(), pid, process_name: name.into(), protocol }
}

#[test]
fn lsof_lines_become_entries_and_duplicates_go() {
    let rows = dedup(parse_lsof(LSOF));
    assert_eq!(
        rows,
        vec![
            entry(3000, "*", 512, "node", "tcp"),
            entry(5432, "[::1]", 900, "Code H", "tcp6"),
            entry(8000, "127.0.0.1", 84427, "java", "tcp"),
            entry(8080, "*", 84427, "java", "tcp6"),
        ]
    );
}

#[test]
fn ss_and_netstat_lines_become_entries() {
    let ss = "\
State  Recv-Q Send-Q Local Address:Port Peer Address:Port Process
LISTEN 0      4096   127.0.0.1:5432     0.0.0.0:*         users:((\"postgres\",pid=812,fd=5))
LISTEN 0      511    *:3000             *:*               users:((\"node\",pid=99,fd=21))
LISTEN 0      128    [::]:22            [::]:*
";
    assert_eq!(
        parse_ss(ss),
        vec![entry(5432, "127.0.0.1", 812, "postgres", "tcp"), entry(3000, "*", 99, "node", "tcp"), entry(22, "[::]", 0, "", "tcp6")]
    );
    let netstat = "\
Proto Recv-Q Send-Q Local Address           Foreign Address         State       PID/Program name
tcp        0      0 0.0.0.0:8080            0.0.0.0:*               LISTEN      4242/java
tcp6       0      0 :::9000                 :::*                    LISTEN      -
";
    assert_eq!(parse_linux_netstat(netstat), vec![entry(8080, "0.0.0.0", 4242, "java", "tcp"), entry(9000, "::", 0, "", "tcp6")]);
}

#[test]
fn windows_netstat_rows_get_their_names_from_tasklist() {
    let netstat = "\r
Active Connections\r
\r
  Proto  Local Address          Foreign Address        State           PID\r
  TCP    0.0.0.0:8080           0.0.0.0:0              LISTENING       4242\r
  TCP    [::]:5005              [::]:0                 LISTENING       4243\r
  TCP    127.0.0.1:50000        127.0.0.1:8080         ESTABLISHED     77\r
  UDP    0.0.0.0:5353           *:*                                    88\r
";
    let tasklist = "\"java.exe\",\"4242\",\"Console\",\"1\",\"300,000 K\"\r\n\"svchost.exe\",\"8\",\"Services\",\"0\",\"9 K\"\r\n";
    assert_eq!(parse_windows(netstat, tasklist), vec![entry(8080, "0.0.0.0", 4242, "java.exe", "tcp"), entry(5005, "[::]", 4243, "", "tcp6")]);
}

#[test]
fn the_kill_script_terminates_and_waits() {
    let unix = kill_script(Platform::Mac, &[12, 34], 2000);
    assert!(unix.starts_with("kill -TERM 12 34 2>/dev/null;"), "{unix}");
    assert!(unix.contains("-lt 20 ]") && unix.contains("kill -0 $p"), "{unix}");
    let win = kill_script(Platform::Windows, &[12], 1500);
    assert_eq!(win, "taskkill /F /PID 12 | Out-Null; Wait-Process -Id 12 -Timeout 2 -ErrorAction SilentlyContinue; exit 0");
}

fn cfg(kind: &str, extra: Value) -> RunConfig {
    let mut v = json!({"id":"x","name":"X","type":kind,"projectPath":"","workspaceFolder":"p","env":{},"programArgs":"","vmArgs":"","typeOptions":{}});
    for (k, val) in extra.as_object().unwrap() {
        v[k] = val.clone();
    }
    RunConfig::from_value(v).unwrap()
}

#[test]
fn declared_ports_follow_the_vs_code_rules() {
    assert_eq!(declared_ports(&cfg("custom-command", json!({"port": 9000}))), vec![9000]);
    assert_eq!(declared_ports(&cfg("npm", json!({"programArgs": "--port 4200"}))), vec![4200]);
    assert_eq!(declared_ports(&cfg("npm", json!({}))), Vec::<u16>::new(), "no framework default is guessed");
    let sb = cfg("spring-boot", json!({"vmArgs": "-Dserver.port=8081", "typeOptions": {"launchMode": "maven", "debugPort": 5005}}));
    assert_eq!(declared_ports(&sb), vec![8081, 5005]);
    let sb_main = cfg("spring-boot", json!({"env": {"SERVER_PORT": "9090"}, "typeOptions": {"launchMode": "java-main", "debugPort": 5005}}));
    assert_eq!(declared_ports(&sb_main), vec![9090], "the debug port only counts for Maven / Gradle launches");
    assert_eq!(declared_ports(&cfg("tomcat", json!({"port": 8080, "typeOptions": {"httpPort": 8080, "debugPort": 8000}}))), vec![8080, 8000]);
    assert_eq!(declared_ports(&cfg("quarkus", json!({"programArgs": "-Dquarkus.http.port 8085", "typeOptions": {"debugPort": 5006}}))), vec![8085, 5006]);
    assert_eq!(declared_ports(&cfg("java", json!({"typeOptions": {"debugPort": 5007}}))), vec![5007]);
    assert_eq!(port_after("--server.port=x --server.port=81", "--server.port"), Some(81));
}

#[test]
fn rows_are_matched_to_the_configurations_ports() {
    let configs = vec![
        cfg("custom-command", json!({"id": "a", "name": "Api", "port": 8080})),
        cfg("custom-command", json!({"id": "w", "name": "Web", "port": 3000})),
    ];
    let ports = vec![entry(8080, "*", 1, "java", "tcp"), entry(3000, "*", 2, "node", "tcp"), entry(22, "*", 3, "sshd", "tcp")];
    let (rows, any) = enrich(ports, &configs, |id| id == "a");
    assert!(any);
    let view: Vec<(u16, Option<&str>, Option<bool>, &str)> =
        rows.iter().map(|r| (r.entry.port, r.config_name.as_deref(), r.config_running, r.group)).collect();
    assert_eq!(view, vec![(8080, Some("Api"), Some(true), "config"), (3000, Some("Web"), Some(false), "config"), (22, None, None, "other")]);
    let json = serde_json::to_value(&rows[0]).unwrap();
    assert_eq!(json, json!({"port": 8080, "address": "*", "pid": 1, "processName": "java", "protocol": "tcp", "configName": "Api", "configRunning": true, "group": "config"}));
    let (_, any) = enrich(vec![], &[cfg("npm", json!({}))], |_| false);
    assert!(!any);
}

// ---- the pre-start check and the dialog, through the plugin ----

const ROOT: &str = "/p";

/// A project with one custom-command configuration on port 8080 and a machine whose lsof shows
/// `listening` (rows of `LSOF` form). Every shell script is recorded.
fn setup(listening: &'static str) -> (MockHost, Project, Rc<RefCell<Vec<String>>>, Rc<RefCell<bool>>) {
    let host = MockHost::install().with_capabilities(&["process:sh", "project.read", "project.write", "events", "storage"]);
    host.set_project_root(Some(ROOT));
    caps::set(&["process:sh".to_string()]);
    platform::set_for_test(Platform::Mac);
    let c = json!({"id":"api","name":"Api","type":"custom-command","projectPath":"","workspaceFolder":"p","env":{},"programArgs":"","vmArgs":"","port":8080,"typeOptions":{"command":"serve","cwd":"","shell":"default","interactive":false}});
    host.add_file(".vscode/run.json", &json!({"version":"1.1.0","configurations":[c]}).to_string());
    let project = host.invocation().project().unwrap();
    host.set_execution_configurations(execution_list(&project));
    let scripts = Rc::new(RefCell::new(Vec::new()));
    let killed = Rc::new(RefCell::new(false));
    let (s, k) = (scripts.clone(), killed.clone());
    host.on_process("sh", move |args, _| {
        let script = args.last().cloned().unwrap_or_default();
        s.borrow_mut().push(script.clone());
        if script.starts_with("kill -TERM") {
            *k.borrow_mut() = true;
        }
        let stdout = if script.starts_with("lsof") && !*k.borrow() { listening.to_string() } else { String::new() };
        Ok(ProcessOutput { status: Some(0), stdout, stderr: String::new() })
    });
    (host, project, scripts, killed)
}

const BUSY: &str = "COMMAND PID USER FD TYPE DEVICE SIZE/OFF NODE NAME\njava 4242 me 4u IPv6 0x1 0t0 TCP *:8080 (LISTEN)\n";

fn run_from_tree(host: &MockHost, action: &str) {
    let msg = json!({"cmd":"action","action":action,"key":"cfg:api"});
    Main.handle(crate::view::VIEW, ViewEvent::Message(msg.to_string()), &host.invocation()).unwrap();
}

fn starts(host: &MockHost) -> usize {
    host.configuration_run_options().len()
}

#[test]
fn a_free_port_starts_without_asking() {
    let (host, _, scripts, _) = setup("COMMAND PID USER FD TYPE DEVICE SIZE/OFF NODE NAME\n");
    run_from_tree(&host, "run");
    assert_eq!(starts(&host), 1);
    assert!(scripts.borrow().iter().any(|s| s.starts_with("lsof")), "the ports were checked");
}

#[test]
fn a_busy_port_asks_and_cancel_does_not_start() {
    let (host, _, _, killed) = setup(BUSY);
    host.answer_next_prompt(None);
    run_from_tree(&host, "run");
    assert_eq!(starts(&host), 0);
    assert!(!*killed.borrow());
}

#[test]
fn start_anyway_starts_without_killing() {
    let (host, _, _, killed) = setup(BUSY);
    host.answer_next_prompt(Some(&["start"]));
    run_from_tree(&host, "debug");
    assert!(!*killed.borrow());
    assert_eq!(starts(&host), 0, "custom-command has no debugger: the start is refused as before");
    host.answer_next_prompt(Some(&["start"]));
    run_from_tree(&host, "run");
    assert_eq!(starts(&host), 1);
}

#[test]
fn kill_stops_the_holder_then_starts() {
    let (host, _, scripts, killed) = setup(BUSY);
    host.answer_next_prompt(Some(&["kill"]));
    run_from_tree(&host, "run");
    assert!(*killed.borrow());
    assert!(scripts.borrow().iter().any(|s| s.starts_with("kill -TERM 4242 ")), "{:?}", scripts.borrow());
    assert_eq!(starts(&host), 1);
}

#[test]
fn the_prompt_names_the_holder_and_offers_kill_only_with_a_pid() {
    let c = cfg("custom-command", json!({"name": "Api"}));
    let (title, items) = guard::prompt(&c, &[entry(8080, "*", 4242, "java", "tcp6")]);
    assert_eq!(title, "\"Api\": port 8080 is already in use by java (PID 4242)");
    assert_eq!(items.len(), 2);
    let (title, items) = guard::prompt(&c, &[entry(8080, "*", 0, "", "tcp")]);
    assert_eq!(title, "\"Api\": port 8080 is already in use by another process");
    assert_eq!(items.len(), 1, "nothing to kill without a PID");
}

fn last_ports(host: &MockHost) -> Value {
    let (_, text) = host.view_messages().into_iter().rev().find(|(v, _)| v == DIALOG).expect("a ports message");
    serde_json::from_str(&text).unwrap()
}

#[test]
fn the_dialog_lists_and_kills() {
    let (host, project, _, killed) = setup(BUSY);
    dialog::open(&project).unwrap();
    assert!(host.revealed_views().contains(&DIALOG.to_string()));
    Main.handle(DIALOG, ViewEvent::Message(json!({"cmd":"ready"}).to_string()), &host.invocation()).unwrap();
    let msg = last_ports(&host);
    assert_eq!(msg["cmd"], "ports");
    assert_eq!(msg["anyExplicit"], true);
    assert_eq!(msg["rows"][0]["configName"], "Api");
    assert_eq!(msg["rows"][0]["configRunning"], false);

    // Kill asks first; dismissed, nothing happens.
    host.answer_next_prompt(None);
    Main.handle(DIALOG, ViewEvent::Message(json!({"cmd":"kill","pid":4242,"processName":"java"}).to_string()), &host.invocation()).unwrap();
    assert!(!*killed.borrow());
    host.answer_next_prompt(Some(&["ok"]));
    Main.handle(DIALOG, ViewEvent::Message(json!({"cmd":"kill","pid":4242,"processName":"java"}).to_string()), &host.invocation()).unwrap();
    assert!(*killed.borrow());
    assert_eq!(last_ports(&host)["rows"], json!([]), "listed again after the kill");
}

#[test]
fn the_command_and_toolbar_open_the_dialog() {
    let (host, _, _, _) = setup(BUSY);
    let msg = json!({"cmd":"toolbar","id":"find-blocking-ports"});
    Main.handle(crate::view::VIEW, ViewEvent::Message(msg.to_string()), &host.invocation()).unwrap();
    assert!(host.revealed_views().contains(&DIALOG.to_string()));
}
