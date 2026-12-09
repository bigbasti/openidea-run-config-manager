//! Reads and writes `<project root>/.vscode/run.json` through the SDK.
//!
//! A file that fails to parse is never overwritten: `load` reports `Broken`
//! (with the last good parse) and `mutate` refuses to write.

use openidea_plugin::host::storage;
use openidea_plugin::{Error, Project};

use crate::model::run_file::RunFile;
use crate::util::hash::fnv1a64_hex;

const RUN_JSON: &str = ".vscode/run.json";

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
            Err(e) => Loaded::Broken { error: format!("cannot read run.json: {e}"), last_good: last_good(project) },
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
        save_if_changed(project, file).map(|_| ())
    }

    /// Applies `f` to the current file (an empty one when missing) and saves.
    /// A broken file is never touched.
    pub fn mutate(project: &Project, f: impl FnOnce(&mut RunFile) -> Result<(), String>) -> Result<RunFile, String> {
        let mut file = match Self::load(project) {
            Loaded::Missing => RunFile::empty(),
            Loaded::Ok(file) => file,
            Loaded::Broken { error, .. } => return Err(format!("run.json has a syntax error: {error}")),
        };
        f(&mut file)?;
        save_if_changed(project, &file).map_err(|e| format!("cannot write run.json: {e}"))?;
        let _ = storage::set(&cache_key(project), &file.to_text());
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
    Ok(true)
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

    #[test]
    fn syntax_error_keeps_last_good_and_never_writes() {
        let (h, p) = setup();
        h.add_file(".vscode/run.json", GOOD);
        assert!(matches!(ConfigStore::load(&p), Loaded::Ok(_)));
        h.add_file(".vscode/run.json", "{");
        match ConfigStore::load(&p) {
            Loaded::Broken { last_good: Some(f), .. } => assert_eq!(f.configs().0.len(), 1),
            other => panic!("unexpected {other:?}"),
        }
        let err = ConfigStore::mutate(&p, |_| Ok(())).unwrap_err();
        assert!(err.starts_with("run.json has a syntax error: "), "{err}");
        assert_eq!(p.read_file(".vscode/run.json").unwrap(), "{");
    }

    #[test]
    fn edit_keeps_untouched_config_bytes() {
        let (h, p) = setup();
        h.add_file(".vscode/run.json", GOOD);
        let out = ConfigStore::mutate(&p, |f| {
            f.insert_new(json!({"id":"b","name":"B","type":"custom-command","projectPath":"","workspaceFolder":"ws","env":{},"programArgs":"","vmArgs":"","typeOptions":{"command":"pwd","cwd":"","shell":"default","interactive":false}}));
            Ok(())
        })
        .unwrap();
        assert_eq!(out.configs().0.len(), 2);
        let text = p.read_file(".vscode/run.json").unwrap();
        assert!(text.contains("\"version\": \"1.0.0\""));
        assert!(text.contains("\"x-unknown\": 1"));
        assert!(text.contains("\"id\": \"a\""));
        assert!(text.contains("\"id\": \"b\""));
    }
}
