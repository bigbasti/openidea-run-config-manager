//! The Gradle configuration cache hint. Port of `GRADLE_CONFIG_CACHE_PATTERN` and
//! `maybeOfferGradleConfigCacheFix` of `src/services/ExecutionService.ts`.
//!
//! When the output of a run holds Gradle's "Invocation of 'Task.project' ... unsupported with the
//! configuration cache" error, the user is offered one click that appends `--no-configuration-cache`
//! to the `task` of the saved configuration. Once per run (`RunRecord::config_cache_offered`; a new
//! run starts a new record, so the hint can fire again when the error still does). Only types that
//! invoke Gradle directly can produce it: a `gradle-task` configuration gets the button; Spring Boot
//! and Java configurations (no single `task` field to amend) get a message that names the flag;
//! `maven-goal` never does. The button is a notification action: it runs the hidden plugin command
//! [`FIX_COMMAND`] with the configuration id.

use std::sync::LazyLock;

use openidea_plugin::{host, LogLevel, NotificationAction, NotificationLevel, Project};
use regex::Regex;
use serde_json::json;

use crate::model::RunConfig;
use crate::store::{ConfigStore, Loaded};

/// The hidden plugin command of the notification's button; its argument is the configuration id.
pub const FIX_COMMAND: &str = "gradle-config-cache-fix";

const FLAG: &str = "--no-configuration-cache";
const TITLE: &str = "Run Configurations";

static PATTERN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Invocation of 'Task\.project'.*unsupported with the configuration cache").expect("regex"));

/// Does the output hold the configuration cache incompatibility error?
pub fn matches(output: &str) -> bool {
    PATTERN.is_match(output)
}

/// The types that invoke Gradle directly (and so can hit the error).
pub fn applies_to(kind: &str) -> bool {
    matches!(kind, "gradle-task" | "spring-boot" | "java")
}

/// The stored configuration (a broken run.json falls back to its last good parse).
fn stored(project: &Project, id: &str) -> Option<RunConfig> {
    match ConfigStore::load(project) {
        Loaded::Ok(f) | Loaded::Broken { last_good: Some(f), .. } => f.find(id),
        _ => None,
    }
}

fn info(text: &str) {
    host::notify(NotificationLevel::Info, TITLE, text);
}

/// Shows the hint for configuration `config_id` (re-read from the store, as the stored text keeps
/// its `${VAR}` tokens).
pub fn offer(project: &Project, config_id: &str) {
    let Some(cfg) = stored(project, config_id) else {
        host::log(LogLevel::Warn, &format!("Config cache fix: config \"{config_id}\" not found or invalid — cannot update"));
        return;
    };
    match cfg.kind() {
        "gradle-task" => {
            let text = "Gradle configuration cache is incompatible with this task. Add --no-configuration-cache to fix it automatically?";
            let action = NotificationAction::new("Fix and save", FIX_COMMAND).argument(config_id);
            if project.notify(NotificationLevel::Warning, TITLE, text, std::slice::from_ref(&action)).is_err()
                && host::notify_with_actions(NotificationLevel::Warning, TITLE, text, &[action]).is_err()
            {
                host::notify(NotificationLevel::Warning, TITLE, text);
            }
        }
        // No single `task` field to amend: name the flag.
        "spring-boot" | "java" => info(&format!(
            "Gradle configuration cache is incompatible with this task. Add --no-configuration-cache to the task arguments in \"{}\" to fix this.",
            cfg.name()
        )),
        other => host::log(LogLevel::Warn, &format!("Config cache fix: unexpected type \"{other}\" — skipping")),
    }
}

/// The button: appends the flag to the `task` of a `gradle-task` configuration and saves it.
pub fn apply(project: &Project, config_id: &str) {
    let Some(cfg) = stored(project, config_id).filter(|c| c.kind() == "gradle-task") else {
        host::log(LogLevel::Warn, &format!("Config cache fix: config \"{config_id}\" not found or invalid — cannot update"));
        return;
    };
    let name = cfg.name().to_string();
    let current = cfg.opt_str("task").to_string();
    if current.contains(FLAG) {
        info(&format!("\"{name}\" already has {FLAG}. Re-run to apply."));
        return;
    }
    let updated = if current.is_empty() { FLAG.to_string() } else { format!("{current} {FLAG}") };
    let mut value = cfg.to_value();
    value["typeOptions"]["task"] = json!(updated);
    match ConfigStore::mutate(project, |f| f.upsert(value).map(|_| ())) {
        Ok(_) => {
            info(&format!("\"{name}\" updated. Re-run to apply."));
            host::log(LogLevel::Info, &format!("Config cache fix applied to \"{name}\": task=\"{updated}\""));
            crate::view::push_tree(project);
        }
        Err(e) => host::notify(NotificationLevel::Error, TITLE, &format!("Failed to save fix for \"{name}\": {e}")),
    }
}

#[cfg(test)]
mod tests {
    //! Behavior ports of `test/gradleConfigCacheAutofix.test.ts` (whose cases were source-level
    //! guards on `ExecutionService.ts`): the pattern, the once-per-run dedup, the flag appended
    //! without doubling, and the types that get the button, a message or nothing.

    use openidea_plugin::mock::MockHost;
    use openidea_plugin::{Event, Plugin};
    use serde_json::{json, Value};

    use super::*;
    use crate::caps;
    use crate::runs::{on_event, RunPhase, RunRecord, RunState};
    use crate::util::platform::{self, Platform};
    use crate::Main;

    const ROOT: &str = "/p";
    const ERROR_LINE: &str = "Invocation of 'Task.project' by task ':app:foo' at execution time is unsupported with the configuration cache.";

    fn entry(id: &str, kind: &str, to: Value) -> Value {
        json!({"id": id, "name": format!("Cfg {id}"), "type": kind, "projectPath": "", "workspaceFolder": "p", "env": {}, "programArgs": "", "vmArgs": "", "typeOptions": to})
    }

    fn setup() -> MockHost {
        let host = MockHost::install().with_capabilities(&["process:sh", "project.read", "project.write", "events", "storage", "run.output"]);
        host.set_project_root(Some(ROOT));
        caps::set(&["process:sh".to_string(), "run.output".to_string()]);
        platform::set_for_test(Platform::Mac);
        let configs = vec![
            entry("g", "gradle-task", json!({"task": "build -Pdir=${workspaceFolder}", "gradleCommand": "./gradlew", "jdkPath": "", "gradlePath": "", "buildRoot": "", "colorOutput": true})),
            entry("done", "gradle-task", json!({"task": "build --no-configuration-cache", "gradleCommand": "./gradlew", "jdkPath": "", "gradlePath": "", "buildRoot": ""})),
            entry("blank", "gradle-task", json!({"task": "", "gradleCommand": "./gradlew", "jdkPath": "", "gradlePath": "", "buildRoot": ""})),
            entry("sb", "spring-boot", json!({"launchMode": "gradle"})),
            entry("jv", "java", json!({"launchMode": "gradle"})),
            entry("m", "maven-goal", json!({"goal": "verify", "jdkPath": "", "mavenPath": "", "buildRoot": ""})),
            entry("c", "custom-command", json!({"command": "echo"})),
        ];
        host.add_file(".vscode/run.json", &serde_json::to_string_pretty(&json!({"version": "1.1.0", "configurations": configs})).unwrap());
        host
    }

    fn project(host: &MockHost) -> Project {
        host.invocation().project().expect("project")
    }

    /// A tracked run of configuration `id` (IDE id `rcm-<id>`, operation `op-<id>`).
    fn track(id: &str, kind: &str) {
        let mut st = RunState::load(ROOT);
        let mut rec = RunRecord::new(id, &format!("rcm-{id}"), RunPhase::Starting);
        rec.op_id = format!("op-{id}");
        rec.kind = kind.into();
        st.upsert(rec);
        st.save();
    }

    fn output(id: &str, text: &str) -> Event {
        Event::Other { kind: "run-output".into(), data: json!({"runId": format!("op-{id}"), "configId": format!("rcm-{id}"), "stream": "stdout", "text": text}).to_string() }
    }

    /// `(button label, command, argument)` of every notification with buttons, and the plain bodies.
    fn offers(host: &MockHost) -> Vec<(String, String, Option<String>)> {
        let mut out = Vec::new();
        let all = host.project_notifications().into_iter().map(|(_, n)| n).chain(host.notifications_with_actions());
        for n in all {
            for a in &n.actions {
                out.push((a.label.clone(), a.command.clone(), a.argument.clone()));
            }
        }
        out
    }

    fn infos(host: &MockHost) -> Vec<String> {
        host.notifications().into_iter().filter(|n| n.level == openidea_plugin::NotificationLevel::Info).map(|n| n.body).collect()
    }

    fn task_of(host: &MockHost, id: &str) -> String {
        let file = ConfigStore::load(&project(host));
        let Loaded::Ok(f) = file else { panic!("run.json") };
        f.find(id).unwrap().opt_str("task").to_string()
    }

    fn fix(host: &MockHost, id: &str) {
        Main.run_command(FIX_COMMAND, &host.invocation(), Some(id)).unwrap();
    }

    #[test]
    fn the_pattern_is_the_gradle_error() {
        assert!(matches(ERROR_LINE));
        assert!(matches(&format!("> Configure project :\n{ERROR_LINE}\nBUILD FAILED in 3s\n")));
        assert!(!matches("Invocation of 'Task.project' at execution time is fine."));
        assert!(!matches("unsupported with the configuration cache"));
        // The match never spans lines (`.` does not match a newline).
        assert!(!matches("Invocation of 'Task.project'\nunsupported with the configuration cache"));
    }

    #[test]
    fn only_the_types_that_invoke_gradle_apply() {
        for k in ["gradle-task", "spring-boot", "java"] {
            assert!(applies_to(k), "{k}");
        }
        for k in ["maven-goal", "quarkus", "npm", "custom-command"] {
            assert!(!applies_to(k), "{k}");
        }
    }

    #[test]
    fn a_gradle_task_gets_a_fix_button_once_per_run() {
        let host = setup();
        track("g", "gradle-task");
        on_event(&output("g", "> Task :compile\n"));
        assert!(offers(&host).is_empty());
        on_event(&output("g", &format!("{ERROR_LINE}\n")));
        on_event(&output("g", &format!("{ERROR_LINE}\n")));
        on_event(&output("g", &format!("again {ERROR_LINE}\n")));
        assert_eq!(offers(&host), [("Fix and save".to_string(), FIX_COMMAND.to_string(), Some("g".to_string()))], "one hint per run");
        assert!(RunState::load(ROOT).get("g").unwrap().config_cache_offered);
        let warned: Vec<String> = host.project_notifications().into_iter().map(|(_, n)| n.notification.body).collect();
        assert_eq!(warned, ["Gradle configuration cache is incompatible with this task. Add --no-configuration-cache to fix it automatically?"]);
    }

    #[test]
    fn a_line_split_across_chunks_still_matches() {
        let host = setup();
        track("g", "gradle-task");
        let (a, b) = ERROR_LINE.split_at(30);
        on_event(&output("g", &format!("noise\n{a}")));
        assert!(offers(&host).is_empty());
        on_event(&output("g", &format!("{b}\n")));
        assert_eq!(offers(&host).len(), 1);
    }

    #[test]
    fn the_failure_banner_in_the_same_chunk_still_offers_the_fix() {
        let host = setup();
        track("g", "gradle-task");
        on_event(&output("g", &format!("{ERROR_LINE}\nBUILD FAILED in 2s\n")));
        assert_eq!(RunState::load(ROOT).get("g").unwrap().phase, RunPhase::Failed);
        assert_eq!(offers(&host).len(), 1);
    }

    #[test]
    fn a_new_run_can_offer_the_fix_again() {
        let host = setup();
        track("g", "gradle-task");
        on_event(&output("g", &format!("{ERROR_LINE}\n")));
        assert_eq!(offers(&host).len(), 1);
        // The run ended: its record is gone; the next run has a fresh one.
        let mut st = RunState::load(ROOT);
        st.remove("g");
        st.save();
        track("g", "gradle-task");
        assert!(!RunState::load(ROOT).get("g").unwrap().config_cache_offered);
        on_event(&output("g", &format!("{ERROR_LINE}\n")));
        assert_eq!(offers(&host).len(), 2);
    }

    #[test]
    fn the_button_appends_the_flag_to_the_stored_task() {
        let host = setup();
        fix(&host, "g");
        // The stored text, `${VAR}` tokens included (not the resolved one).
        assert_eq!(task_of(&host, "g"), "build -Pdir=${workspaceFolder} --no-configuration-cache");
        assert_eq!(infos(&host), ["\"Cfg g\" updated. Re-run to apply."]);
        // Everything else of the entry survives.
        let Loaded::Ok(f) = ConfigStore::load(&project(&host)) else { panic!() };
        assert_eq!(f.find("g").unwrap().opt_bool("colorOutput"), true);
        assert_eq!(f.configs().0.len(), 7);
    }

    #[test]
    fn a_blank_task_becomes_just_the_flag() {
        let host = setup();
        fix(&host, "blank");
        assert_eq!(task_of(&host, "blank"), "--no-configuration-cache");
    }

    #[test]
    fn the_flag_is_never_appended_twice() {
        let host = setup();
        fix(&host, "done");
        assert_eq!(task_of(&host, "done"), "build --no-configuration-cache");
        assert_eq!(infos(&host), ["\"Cfg done\" already has --no-configuration-cache. Re-run to apply."]);
        fix(&host, "g");
        fix(&host, "g");
        assert_eq!(task_of(&host, "g").matches("--no-configuration-cache").count(), 1);
    }

    #[test]
    fn spring_boot_and_java_get_a_message_not_a_button() {
        let host = setup();
        for (id, kind) in [("sb", "spring-boot"), ("jv", "java")] {
            track(id, kind);
            on_event(&output(id, &format!("{ERROR_LINE}\n")));
        }
        assert!(offers(&host).is_empty());
        assert_eq!(
            infos(&host),
            [
                "Gradle configuration cache is incompatible with this task. Add --no-configuration-cache to the task arguments in \"Cfg sb\" to fix this.",
                "Gradle configuration cache is incompatible with this task. Add --no-configuration-cache to the task arguments in \"Cfg jv\" to fix this.",
            ]
        );
    }

    #[test]
    fn maven_goal_and_other_types_never_get_the_hint() {
        let host = setup();
        for (id, kind) in [("m", "maven-goal"), ("c", "custom-command")] {
            track(id, kind);
            on_event(&output(id, &format!("{ERROR_LINE}\n")));
            assert!(!RunState::load(ROOT).get(id).unwrap().config_cache_offered, "{kind}");
        }
        assert!(offers(&host).is_empty() && infos(&host).is_empty());
        // The button of a config that is not a Gradle task does nothing.
        fix(&host, "m");
        assert!(infos(&host).is_empty());
        assert_eq!({ let Loaded::Ok(f) = ConfigStore::load(&project(&host)) else { panic!() }; f }.find("m").unwrap().opt_str("goal"), "verify");
    }

    #[test]
    fn an_unknown_configuration_is_ignored() {
        let host = setup();
        fix(&host, "nope");
        Main.run_command(FIX_COMMAND, &host.invocation(), None).unwrap();
        assert!(infos(&host).is_empty());
        track("gone", "gradle-task");
        on_event(&output("gone", &format!("{ERROR_LINE}\n")));
        assert!(offers(&host).is_empty(), "the stored configuration is gone: nothing to fix");
    }

    #[test]
    fn the_command_is_in_the_manifest_as_a_hidden_command() {
        let manifest = include_str!("../../plugin.toml");
        let at = manifest.find(&format!("id = \"{FIX_COMMAND}\"")).expect("declared");
        let block = &manifest[at..manifest[at..].find("[[contributes").map_or(manifest.len(), |e| at + e)];
        assert!(block.contains("hidden = true"), "{block}");
    }
}
