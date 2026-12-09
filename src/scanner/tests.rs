//! Ports of `test/ProjectScanner.test.ts` (detection per folder) and `test/deriveDefaultName.test.ts`,
//! plus the folder walk of auto-create. TS `/proj` is the folder `proj` of a project rooted at `/ws`.

use std::time::Duration;

use openidea_plugin::mock::MockHost;
use openidea_plugin::{host, Project, ProcessOutput};
use serde_json::json;

use super::*;
use crate::util::platform::{self, Platform};

const QUARKUS_POM: &str = "<project><build><plugins><plugin><artifactId>quarkus-maven-plugin</artifactId></plugin></plugins></build></project>";
const NPM: &str = r#"{"scripts":{"start":"node index.js"}}"#;

/// A project at `/ws` with these files; `ls` of the root lists `root_ls`.
fn setup(files: &[(&str, &str)], root_ls: &str) -> (MockHost, Project) {
    let host = MockHost::install().with_capabilities(&["project.read", "project.write", "process:sh", "build.read"]);
    host.set_project_root(Some("/ws"));
    platform::set_for_test(Platform::Mac);
    for (p, t) in files {
        host.add_file(p, t);
    }
    for name in root_ls.lines().filter(|n| !n.contains('.')) {
        host.add_dir(name);
    }
    let listing = root_ls.to_string();
    host.on_process("sh", move |args, _| {
        let script = args.last().cloned().unwrap_or_default();
        let (status, stdout) = if script == "ls -1A -- '/ws' 2>/dev/null" { (0, listing.clone()) } else { (1, String::new()) };
        Ok(ProcessOutput { status: Some(status), stdout, stderr: String::new() })
    });
    let project = host.invocation().project().unwrap();
    (host, project)
}

fn run(project: &Project, base: &str, budget: Duration) -> Scan {
    let task = host::begin_task("t", true);
    scan(project, base, budget, &task)
}

fn names(s: &Scan) -> Vec<(String, String)> {
    s.found.iter().map(|c| (c["type"].as_str().unwrap().to_string(), c["projectPath"].as_str().unwrap().to_string())).collect()
}

#[test]
fn nothing_found_in_an_empty_project() {
    let (_h, p) = setup(&[], "");
    let s = run(&p, "", BUDGET);
    assert!(s.found.is_empty() && s.skipped.is_empty() && s.stopped.is_none());
    assert_eq!((s.scanned, s.total), (1, 1));
}

#[test]
fn finds_npm_and_quarkus_modules_among_the_child_folders() {
    let (_h, p) = setup(
        &[("web/package.json", NPM), ("api/pom.xml", QUARKUS_POM), ("docs/readme.md", "x"), ("node_modules/x/package.json", NPM), (".hidden/package.json", NPM)],
        "api\ndocs\nnode_modules\n.hidden\nweb\nnotes.txt\n",
    );
    let s = run(&p, "", BUDGET);
    assert_eq!(names(&s), vec![("quarkus".to_string(), "api".to_string()), ("npm".to_string(), "web".to_string())]);
    assert_eq!(s.scanned, 4, "root, api, docs, web (a file, a hidden and a build-output folder are not candidates)");
}

#[test]
fn the_picked_folder_itself_is_a_candidate() {
    let (_h, p) = setup(&[("package.json", NPM)], "");
    let s = run(&p, "", BUDGET);
    assert_eq!(names(&s), vec![("npm".to_string(), String::new())]);
}

#[test]
fn quarkus_wins_over_npm_in_the_same_folder() {
    let (_h, p) = setup(&[("api/pom.xml", QUARKUS_POM), ("api/package.json", NPM)], "api\n");
    assert_eq!(names(&run(&p, "", BUDGET)), vec![("quarkus".to_string(), "api".to_string())]);
}

#[test]
fn a_plain_pom_is_not_a_tomcat_project() {
    let (_h, p) = setup(&[("lib/pom.xml", "<project/>")], "lib\n");
    assert!(!names(&run(&p, "", BUDGET)).iter().any(|(k, _)| k == "tomcat"));
}

#[test]
fn a_built_war_makes_a_tomcat_project() {
    let (h, p) = setup(&[("shop/build.gradle", "plugins { id 'war' }"), ("shop/build/libs/shop.war", "x")], "shop\n");
    h.add_dir("shop/build/libs");
    h.on_process("sh", |args, _| {
        let out = match args.last().map(String::as_str) {
            Some("ls -1A -- '/ws' 2>/dev/null") => "shop\n",
            Some("ls -1A -- '/ws/shop/build/libs' 2>/dev/null") => "shop.war\n",
            _ => "",
        };
        Ok(ProcessOutput { status: Some(0), stdout: out.to_string(), stderr: String::new() })
    });
    assert!(names(&run(&p, "", BUDGET)).contains(&("tomcat".to_string(), "shop".to_string())));
}

#[test]
fn folders_covered_by_a_config_of_the_same_type_are_skipped() {
    let existing = json!({"version":"1.1.0","configurations":[{"id":"1","name":"W","type":"npm","projectPath":"web","workspaceFolder":"ws","env":{},"programArgs":"","vmArgs":"","typeOptions":{"scriptName":"start","packageManager":"npm","nodePath":""}}]});
    let (_h, p) = setup(&[("web/package.json", NPM), ("api/pom.xml", QUARKUS_POM), (".vscode/run.json", &existing.to_string())], "api\nweb\n");
    let s = run(&p, "", BUDGET);
    assert_eq!(names(&s), vec![("quarkus".to_string(), "api".to_string())]);
    assert_eq!(s.skipped, vec!["web (npm, already exists)".to_string()]);
}

#[test]
fn found_configs_are_complete_with_fresh_ids() {
    let (_h, p) = setup(&[("web/package.json", NPM)], "web\n");
    let c = &run(&p, "", BUDGET).found[0];
    assert_eq!(c["name"], "Web npm / Node.js");
    assert_eq!((c["workspaceFolder"].as_str(), c["env"].clone(), c["programArgs"].as_str()), (Some("ws"), json!({}), Some("")));
    assert_eq!(c["typeOptions"]["scriptName"], "start");
    assert!(!c["id"].as_str().unwrap().is_empty());
    assert!(crate::model::RunConfig::from_value(c.clone()).is_ok());
}

#[test]
fn a_spent_budget_starts_no_folder_and_says_so() {
    let (_h, p) = setup(&[("web/package.json", NPM)], "web\n");
    let s = run(&p, "", Duration::ZERO);
    assert!(s.found.is_empty());
    assert_eq!(s.scanned, 0);
    assert!(s.stopped.unwrap().contains("0 of 2 folders"));
}

#[test]
fn cancel_stops_the_scan() {
    let (h, p) = setup(&[("web/package.json", NPM)], "web\n");
    let task = host::begin_task("t", true);
    h.cancel_tasks();
    let s = scan(&p, "", BUDGET, &task);
    assert!(s.found.is_empty() && s.stopped.unwrap().starts_with("Cancelled"));
}

#[test]
fn every_folder_is_reported_to_the_task() {
    let (h, p) = setup(&[("web/package.json", NPM)], "web\n");
    run(&p, "", BUDGET);
    assert_eq!(h.tasks()[0].reports.len(), 2);
}

#[test]
fn too_many_folders_are_cut_off() {
    let many: String = (0..MAX_FOLDERS + 5).map(|i| format!("m{i}\n")).collect();
    let files: Vec<(String, String)> = (0..MAX_FOLDERS + 5).map(|i| (format!("m{i}/x.txt"), "x".to_string())).collect();
    let refs: Vec<(&str, &str)> = files.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let (_h, p) = setup(&refs, &many);
    let s = run(&p, "", BUDGET);
    assert_eq!(s.scanned, MAX_FOLDERS);
    assert!(s.stopped.unwrap().contains("first 150"));
}

#[test]
fn a_sub_folder_can_be_scanned() {
    let (h, p) = setup(&[("mods/web/package.json", NPM), ("other/package.json", NPM)], "");
    h.add_dir("mods");
    h.add_dir("mods/web");
    h.on_process("sh", |args, _| {
        let script = args.last().cloned().unwrap_or_default();
        let out = if script == "ls -1A -- '/ws/mods' 2>/dev/null" { "web\n" } else { "" };
        Ok(ProcessOutput { status: Some(0), stdout: out.to_string(), stderr: String::new() })
    });
    assert_eq!(names(&run(&p, "mods", BUDGET)), vec![("npm".to_string(), "mods/web".to_string())]);
}

#[test]
fn insert_picked_adds_only_the_picked_and_not_what_run_json_has_meanwhile() {
    let (_h, p) = setup(&[("web/package.json", NPM), ("api/pom.xml", QUARKUS_POM)], "api\nweb\n");
    let s = run(&p, "", BUDGET);
    assert_eq!(s.found.len(), 2);
    let added = insert_picked(&p, &s.found, &[1]).unwrap();
    assert_eq!(added, vec!["Web npm / Node.js".to_string()]);
    assert!(insert_picked(&p, &s.found, &[1]).unwrap().is_empty(), "the same folder and type is not added twice");
    let file = crate::model::RunFile::parse(&p.read_file(".vscode/run.json").unwrap()).unwrap();
    assert_eq!(file.configs().0.len(), 1);
}

// ---- deriveDefaultName ----

#[test]
fn derive_name_uses_the_folder_basename_capitalised() {
    assert_eq!(derive_name("/ws", "api", "Spring Boot"), "Api Spring Boot");
    assert_eq!(derive_name("/ws", "systemtest", "Maven Goal"), "Systemtest Maven Goal");
    assert_eq!(derive_name("/ws", "web", "npm / Node.js"), "Web npm / Node.js");
}

#[test]
fn derive_name_falls_back_to_the_project_folder_name_for_the_root() {
    assert_eq!(derive_name("/ws", "", "Gradle Task"), "Ws Gradle Task");
}
