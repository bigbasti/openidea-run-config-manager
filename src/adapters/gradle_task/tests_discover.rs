//! Port of `test/discoverGradleTasks.test.ts` (`parseGradleTasksOutput`).

use super::discover::{parse_tasks_output, GradleTaskEntry};

fn entry(group: &str, name: &str, description: &str) -> GradleTaskEntry {
    GradleTaskEntry { group: group.into(), name: name.into(), description: description.into() }
}

#[test]
fn parses_a_canonical_tasks_all_output() {
    let out = "
> Task :tasks

------------------------------------------------------------
All tasks runnable from project ':api'
------------------------------------------------------------

Build tasks
-----------
assemble - Assembles the outputs of this project.
classes - Assembles main classes.

Liquibase tasks
---------------
dropAll - Drop all database objects owned by the user.
update - Apply all pending changesets to the database.
";
    let tasks = parse_tasks_output(out);
    assert!(tasks.contains(&entry("Build tasks", "assemble", "Assembles the outputs of this project.")));
    assert!(tasks.contains(&entry("Build tasks", "classes", "Assembles main classes.")));
    assert!(tasks.contains(&entry("Liquibase tasks", "dropAll", "Drop all database objects owned by the user.")));
    assert!(tasks.contains(&entry("Liquibase tasks", "update", "Apply all pending changesets to the database.")));
    assert_eq!(tasks.len(), 4, "the banner and the project header are no tasks: {tasks:?}");
}

#[test]
fn tolerates_tasks_without_descriptions() {
    let out = "
Verification tasks
------------------
test
check
";
    let tasks = parse_tasks_output(out);
    assert!(tasks.contains(&entry("Verification tasks", "test", "")));
    assert!(tasks.contains(&entry("Verification tasks", "check", "")));
}

#[test]
fn ignores_header_bars_blank_lines_and_task_runner_messages() {
    let out = "
> Task :tasks
BUILD SUCCESSFUL in 2s

Build tasks
-----------
assemble - Assembles the outputs.

Rules
-----
Pattern: build<ConfigurationName>
";
    let names: Vec<String> = parse_tasks_output(out).into_iter().map(|t| t.name).collect();
    assert_eq!(names, ["assemble"]);
}

#[test]
fn returns_nothing_for_empty_or_unparseable_output() {
    assert!(parse_tasks_output("").is_empty());
    assert!(parse_tasks_output("nothing relevant here").is_empty());
}

#[test]
fn recognises_module_scoped_task_names() {
    let out = "
Other tasks
-----------
:api:test - Runs the tests
";
    assert!(parse_tasks_output(out).contains(&entry("Other tasks", ":api:test", "Runs the tests")));
}

#[test]
fn windows_line_endings_and_ascii_word_characters() {
    let out = "Build tasks\r\n-----------\r\nassemble - Assembles.\r\nüber - not a task name\r\n";
    let tasks = parse_tasks_output(out);
    assert_eq!(tasks, [entry("Build tasks", "assemble", "Assembles.")]);
}

#[test]
fn json_shape_is_group_name_description() {
    let v = serde_json::to_value(entry("G", "n", "d")).unwrap();
    assert_eq!(v, serde_json::json!({"group": "G", "name": "n", "description": "d"}));
    assert_eq!(v.as_object().unwrap().keys().collect::<Vec<_>>(), ["group", "name", "description"]);
}

/// Output of a real `gradle -q --console=plain tasks --all` (8.14, two projects, one custom task).
#[test]
fn parses_the_output_of_a_real_gradle() {
    let out = include_str!("../../../tests/fixtures/gradle-task/tasks-all.txt");
    let tasks = parse_tasks_output(out);
    assert!(tasks.contains(&entry("Build tasks", "assemble", "Assembles the outputs of this project.")));
    assert!(tasks.contains(&entry("Build tasks", "api:build", "Assembles and tests this project.")));
    assert!(tasks.iter().any(|t| t.name == "wrapper" && t.group == "Build Setup tasks"));
    assert!(tasks.contains(&entry("Liquibase tasks", "api:dropAll", "Drop all database objects.")));
    assert!(tasks.len() > 40, "{}", tasks.len());
    assert!(tasks.iter().all(|t| !t.name.is_empty() && !t.group.is_empty()));
}
