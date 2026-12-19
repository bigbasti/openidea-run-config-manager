//! Reads and writes `<project root>/.vscode/run.json` through the SDK.
//!
//! A file that fails to parse is never overwritten: `load` reports `Broken`
//! (with the last good parse) and `mutate` refuses to write.

use openidea_plugin::host::storage;
use openidea_plugin::{Error, Project};

use crate::model::run_file::RunFile;
use crate::util::hash::fnv1a64_hex;

const RUN_JSON: &str = ".vscode/run.json";
const READ_ERROR: &str = "cannot read run.json";

#[derive(Debug, Clone, PartialEq)]
pub enum Loaded {
    Missing,
    Ok(RunFile),
    Broken { error: String, last_good: Option<RunFile> },
}

pub struct ConfigStore;

fn cache_key(project: &Project) -> String {
    let root = project.root().unwrap_or_default();
    format!("last-good/{}", fnv1a64_hex(&root))
}

fn last_good(project: &Project) -> Option<RunFile> {
    let text = storage::get(&cache_key(project)).ok().flatten()?;
    RunFile::parse(&text).ok()
}

impl ConfigStore {
    pub fn load(project: &Project) -> Loaded {
        match project.read_file(RUN_JSON) {
            Err(Error::NotFound(_)) => Loaded::Missing,
            Err(e) => Loaded::Broken { error: format!("{READ_ERROR}: {e}"), last_good: last_good(project) },
            Ok(text) => match RunFile::parse(&text) {
                Ok(file) => {
                    let _ = storage::set(&cache_key(project), &file.to_text());
                    Loaded::Ok(file)
                }
                Err(error) => Loaded::Broken { error, last_good: last_good(project) },
            },
        }
    }

    pub fn save(project: &Project, file: &RunFile) -> Result<(), Error> {
        save_if_changed(project, file)?;
        // The file now holds exactly this content, so it is the newest good parse.
        let _ = storage::set(&cache_key(project), &file.to_text());
        Ok(())
    }

    /// Applies `f` to the current file (an empty one when missing) and saves.
    /// A broken file is never touched.
    pub fn mutate(project: &Project, f: impl FnOnce(&mut RunFile) -> Result<(), String>) -> Result<RunFile, String> {
        let mut file = match Self::load(project) {
            Loaded::Missing => RunFile::empty(),
            Loaded::Ok(file) => file,
            Loaded::Broken { error, .. } if error.starts_with(READ_ERROR) => return Err(error),
            Loaded::Broken { error, .. } => return Err(format!("run.json has a syntax error: {error}")),
        };
        f(&mut file)?;
        Self::save(project, &file).map_err(|e| format!("cannot write run.json: {e}"))?;
        // A removed configuration (or one whose id changed) leaves no secrets behind.
        crate::launch::cleanup::after_change(project, &file.configs().0);
        Ok(file)
    }
}

/// Writes only when the text differs; `true` means the file was written.
pub(crate) fn save_if_changed(project: &Project, file: &RunFile) -> Result<bool, Error> {
    let text = file.to_text();
    match project.read_file(RUN_JSON) {
        Ok(current) if current == text => return Ok(false),
        Ok(_) | Err(Error::NotFound(_)) => {}
        Err(e) => return Err(e),
    }
    project.write_file(RUN_JSON, &text)?;
    refresh_ide_list(project);
    Ok(true)
}

/// Asks the IDE to list the plugin's run configurations of `project` again (API 1.24). The
/// refresh is asynchronous (the IDE re-lists after this call returns), so unlike running the
/// "Reload Run Configurations" action it does not call back into the busy plugin. Calls within a
/// few hundred milliseconds are coalesced by the host; failures (an untrusted project, a call from
/// inside the configuration listing) only mean the list stays as it is.
pub fn refresh_ide_list(project: &Project) {
    if let Err(e) = openidea_plugin::host::refresh_run_configurations(Some(project)) {
        openidea_plugin::host::log(openidea_plugin::LogLevel::Debug, &format!("run configurations not refreshed: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::mock::MockHost;
    use serde_json::json;

    fn setup() -> (MockHost, Project) {
        let host = MockHost::install();
        host.set_project_root(Some("/p"));
        let project = host.invocation().project().expect("project");
        (host, project)
    }

    const GOOD: &str = "{\n  \"version\": \"1.0.0\",\n  \"x-unknown\": 1,\n  \"configurations\": [\n    {\"id\":\"a\",   \"name\":\"A\", \"type\":\"custom-command\", \"projectPath\":\"\", \"workspaceFolder\":\"ws\", \"env\":{}, \"programArgs\":\"\", \"vmArgs\":\"\", \"typeOptions\":{\"command\":\"ls\",\"cwd\":\"\",\"shell\":\"default\",\"interactive\":false}}\n  ]\n}\n";

    #[test]
    fn load_missing() {
        let (_h, p) = setup();
        assert_eq!(ConfigStore::load(&p), Loaded::Missing);
    }

    #[test]
    fn mutate_creates_file() {
        let (_h, p) = setup();
        let out = ConfigStore::mutate(&p, |_| Ok(())).unwrap();
        assert_eq!(out, RunFile::empty());
        assert_eq!(p.read_file(".vscode/run.json").unwrap(), RunFile::empty().to_text());
        assert!(matches!(ConfigStore::load(&p), Loaded::Ok(_)));
    }

    /// A written run.json asks the IDE to list the configurations again (API 1.24); an unchanged
    /// one does not.
    #[test]
    fn a_written_file_refreshes_the_ides_list() {
        let (h, p) = setup();
        let file = RunFile::empty();
        assert!(save_if_changed(&p, &file).unwrap());
        assert!(!save_if_changed(&p, &file).unwrap());
        assert_eq!(h.refreshed_run_configurations(), vec![Some("/p".to_string())]);
    }

    #[test]
    fn noop_save_does_not_write() {
        let (h, p) = setup();
        let file = RunFile::empty();
        assert!(save_if_changed(&p, &file).unwrap());
        assert!(!save_if_changed(&p, &file).unwrap());
        ConfigStore::save(&p, &file).unwrap();
        assert_eq!(p.read_file(".vscode/run.json").unwrap(), file.to_text());
        let _ = h;
    }

    fn cfg(id: &str, cmd: &str) -> serde_json::Value {
        json!({"id":id,"name":id,"type":"custom-command","projectPath":"","workspaceFolder":"ws","env":{},"programArgs":"","vmArgs":"","typeOptions":{"command":cmd,"cwd":"","shell":"default","interactive":false}})
    }

    fn file_of(ids: &[&str]) -> RunFile {
        let mut f = RunFile::empty();
        for id in ids {
            f.insert_new(cfg(id, "ls"));
        }
        f
    }

    fn broken_last_good(p: &Project) -> Option<RunFile> {
        match ConfigStore::load(p) {
            Loaded::Broken { last_good, .. } => last_good,
            other => panic!("expected Broken, got {other:?}"),
        }
    }

    #[test]
    fn syntax_error_keeps_last_good_and_never_writes() {
        let (h, p) = setup();
        h.add_file(".vscode/run.json", GOOD);
        let good = RunFile::parse(GOOD).unwrap();
        assert_eq!(ConfigStore::load(&p), Loaded::Ok(good.clone()));
        h.add_file(".vscode/run.json", "{");
        assert_eq!(broken_last_good(&p), Some(good));
        let err = ConfigStore::mutate(&p, |_| Ok(())).unwrap_err();
        assert!(err.starts_with("run.json has a syntax error: "), "{err}");
        assert_eq!(p.read_file(".vscode/run.json").unwrap(), "{");
    }

    #[test]
    fn last_good_tracks_newest_load() {
        let (h, p) = setup();
        let (v1, v2) = (file_of(&["a"]), file_of(&["a", "b"]));
        h.add_file(".vscode/run.json", &v1.to_text());
        ConfigStore::load(&p);
        h.add_file(".vscode/run.json", &v2.to_text());
        ConfigStore::load(&p);
        h.add_file(".vscode/run.json", "{");
        assert_eq!(broken_last_good(&p), Some(v2));
    }

    #[test]
    fn mutate_updates_last_good() {
        let (h, p) = setup();
        h.add_file(".vscode/run.json", &file_of(&["a"]).to_text());
        ConfigStore::load(&p);
        let out = ConfigStore::mutate(&p, |f| {
            f.insert_new(cfg("b", "pwd"));
            Ok(())
        })
        .unwrap();
        h.add_file(".vscode/run.json", "{");
        assert_eq!(broken_last_good(&p), Some(out));
    }

    #[test]
    fn save_updates_last_good_even_when_unchanged() {
        let (h, p) = setup();
        let v1 = file_of(&["a"]);
        ConfigStore::save(&p, &v1).unwrap();
        h.add_file(".vscode/run.json", "{");
        assert_eq!(broken_last_good(&p), Some(v1.clone()));
        // No-op save (file already holds the text) must still record the cache.
        h.add_file(".vscode/run.json", &v1.to_text());
        let _ = h.storage();
        storage::delete(&cache_key(&p)).unwrap();
        ConfigStore::save(&p, &v1).unwrap();
        h.add_file(".vscode/run.json", "{");
        assert_eq!(broken_last_good(&p), Some(v1));
    }

    #[test]
    fn edit_keeps_untouched_config_bytes() {
        let (h, p) = setup();
        let mut start = RunFile::empty();
        let mut a = cfg("a", "ls");
        a["x-unknown"] = json!({"k": [1, 2]});
        start.insert_new(a);
        start.insert_new(cfg("b", "ls"));
        let before = start.to_text();
        h.add_file(".vscode/run.json", &before);
        let block = |t: &str, id: &str| {
            let at = t.find(&format!("\"id\": \"{id}\"")).unwrap();
            let from = t[..at].rfind("    {\n").unwrap();
            let to = at + t[at..].find("\n    }").unwrap() + "\n    }".len();
            t[from..to].to_string()
        };
        ConfigStore::mutate(&p, |f| {
            let mut b = f.find("b").unwrap().to_value();
            b["name"] = json!("renamed");
            f.upsert(b).map(|_| ())
        })
        .unwrap();
        let after = p.read_file(".vscode/run.json").unwrap();
        assert_eq!(block(&after, "a"), block(&before, "a"));
        assert!(after.contains("\"x-unknown\""));
        assert!(after.contains("\"name\": \"renamed\""));
        assert_ne!(block(&after, "b"), block(&before, "b"));
    }
}
