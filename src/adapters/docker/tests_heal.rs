//! `containerMatch.test.ts`, `dockerConfigHealer.test.ts` and the find cases of
//! `DockerService.test.ts`.

use serde_json::json;

use super::heal::{container_id_matches, plan_docker_heal, HealAction};
use super::service::{find, ContainerSummary};
use crate::model::RunConfig;

fn full() -> String {
    format!("a1b2c3d4e5f6{}", "0".repeat(52))
}
const SHORT: &str = "a1b2c3d4e5f6";

// ---- containerMatch.test.ts ----

#[test]
fn matches_identical_full_ids() {
    assert!(container_id_matches(&full(), &full()));
}

#[test]
fn matches_a_stored_short_id_against_a_reported_full_id() {
    assert!(container_id_matches(&full(), SHORT));
}

#[test]
fn matches_a_stored_full_id_against_a_reported_short_id() {
    assert!(container_id_matches(SHORT, &full()));
}

#[test]
fn does_not_match_unrelated_ids() {
    assert!(!container_id_matches(&full(), &format!("f{}", "0".repeat(63))));
}

#[test]
fn does_not_match_a_short_id_that_diverges_at_the_last_character() {
    assert!(!container_id_matches(&full(), "a1b2c3d4e5f7"));
}

#[test]
fn does_not_match_when_the_stored_id_is_empty() {
    assert!(!container_id_matches(&full(), ""));
}

#[test]
fn does_not_match_when_the_reported_id_is_empty() {
    assert!(!container_id_matches("", SHORT));
}

// ---- dockerConfigHealer.test.ts ----

fn old_id() -> String {
    "a".repeat(64)
}
fn new_id() -> String {
    "b".repeat(64)
}

fn summary(over: impl FnOnce(&mut ContainerSummary)) -> ContainerSummary {
    let mut s = ContainerSummary { id: new_id(), name: "myapp-api".into(), image: "myapp:latest".into(), state: "running".into(), status: "Up 3 minutes".into(), ports: String::new() };
    over(&mut s);
    s
}

/// `containerName: None` omits the key.
fn docker(config_id: &str, config_name: &str, container_id: &str, container_name: Option<&str>) -> RunConfig {
    let mut to = json!({"containerId": container_id});
    if let Some(n) = container_name {
        to["containerName"] = json!(n);
    }
    RunConfig::from_value(json!({
        "id": config_id, "name": config_name, "type": "docker", "projectPath": "", "workspaceFolder": "/ws",
        "env": {}, "programArgs": "", "vmArgs": "", "typeOptions": to
    }))
    .unwrap()
}

fn d(container_id: &str, container_name: Option<&str>) -> RunConfig {
    docker("cfg-1", "API Server", container_id, container_name)
}

fn npm() -> RunConfig {
    RunConfig::from_value(json!({
        "id": "cfg-npm", "name": "Web", "type": "npm", "projectPath": "", "workspaceFolder": "/ws",
        "env": {}, "programArgs": "", "vmArgs": "", "typeOptions": {"scriptName": "dev", "packageManager": "npm", "nodePath": ""}
    }))
    .unwrap()
}

fn relink(id: &str, name: &str, to: &str, container_name: &str) -> HealAction {
    HealAction::Relink {
        config_id: id.into(),
        config_name: name.into(),
        old_container_id: old_id(),
        new_container_id: to.into(),
        container_name: container_name.into(),
    }
}

fn backfill(id: &str, name: &str) -> HealAction {
    HealAction::BackfillName { config_id: id.into(), container_name: name.into() }
}

#[test]
fn relinks_a_stale_id_to_the_container_with_the_same_name() {
    let plan = plan_docker_heal(&[d(&old_id(), Some("myapp-api"))], &[summary(|_| {})]);
    assert_eq!(plan, [relink("cfg-1", "API Server", &new_id(), "myapp-api")]);
}

#[test]
fn does_nothing_without_a_stored_container_name() {
    assert!(plan_docker_heal(&[d(&old_id(), None)], &[summary(|_| {})]).is_empty());
}

#[test]
fn does_not_relink_a_nameless_config_to_a_container_with_a_blank_name() {
    assert!(plan_docker_heal(&[d(&old_id(), None)], &[summary(|s| s.name = String::new())]).is_empty());
}

#[test]
fn does_nothing_when_no_live_container_carries_the_stored_name() {
    assert!(plan_docker_heal(&[d(&old_id(), Some("myapp-api"))], &[summary(|s| s.name = "unrelated".into())]).is_empty());
}

#[test]
fn does_nothing_when_two_live_containers_carry_the_stored_name() {
    let two = [summary(|_| {}), summary(|s| s.id = "c".repeat(64))];
    assert!(plan_docker_heal(&[d(&old_id(), Some("myapp-api"))], &two).is_empty());
}

#[test]
fn does_nothing_when_no_container_is_selected() {
    assert!(plan_docker_heal(&[d("", Some("myapp-api"))], &[summary(|_| {})]).is_empty());
    assert!(plan_docker_heal(&[d("  ", Some("myapp-api"))], &[summary(|_| {})]).is_empty());
}

#[test]
fn ignores_non_docker_configs() {
    assert!(plan_docker_heal(&[npm()], &[summary(|_| {})]).is_empty());
}

#[test]
fn plans_one_relink_per_affected_config() {
    let plan = plan_docker_heal(
        &[docker("cfg-1", "API Server", &old_id(), Some("myapp-api")), docker("cfg-2", "DB", &old_id(), Some("myapp-db"))],
        &[summary(|_| {}), summary(|s| {
            s.id = "d".repeat(64);
            s.name = "myapp-db".into();
        })],
    );
    assert_eq!(plan, [relink("cfg-1", "API Server", &new_id(), "myapp-api"), relink("cfg-2", "DB", &"d".repeat(64), "myapp-db")]);
}

#[test]
fn treats_a_stored_short_id_as_live_against_the_reported_full_id() {
    assert!(plan_docker_heal(&[d(&new_id()[..12], Some("myapp-api"))], &[summary(|_| {})]).is_empty());
}

#[test]
fn trims_the_stored_id_and_name() {
    let plan = plan_docker_heal(&[d(&format!(" {} ", old_id()), Some("  myapp-api "))], &[summary(|_| {})]);
    assert_eq!(plan, [relink("cfg-1", "API Server", &new_id(), "myapp-api")]);
}

#[test]
fn backfills_a_missing_container_name_while_the_container_exists() {
    assert_eq!(plan_docker_heal(&[d(&new_id(), None)], &[summary(|_| {})]), [backfill("cfg-1", "myapp-api")]);
}

#[test]
fn updates_a_stored_name_that_has_drifted() {
    assert_eq!(plan_docker_heal(&[d(&new_id(), Some("old-name"))], &[summary(|_| {})]), [backfill("cfg-1", "myapp-api")]);
}

#[test]
fn does_nothing_when_the_stored_name_already_matches() {
    assert!(plan_docker_heal(&[d(&new_id(), Some("myapp-api"))], &[summary(|_| {})]).is_empty());
}

#[test]
fn does_not_backfill_an_empty_name() {
    assert!(plan_docker_heal(&[d(&new_id(), None)], &[summary(|s| s.name = String::new())]).is_empty());
}

#[test]
fn backfills_against_a_stored_short_id() {
    assert_eq!(plan_docker_heal(&[d(&new_id()[..12], None)], &[summary(|_| {})]), [backfill("cfg-1", "myapp-api")]);
}

#[test]
fn plans_at_most_one_action_per_config() {
    let two = [summary(|_| {}), summary(|s| {
        s.id = "e".repeat(64);
        s.name = "other-name".into();
    })];
    let plan = plan_docker_heal(&[d(&new_id(), Some("other-name"))], &two);
    assert_eq!(plan, [backfill("cfg-1", "myapp-api")]);
}

#[test]
fn plans_a_backfill_and_a_relink_across_two_configs() {
    let plan = plan_docker_heal(
        &[docker("cfg-1", "A", &new_id(), None), docker("cfg-2", "B", &old_id(), Some("myapp-api"))],
        &[summary(|_| {})],
    );
    assert_eq!(plan, [backfill("cfg-1", "myapp-api"), relink("cfg-2", "B", &new_id(), "myapp-api")]);
}

// ---- DockerService.test.ts: find ----

#[test]
fn find_picks_the_row_whose_full_id_the_stored_short_id_prefixes() {
    let rows = [summary(|s| {
        s.id = "b".repeat(64);
        s.name = "other".into();
    }), summary(|s| s.id = "a".repeat(64))];
    assert_eq!(find(&rows, &"a".repeat(12)).map(|c| c.name.as_str()), Some("myapp-api"));
}

#[test]
fn find_does_not_match_a_blank_id_row_against_an_arbitrary_stored_id() {
    assert!(find(&[summary(|s| s.id = String::new())], &"a".repeat(12)).is_none());
    assert!(find(&[summary(|_| {})], "").is_none());
}
