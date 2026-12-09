//! Secrets left on disk and in storage (final review I6).
//!
//! Launch scripts hold resolved `env` values, `.env` contents and HTTP credentials; the env cache
//! (`envcache/<fnv(root)>/…`) holds the text of env files outside the project. Both are pruned
//! when they no longer belong to a configuration:
//! - [`prune_scripts`] (every listing, and after run.json changes) scrubs the files of the plugin
//!   directory named `launch-<fnv(root)>-<ide-id>…` whose IDE id is no configuration's any more
//!   (deleted, or its id changed) and no run of the project still uses. It only reads the plugin
//!   directory (a name check, then the size of a candidate) and never probes the machine. The
//!   SDK cannot delete files, so a stale file is emptied (0 bytes), which removes its secrets.
//! - [`evict_env_cache`] (after run.json changes) deletes the project's env cache entries no
//!   configuration refers to.

use std::collections::HashSet;

use openidea_plugin::{host, LogLevel, Project};

use super::{env_files, ids};
use crate::model::RunConfig;
use crate::runs::RunState;
use crate::util::hash::fnv1a64_hex;

/// The IDE id a plugin-directory file of `root` belongs to (`launch-<fnv(root)>-<ide-id>` and
/// then `.sh`, `.watch.sh`, `_line.cmd`, `_pid`, `_http.cfg`, …: an IDE id is `[a-z0-9-]` only).
pub fn owner_of(name: &str, root: &str) -> Option<String> {
    let rest = name.strip_prefix(&format!("launch-{}-", fnv1a64_hex(root)))?;
    let id: String = rest.chars().take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-').collect();
    id.starts_with("rcm-").then_some(id)
}

/// Empties the stale launch files of `root` (see the module docs); returns how many it emptied.
pub fn prune_scripts(root: &str, configs: &[RunConfig]) -> usize {
    let Ok(dir) = host::fs::plugin_dir() else { return 0 };
    let Ok(entries) = host::fs::read_dir(&dir) else { return 0 };
    let mut keep: HashSet<String> = ids::ide_ids(configs).into_iter().map(|(_, i)| i).collect();
    // A run of a configuration deleted meanwhile still needs its pid file and script.
    keep.extend(RunState::load(root).records.into_iter().map(|r| r.ide_id));
    let sep = if dir.contains('\\') { '\\' } else { '/' };
    let mut emptied = 0;
    for e in entries.iter().filter(|e| e.kind == openidea_plugin::FileKind::File) {
        let Some(owner) = owner_of(&e.name, root) else { continue };
        if keep.contains(&owner) {
            continue;
        }
        let path = format!("{dir}{sep}{}", e.name);
        if host::fs::stat(&path).is_ok_and(|st| st.size > 0) && host::fs::write_bytes(&path, &[]).is_ok() {
            emptied += 1;
        }
    }
    if emptied > 0 {
        host::log(LogLevel::Info, &format!("emptied {emptied} launch file(s) of removed configurations"));
    }
    emptied
}

/// Deletes the env cache entries of `root` that no configuration refers to.
pub fn evict_env_cache(root: &str, configs: &[RunConfig]) {
    let used: HashSet<String> = env_files::referenced_keys(configs, root).into_iter().collect();
    for k in host::storage::keys(&env_files::cache_prefix(root)).unwrap_or_default() {
        if !used.contains(&k) {
            let _ = host::storage::delete(&k);
        }
    }
}

/// After run.json was written: stale scripts and env cache entries of the project go.
pub fn after_change(project: &Project, configs: &[RunConfig]) {
    let Ok(root) = project.root() else { return };
    prune_scripts(&root, configs);
    evict_env_cache(&root, configs);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::caps;
    use crate::launch::scripts::{execution_list, pid_path, script_path};
    use crate::store::ConfigStore;
    use crate::util::platform::Platform;
    use openidea_plugin::mock::MockHost;
    use serde_json::json;

    const ROOT: &str = "/p";

    fn cc(id: &str, env_file: Option<&str>) -> serde_json::Value {
        let mut v = json!({"id":id,"name":id,"type":"custom-command","projectPath":"","workspaceFolder":"p","env":{"TOKEN":"s3cret"},"programArgs":"","vmArgs":"","typeOptions":{"command":"echo","cwd":"","shell":"default","interactive":false}});
        if let Some(f) = env_file {
            v["envFiles"] = json!([f]);
        }
        v
    }

    fn setup(configs: Vec<serde_json::Value>) -> (MockHost, Project) {
        let host = MockHost::install().with_capabilities(&["process:sh", "project.read", "project.write", "storage"]);
        host.set_project_root(Some(ROOT));
        caps::set(&["process:sh".to_string()]);
        crate::util::platform::set_for_test(Platform::Mac);
        host.add_file(".vscode/run.json", &json!({"version":"1.1.0","configurations":configs}).to_string());
        let project = host.invocation().project().expect("project");
        (host, project)
    }

    fn text(path: &str) -> String {
        host::fs::read_file(path).unwrap_or_default()
    }

    #[test]
    fn owner_of_reads_the_ide_id_of_every_file_kind() {
        let h = fnv1a64_hex(ROOT);
        for (name, id) in [
            (format!("launch-{h}-rcm-a.sh"), Some("rcm-a")),
            (format!("launch-{h}-rcm-a.watch.ps1"), Some("rcm-a")),
            (format!("launch-{h}-rcm-a-2_line.cmd"), Some("rcm-a-2")),
            (format!("launch-{h}-rcm-a_pid"), Some("rcm-a")),
            (format!("launch-{h}-rcm-a_http.cfg"), Some("rcm-a")),
            (format!("launch-{h}-cp-helper_cp.txt"), None),
            ("launch-0000000000000000-rcm-a.sh".to_string(), None),
            ("tomcat-x".to_string(), None),
        ] {
            assert_eq!(owner_of(&name, ROOT).as_deref(), id, "{name}");
        }
    }

    /// I6: deleting a configuration (or changing its id) empties its scripts, without a probe.
    #[test]
    fn scripts_of_a_deleted_config_are_emptied() {
        let (_host, project) = setup(vec![cc("a", None), cc("b", None)]);
        execution_list(&project);
        let a = script_path(ROOT, "rcm-a", Platform::Mac).unwrap();
        let b = script_path(ROOT, "rcm-b", Platform::Mac).unwrap();
        assert!(text(&a).contains("s3cret") && text(&b).contains("s3cret"));
        crate::util::calls::reset();
        ConfigStore::mutate(&project, |f| {
            f.remove("b");
            Ok(())
        })
        .unwrap();
        assert!(text(&a).contains("s3cret"), "a is kept");
        assert_eq!(text(&b), "", "b's secrets are gone");
        for probe in ["run_command", "start", "find_files", "sdks"] {
            assert_eq!(crate::util::calls::count(probe), 0, "{probe}");
        }
    }

    #[test]
    fn listing_prunes_leftovers_but_keeps_files_of_live_runs() {
        let (host, project) = setup(vec![cc("a", None)]);
        let stale = script_path(ROOT, "rcm-gone", Platform::Mac).unwrap();
        let live = pid_path(ROOT, "rcm-running").unwrap();
        host.add_external_file(&stale, "export TOKEN='s3cret'\n");
        host.add_external_file(&live, "pid=1\nstart=x\nnonce=n\n");
        let mut st = RunState::load(ROOT);
        let mut r = crate::runs::RunRecord::new("running", "rcm-running", crate::runs::RunPhase::Running);
        r.op_id = "op".into();
        st.upsert(r);
        st.save();
        execution_list(&project);
        assert_eq!(text(&stale), "");
        assert!(text(&live).contains("pid=1"));
        // Already emptied files are not written again.
        let configs = vec![RunConfig::from_value(cc("a", None)).unwrap()];
        assert_eq!(prune_scripts(ROOT, &configs), 0);
    }

    /// I6: env cache entries no configuration refers to are evicted when run.json changes.
    #[test]
    fn env_cache_entries_of_removed_configs_are_evicted() {
        let (_host, project) = setup(vec![cc("a", Some("../a.env")), cc("b", Some("../b.env"))]);
        let configs = crate::store::ConfigStore::load(&project);
        let crate::store::Loaded::Ok(f) = configs else { panic!() };
        let keys = env_files::referenced_keys(&f.configs().0, ROOT);
        assert_eq!(keys.len(), 2);
        for k in &keys {
            host::storage::set(k, "TOKEN=s3cret\n").unwrap();
        }
        let other = env_files::cache_prefix("/other") + "x";
        host::storage::set(&other, "KEEP=1\n").unwrap();
        ConfigStore::mutate(&project, |f| {
            f.remove("b");
            Ok(())
        })
        .unwrap();
        assert!(host::storage::get(&keys[0]).unwrap().is_some(), "a's file is still referenced");
        assert!(host::storage::get(&keys[1]).unwrap().is_none(), "b's is evicted");
        assert!(host::storage::get(&other).unwrap().is_some(), "another project's entries are untouched");
    }

    #[test]
    fn legacy_cache_entries_are_dropped_once() {
        let (_host, _project) = setup(vec![]);
        host::storage::set("envcache/0123456789abcdef", "OLD=1").unwrap();
        let scoped = env_files::cache_prefix(ROOT) + "x";
        host::storage::set(&scoped, "NEW=1").unwrap();
        env_files::drop_legacy_cache();
        assert!(host::storage::get("envcache/0123456789abcdef").unwrap().is_none());
        assert!(host::storage::get(&scoped).unwrap().is_some());
    }
}
