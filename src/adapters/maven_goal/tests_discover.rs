//! Port of `test/discoverMavenGoals.test.ts`: the `help:describe` parser and the pom reader, and
//! the discovery through scripted `mvn` runs (`discoverMavenGoals`, whose TS integration cases ran
//! a real `mvn` under a 500 ms timeout).

use openidea_plugin::mock::MockHost;
use openidea_plugin::ProcessOutput;

use super::discover::*;
use crate::adapters::java_shared::discover::DiscoverError;
use crate::launch::LaunchSpec;
use crate::util::platform::{self, Platform};
use crate::util::shell::Word;

fn goal(value: &str, description: &str) -> GoalEntry {
    GoalEntry { value: value.into(), description: description.into() }
}

#[test]
fn parses_a_canonical_help_describe_output() {
    let out = "
This plugin has 4 goals:

liquibase:dropAll
  Description: Drop all database objects owned by the user.

liquibase:update
  Description: Applies the DatabaseChangeLogs to the database.
    Useful as part of the build process.

liquibase:status
  Description: Prints which changesets would be executed next.

For more information, run 'mvn help:describe [...] -Ddetail'

[INFO] ------------------------------------------------------------------------
[INFO] BUILD SUCCESS
";
    let goals = parse_describe_output(out);
    assert!(goals.contains(&goal("liquibase:dropAll", "Drop all database objects owned by the user.")));
    assert!(goals.contains(&goal("liquibase:update", "Applies the DatabaseChangeLogs to the database. Useful as part of the build process.")));
    assert!(goals.contains(&goal("liquibase:status", "Prints which changesets would be executed next.")));
    assert_eq!(goals.len(), 3);
}

#[test]
fn ignores_info_warning_and_error_banner_lines() {
    let out = "
[INFO] ------------------------------------------------------------------------
[INFO] Building Standalone Project 1
[INFO] ------------------------------------------------------------------------
[INFO] --- help:3.5.1:describe (default-cli) @ standalone-pom ---

compiler:compile
  Description: Compiles application sources.

[WARNING] Some deprecation notice
";
    assert_eq!(parse_describe_output(out), [goal("compiler:compile", "Compiles application sources.")]);
}

#[test]
fn returns_nothing_for_empty_or_unparseable_output() {
    assert!(parse_describe_output("").is_empty());
    assert!(parse_describe_output("no goals here").is_empty());
}

#[test]
fn windows_line_endings_and_a_goal_without_description() {
    let out = "x:a\r\n  Description: One\r\n    two\r\n\r\nx:b\r\n\r\n";
    assert_eq!(parse_describe_output(out), [goal("x:a", "One two"), goal("x:b", "")]);
}

#[test]
fn lifecycle_phases_come_first_in_execution_order() {
    let names: Vec<String> = lifecycle_phases().into_iter().map(|g| g.value).collect();
    assert_eq!(names, ["clean", "validate", "compile", "test", "package", "verify", "install", "site", "deploy"]);
    assert_eq!(lifecycle_phases()[0].description, "Remove build artifacts (target/).");
}

#[test]
fn extracts_plugins_with_the_default_group_deduplicated() {
    let pom = "
<project><build><plugins>
  <plugin><groupId>org.liquibase</groupId><artifactId>liquibase-maven-plugin</artifactId></plugin>
  <plugin><artifactId>maven-surefire-plugin</artifactId></plugin>
  <plugin><artifactId>maven-surefire-plugin</artifactId><version>3</version></plugin>
  <plugin><groupId>g</groupId></plugin>
</plugins></build></project>";
    let plugins = extract_plugins(pom);
    assert_eq!(
        plugins.iter().map(|p| (p.group_id.as_str(), p.artifact_id.as_str())).collect::<Vec<_>>(),
        [("org.liquibase", "liquibase-maven-plugin"), ("org.apache.maven.plugins", "maven-surefire-plugin")]
    );
}

#[test]
fn plugin_prefixes() {
    for (artifact, prefix) in [
        ("maven-surefire-plugin", "surefire"),
        ("liquibase-maven-plugin", "liquibase"),
        ("surefire-plugin", "surefire"),
        ("spring-boot-maven-plugin", "spring-boot"),
        ("exec", "exec"),
    ] {
        assert_eq!(strip_plugin_suffix(artifact), prefix, "{artifact}");
    }
}

// ---- discover_goals with scripted runs ----

fn host(pom: Option<&str>) -> MockHost {
    let h = MockHost::install().with_capabilities(&["project.read", "process:sh"]);
    h.set_project_root(Some("/ws"));
    platform::set_for_test(Platform::Mac);
    if let Some(p) = pom {
        h.add_file("proj/pom.xml", p);
    }
    h
}

fn tool() -> Tool {
    Tool { program: Word::lit("mvn"), cwd: Word::lit("/ws/proj"), env: vec![], path_prepend: vec![] }
}

const LIMITS: Limits = Limits { per_plugin_ms: 45_000, total_ms: 240_000 };

fn discover(h: &MockHost, limits: Limits) -> Result<Vec<GoalEntry>, DiscoverError> {
    let project = h.invocation().project().unwrap();
    let task = openidea_plugin::host::begin_task("t", true);
    discover_goals(&project, "/ws/proj", &tool(), &task, limits)
}

const LIQUIBASE_POM: &str = "<project><build><plugins><plugin><groupId>org.liquibase</groupId>\
    <artifactId>liquibase-maven-plugin</artifactId><version>4.20.0</version></plugin></plugins></build></project>";

#[test]
fn returns_the_lifecycle_phases_even_without_a_pom() {
    let h = host(None);
    let names: Vec<String> = discover(&h, LIMITS).unwrap().into_iter().map(|g| g.value).collect();
    assert!(["clean", "install", "package"].iter().all(|n| names.iter().any(|x| x == n)));
    assert!(h.process_runs().is_empty());
}

#[test]
fn a_pom_without_plugins_runs_nothing() {
    let h = host(Some("<project/>"));
    assert_eq!(discover(&h, LIMITS).unwrap(), lifecycle_phases());
    assert!(h.process_runs().is_empty());
}

#[test]
fn a_failing_probe_falls_back_to_the_prefix_entry() {
    let h = host(Some(LIQUIBASE_POM));
    h.on_process("sh", |_, _| Ok(ProcessOutput { status: Some(127), stdout: String::new(), stderr: "mvn: not found".into() }));
    let goals = discover(&h, LIMITS).unwrap();
    assert!(goals.contains(&goal("liquibase:", "Plugin \"org.liquibase:liquibase-maven-plugin\" — probe failed; type the goal after the colon")));
}

#[test]
fn a_timed_out_probe_falls_back_and_the_process_is_killed() {
    let h = host(Some(LIQUIBASE_POM));
    let killed = crate::proc::test::hanging(1_000, "");
    let goals = discover(&h, Limits { per_plugin_ms: 500, total_ms: 240_000 }).unwrap();
    crate::proc::test::set_mode(crate::proc::test::Mode::RunCommand);
    assert!(killed.get());
    assert!(goals.iter().any(|g| g.value == "liquibase:"));
}

#[test]
fn plugins_with_the_same_prefix_give_one_fallback() {
    let h = host(Some("<project><build><plugins><plugin><artifactId>surefire-plugin</artifactId></plugin>\
        <plugin><artifactId>maven-surefire-plugin</artifactId></plugin></plugins></build></project>"));
    h.on_process("sh", |_, _| Ok(ProcessOutput { status: Some(1), stdout: String::new(), stderr: String::new() }));
    let goals = discover(&h, LIMITS).unwrap();
    assert_eq!(goals.iter().filter(|g| g.value == "surefire:").count(), 1);
}

#[test]
fn describe_output_becomes_sorted_goals_after_the_phases() {
    let h = host(Some(&format!("<project><build><plugins><plugin><artifactId>maven-compiler-plugin</artifactId></plugin>{}", &LIQUIBASE_POM["<project><build><plugins>".len()..])));
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let s = seen.clone();
    h.on_process("sh", move |args, _| {
        let script = args.last().unwrap().clone();
        s.borrow_mut().push(script.clone());
        let out = if script.contains("-Dplugin=org.liquibase:liquibase-maven-plugin") {
            "[INFO] x\nliquibase:update\n  Description: Applies.\n\nliquibase:dropAll\n  Description: Drops.\n"
        } else {
            "compiler:testCompile\n  Description: Compiles tests.\n\ncompiler:compile\n  Description: Compiles.\n"
        };
        Ok(ProcessOutput { status: Some(0), stdout: out.into(), stderr: String::new() })
    });
    let goals = discover(&h, LIMITS).unwrap();
    let values: Vec<&str> = goals.iter().map(|g| g.value.as_str()).collect();
    assert_eq!(&values[..9], ["clean", "validate", "compile", "test", "package", "verify", "install", "site", "deploy"]);
    assert_eq!(&values[9..], ["compiler:compile", "compiler:testCompile", "liquibase:dropAll", "liquibase:update"]);
    // One describe per plugin, with the documented flags (no -q: help:describe prints at INFO level).
    let seen = seen.borrow();
    assert_eq!(seen.len(), 2);
    assert!(seen[0].contains("cd '/ws/proj' || exit 1"), "{}", seen[0]);
    assert!(seen[0].ends_with("exec 'mvn' '-B' 'help:describe' '-Dplugin=org.apache.maven.plugins:maven-compiler-plugin'\n"), "{}", seen[0]);
    assert!(!seen[0].contains(" -q"));
}

#[test]
fn the_total_budget_skips_the_remaining_probes_with_fallbacks() {
    let h = host(Some("<project><build><plugins><plugin><artifactId>a-plugin</artifactId></plugin>\
        <plugin><artifactId>b-plugin</artifactId></plugin><plugin><artifactId>c-plugin</artifactId></plugin></plugins></build></project>"));
    // Each probe hangs for a 1 s poll step against a 1 s cap: a, then the budget (1.5 s) is spent.
    crate::proc::test::hanging(1_000, "");
    crate::util::calls::reset();
    let goals = discover(&h, Limits { per_plugin_ms: 1_000, total_ms: 1_500 }).unwrap();
    assert_eq!(crate::util::calls::count("start"), 2, "the third plugin is not probed");
    crate::proc::test::set_mode(crate::proc::test::Mode::RunCommand);
    let fallbacks: Vec<&str> = goals.iter().map(|g| g.value.as_str()).filter(|v| v.ends_with(':')).collect();
    assert_eq!(fallbacks, ["a:", "b:", "c:"], "every plugin is still listed");
}

#[test]
fn a_cancelled_discovery_is_an_error() {
    let h = host(Some(LIQUIBASE_POM));
    crate::proc::test::hanging(1_000, "");
    let project = h.invocation().project().unwrap();
    let task = openidea_plugin::host::begin_task("t", true);
    h.cancel_tasks();
    let r = discover_goals(&project, "/ws/proj", &tool(), &task, LIMITS);
    crate::proc::test::set_mode(crate::proc::test::Mode::RunCommand);
    assert_eq!(r, Err(DiscoverError::Cancelled));
}

#[test]
fn tool_builds_the_launch_spec() {
    let t = Tool { program: Word::lit("mvn"), cwd: Word::lit("/x"), env: vec![("JAVA_HOME".into(), Word::lit("/j"))], path_prepend: vec![Word::lit("/j/bin")] };
    let s: LaunchSpec = t.spec(vec![Word::lit("-B")]);
    assert_eq!((s.cwd, s.args, s.env.len(), s.path_prepend.len()), (Word::lit("/x"), vec![Word::lit("-B")], 1, 1));
}
