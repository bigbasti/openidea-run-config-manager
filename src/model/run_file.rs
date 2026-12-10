//! The whole run.json document, kept as a `serde_json` object so that unknown
//! keys and the file's `version` survive every write (D3).

use std::collections::HashSet;

use serde_json::{Map, Value};

use super::config::{InvalidConfig, RunConfig};
use super::keys::{type_option_keys, BASE_KEYS};
use super::SCHEMA_VERSION;

// ---- folder paths (port of src/shared/folderPath.ts) ----

/// Trimmed, non-empty segments of a slash path.
pub fn split_folder_path(p: &str) -> Vec<String> {
    p.split('/').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect()
}

/// Every prefix of the path, inclusive: `A/B/C` gives `A`, `A/B`, `A/B/C`.
pub fn ancestor_paths(path: &str) -> Vec<String> {
    let parts = split_folder_path(path);
    (1..=parts.len()).map(|i| parts[..i].join("/")).collect()
}

/// Is `child` a strict descendant of `parent`?
pub fn is_strict_descendant(child: &str, parent: &str) -> bool {
    !parent.is_empty() && child != parent && child.starts_with(&format!("{parent}/"))
}

/// Same rule as the zod `FolderPathSchema`.
pub fn is_valid_folder_path(p: &str) -> bool {
    !p.trim().is_empty()
        && !p.starts_with('/')
        && !p.ends_with('/')
        && !p.contains("//")
        && p.split('/').all(|s| !s.trim().is_empty())
}

// ---- run file ----

#[derive(Debug, Clone, PartialEq)]
pub struct RunFile {
    root: Map<String, Value>,
}

impl RunFile {
    /// A new file: current schema version, no configurations.
    pub fn empty() -> RunFile {
        let mut root = Map::new();
        root.insert("version".into(), Value::String(SCHEMA_VERSION.into()));
        root.insert("configurations".into(), Value::Array(Vec::new()));
        RunFile { root }
    }

    pub fn parse(text: &str) -> Result<RunFile, String> {
        let value: Value = serde_json::from_str(text).map_err(|e| format!("Invalid JSON: {e}"))?;
        let Value::Object(root) = value else {
            return Err("run.json must contain a JSON object".to_string());
        };
        if !matches!(root.get("configurations"), Some(Value::Array(_))) {
            return Err("Schema error at \"configurations\": expected an array".to_string());
        }
        Ok(RunFile { root })
    }

    /// Equal to `JSON.stringify(file, null, 2) + "\n"`.
    pub fn to_text(&self) -> String {
        let mut text = serde_json::to_string_pretty(&self.root).expect("a JSON object always serializes");
        text.push('\n');
        text
    }

    fn entries(&self) -> &Vec<Value> {
        match self.root.get("configurations") {
            Some(Value::Array(a)) => a,
            _ => unreachable!("checked in parse/empty"),
        }
    }

    fn entries_mut(&mut self) -> &mut Vec<Value> {
        match self.root.get_mut("configurations") {
            Some(Value::Array(a)) => a,
            _ => unreachable!("checked in parse/empty"),
        }
    }

    /// Valid configurations plus the entries that failed validation (kept in the file untouched).
    pub fn configs(&self) -> (Vec<RunConfig>, Vec<InvalidConfig>) {
        let mut valid = Vec::new();
        let mut invalid = Vec::new();
        for (index, entry) in self.entries().iter().enumerate() {
            match RunConfig::from_value(entry.clone()) {
                Ok(c) => valid.push(c),
                Err(reason) => {
                    let text = |k: &str| entry.get(k).and_then(Value::as_str).map(str::to_string);
                    invalid.push(InvalidConfig { index, id: text("id"), name: text("name"), reason });
                }
            }
        }
        (valid, invalid)
    }

    pub fn find(&self, id: &str) -> Option<RunConfig> {
        self.entries()
            .iter()
            .find(|e| e.get("id").and_then(Value::as_str) == Some(id))
            .and_then(|e| RunConfig::from_value(e.clone()).ok())
    }

    fn position(&self, id: &str) -> Option<usize> {
        self.entries().iter().position(|e| e.get("id").and_then(Value::as_str) == Some(id))
    }

    /// Saves an edited configuration. An existing id is merged into the stored object
    /// (only keys the port knows are replaced or removed); a new id is appended.
    pub fn upsert(&mut self, edited: Value) -> Result<RunConfig, String> {
        let edited = RunConfig::from_value(edited)?;
        let Some(index) = self.position(edited.id()) else {
            self.entries_mut().push(edited.to_value());
            return Ok(edited);
        };
        let Value::Object(mut merged) = self.entries()[index].clone() else {
            unreachable!("position() only matches objects");
        };
        let old_kind = merged.get("type").and_then(Value::as_str).unwrap_or("").to_string();
        let edited_map = edited.map();
        for key in BASE_KEYS.iter().filter(|k| **k != "typeOptions") {
            sync_key(&mut merged, edited_map, key);
        }
        let edited_options = edited_map.get("typeOptions").and_then(Value::as_object).expect("validated");
        if old_kind == edited.kind() {
            if !matches!(merged.get("typeOptions"), Some(Value::Object(_))) {
                merged.insert("typeOptions".into(), Value::Object(Map::new()));
            }
            if let Some(Value::Object(options)) = merged.get_mut("typeOptions") {
                for key in type_option_keys(edited.kind()) {
                    sync_key(options, edited_options, key);
                }
            }
        } else {
            // A different type has different options; the old ones no longer apply.
            merged.insert("typeOptions".into(), Value::Object(edited_options.clone()));
        }
        let saved = RunConfig::from_value(Value::Object(merged))?;
        self.entries_mut()[index] = saved.to_value();
        Ok(saved)
    }

    /// Appends a configuration without looking for an existing id.
    pub fn insert_new(&mut self, cfg: Value) {
        self.entries_mut().push(cfg);
    }

    /// Replaces the entry at `index` (repairing an invalid entry where it stands).
    pub fn replace_at(&mut self, index: usize, cfg: Value) -> bool {
        match self.entries_mut().get_mut(index) {
            Some(slot) => {
                *slot = cfg;
                true
            }
            None => false,
        }
    }

    /// The stored entry at `index` of `configurations`, valid or not.
    pub fn raw_entry(&self, index: usize) -> Option<&Value> {
        self.entries().get(index)
    }

    /// Removes the entry at `index` (used for invalid entries, which may lack an id).
    pub fn remove_at(&mut self, index: usize) -> bool {
        if index < self.entries().len() {
            self.entries_mut().remove(index);
            true
        } else {
            false
        }
    }

    pub fn remove(&mut self, id: &str) -> bool {
        match self.position(id) {
            Some(i) => {
                self.entries_mut().remove(i);
                true
            }
            None => false,
        }
    }

    // ---- groups ----

    /// The `groups` array as stored (only the persisted folders).
    fn stored_groups(&self) -> Vec<String> {
        match self.root.get("groups") {
            Some(Value::Array(a)) => a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
            _ => Vec::new(),
        }
    }

    /// Persists the list, dropping duplicates but keeping the given order.
    fn set_stored_groups(&mut self, paths: Vec<String>) {
        let mut seen = HashSet::new();
        let deduped: Vec<Value> = paths.into_iter().filter(|p| seen.insert(p.clone())).map(Value::String).collect();
        if deduped.is_empty() && !self.root.contains_key("groups") {
            return;
        }
        if self.root.get("groups") == Some(&Value::Array(deduped.clone())) {
            return;
        }
        self.root.insert("groups".into(), Value::Array(deduped));
    }

    fn ensure_folders(&mut self, path: &str) {
        let mut known = self.stored_groups();
        let before = known.len();
        for a in ancestor_paths(path) {
            if !known.contains(&a) {
                known.push(a);
            }
        }
        if known.len() != before {
            self.set_stored_groups(known);
        }
    }

    /// Every folder path, sorted: persisted folders and configuration groups, with all ancestors.
    pub fn groups(&self) -> Vec<String> {
        let mut out: HashSet<String> = HashSet::new();
        for p in self.stored_groups() {
            out.extend(ancestor_paths(&p));
        }
        for config in self.configs().0 {
            if let Some(g) = config.group() {
                out.extend(ancestor_paths(g.trim()));
            }
        }
        let mut out: Vec<String> = out.into_iter().collect();
        out.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b)));
        out
    }

    /// Creates a folder and its ancestors. Invalid paths are ignored.
    pub fn add_group(&mut self, path: &str) {
        let path = path.trim();
        if is_valid_folder_path(path) {
            self.ensure_folders(path);
        }
    }

    /// Moves a configuration into a folder (`Some`), or to the top level (`None`).
    /// Unknown ids and invalid paths are ignored.
    pub fn set_group(&mut self, id: &str, group: Option<&str>) {
        let Some(index) = self.position(id) else { return };
        let group = group.map(str::trim).filter(|g| !g.is_empty());
        if let Some(g) = group {
            if !is_valid_folder_path(g) {
                return;
            }
            self.ensure_folders(g);
        }
        if let Value::Object(entry) = &mut self.entries_mut()[index] {
            match group {
                Some(g) => {
                    entry.insert("group".into(), Value::String(g.to_string()));
                }
                None => {
                    entry.shift_remove("group");
                }
            }
        }
    }

    /// Drag and drop of a configuration (`RunConfigService.moveConfigToIndex`): moves it right
    /// before the configuration `before` (to the end when `None` or unknown) and into `group`
    /// (`None`: top level), in one write. Unknown ids and invalid paths change nothing.
    pub fn move_config(&mut self, id: &str, before: Option<&str>, group: Option<&str>) -> bool {
        let group = group.map(str::trim).filter(|g| !g.is_empty());
        if group.is_some_and(|g| !is_valid_folder_path(g)) || before == Some(id) {
            return false;
        }
        let Some(from) = self.position(id) else { return false };
        let entry = self.entries_mut().remove(from);
        let to = before.and_then(|b| self.position(b)).unwrap_or(self.entries().len());
        self.entries_mut().insert(to, entry);
        self.set_group(id, group);
        true
    }

    /// Drag and drop of a folder (`GroupService.moveFolder`): moves `path` with its sub-folders and
    /// members under `new_parent` (`""`: top level). Dropping a folder into itself or one of its
    /// sub-folders is refused.
    pub fn move_group(&mut self, path: &str, new_parent: &str) -> Result<(), String> {
        let (path, parent) = (path.trim(), new_parent.trim());
        if path.is_empty() {
            return Ok(());
        }
        if !parent.is_empty() && !is_valid_folder_path(parent) {
            return Err("Invalid destination folder path.".into());
        }
        if parent == path || is_strict_descendant(parent, path) {
            return Err("Cannot drop a folder into itself or one of its descendants.".into());
        }
        let name = path.rsplit('/').next().unwrap_or(path);
        let target = if parent.is_empty() { name.to_string() } else { format!("{parent}/{name}") };
        if target == path {
            return Ok(());
        }
        if self.groups().contains(&target) {
            return Err(format!("Folder \"{target}\" already exists"));
        }
        self.rename_group(path, &target);
        Ok(())
    }

    /// Renames a folder; members, sub-folders and their members follow.
    pub fn rename_group(&mut self, from: &str, to: &str) {
        let to = to.trim();
        if !is_valid_folder_path(to) || to == from {
            return;
        }
        let rewrite = |p: &str| -> Option<String> {
            if p == from {
                Some(to.to_string())
            } else if is_strict_descendant(p, from) {
                Some(format!("{to}{}", &p[from.len()..]))
            } else {
                None
            }
        };
        for entry in self.entries_mut() {
            if let Value::Object(map) = entry {
                if let Some(new) = map.get("group").and_then(Value::as_str).and_then(rewrite) {
                    map.insert("group".into(), Value::String(new));
                }
            }
        }
        let known = self.stored_groups().into_iter().map(|p| rewrite(&p).unwrap_or(p)).collect();
        self.set_stored_groups(known);
    }

    /// Deletes a folder and its sub-folders; members lose their `group`, configurations survive.
    pub fn delete_group(&mut self, path: &str) {
        let path = path.trim();
        if path.is_empty() {
            return;
        }
        let in_subtree = |p: &str| p == path || is_strict_descendant(p, path);
        for entry in self.entries_mut() {
            if let Value::Object(map) = entry {
                if map.get("group").and_then(Value::as_str).is_some_and(in_subtree) {
                    map.shift_remove("group");
                }
            }
        }
        let known = self.stored_groups();
        let kept: Vec<String> = known.iter().filter(|p| !in_subtree(p)).cloned().collect();
        if kept.len() != known.len() {
            self.set_stored_groups(kept);
        }
    }
}

/// Copies `key` from `edited` into `target` (keeping its position), or removes it when absent.
fn sync_key(target: &mut Map<String, Value>, edited: &Map<String, Value>, key: &str) {
    match edited.get(key) {
        Some(v) => {
            target.insert(key.to_string(), v.clone());
        }
        None => {
            target.shift_remove(key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::DependencyEntry;
    use serde_json::json;

    const FIXTURE: &str = include_str!("../../tests/fixtures/runjson/vscode-written.json");
    const ID_API: &str = "00000000-0000-4000-8000-000000000002";
    const ID_WEB: &str = "00000000-0000-4000-8000-000000000001";

    fn cc(id: &str, name: &str, group: Option<&str>) -> Value {
        let mut v = json!({
            "id": id, "name": name, "type": "custom-command", "projectPath": "", "workspaceFolder": "ws",
            "env": {}, "programArgs": "", "vmArgs": "",
            "typeOptions": {"command": "echo", "cwd": "", "shell": "default", "interactive": false}
        });
        if let Some(g) = group {
            v["group"] = json!(g);
        }
        v
    }

    fn file_with(configs: Vec<Value>) -> RunFile {
        let mut f = RunFile::empty();
        for c in configs {
            f.insert_new(c);
        }
        f
    }

    fn group_of(f: &RunFile, id: &str) -> Option<String> {
        f.find(id).unwrap().group().map(str::to_string)
    }

    #[test]
    fn roundtrip_is_byte_identical() {
        assert_eq!(RunFile::parse(FIXTURE).unwrap().to_text(), FIXTURE);
    }

    #[test]
    fn preserves_unknown_keys_and_version() {
        let mut f = RunFile::parse(FIXTURE).unwrap();
        let mut edited = f.find(ID_API).unwrap().to_value();
        edited["name"] = json!("Renamed API");
        edited["typeOptions"]["profiles"] = json!("prod");
        let saved = f.upsert(edited).unwrap();
        assert_eq!(saved.name(), "Renamed API");

        let after: Value = serde_json::from_str(&f.to_text()).unwrap();
        let before: Value = serde_json::from_str(FIXTURE).unwrap();
        assert_eq!(after["version"], "1.0.2");
        assert_eq!(after["groups"], before["groups"]);
        let (b, a) = (before["configurations"].as_array().unwrap(), after["configurations"].as_array().unwrap());
        assert_eq!(a.len(), b.len());
        for i in 0..b.len() {
            if i != 1 {
                assert_eq!(a[i], b[i], "config {i} untouched");
            }
        }
        assert_eq!(a[1]["name"], "Renamed API");
        assert_eq!(a[1]["monitoring"], b[1]["monitoring"]);
        assert_eq!(a[1]["futureKey"], b[1]["futureKey"]);
        assert_eq!(a[1]["typeOptions"]["customUiHint"], "keep me");
        assert_eq!(a[1]["typeOptions"]["profiles"], "prod");
        // Key order of the stored object is kept.
        let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
        assert_eq!(keys(&a[1]), keys(&b[1]));
    }

    #[test]
    fn untouched_configs_keep_their_text_slice() {
        let mut f = RunFile::parse(FIXTURE).unwrap();
        let mut edited = f.find(ID_API).unwrap().to_value();
        edited["name"] = json!("X");
        f.upsert(edited).unwrap();
        let text = f.to_text();
        let start = FIXTURE.find("\"id\": \"00000000-0000-4000-8000-000000000003\"").unwrap();
        let slice = &FIXTURE[start..start + 200];
        assert!(text.contains(slice));
    }

    #[test]
    fn clearing_known_optional_field_removes_it() {
        let mut f = RunFile::parse(FIXTURE).unwrap();
        let mut edited = f.find(ID_API).unwrap().to_value();
        assert!(edited.get("port").is_some());
        edited.as_object_mut().unwrap().remove("port");
        edited["typeOptions"].as_object_mut().unwrap().remove("debugPort");
        let saved = f.upsert(edited).unwrap();
        assert_eq!(saved.port(), None);
        assert!(saved.opt("debugPort").is_none());
        let stored = f.find(ID_API).unwrap().to_value();
        assert!(stored.get("port").is_none());
        assert!(stored["typeOptions"].get("debugPort").is_none());
        assert!(stored.get("monitoring").is_some());
        assert!(stored["typeOptions"].get("customUiHint").is_some());
    }

    #[test]
    fn same_type_upsert_keeps_key_order_with_key_after_type_options() {
        let mut v = cc("a", "A", None);
        v.as_object_mut().unwrap().insert("trailing".into(), json!({"x": 1}));
        let mut f = RunFile::empty();
        f.insert_new(v.clone());
        let keys = |f: &RunFile| f.find("a").unwrap().to_value().as_object().unwrap().keys().cloned().collect::<Vec<_>>();
        let before = keys(&f);
        assert_eq!(before.last().unwrap(), "trailing");
        v["name"] = json!("B");
        v["typeOptions"]["command"] = json!("ls");
        f.upsert(v).unwrap();
        assert_eq!(keys(&f), before);
        assert_eq!(f.find("a").unwrap().opt_str("command"), "ls");
    }

    #[test]
    fn group_ops_do_not_add_groups_key_when_nothing_changes() {
        let mut f = file_with(vec![cc("a", "A", Some("Old"))]);
        f.rename_group("Old", "New");
        assert_eq!(group_of(&f, "a").as_deref(), Some("New"));
        assert!(!f.to_text().contains("\"groups\""));
        f.delete_group("New");
        assert!(!f.to_text().contains("\"groups\""));
        let before = f.to_text();
        f.rename_group("Nope", "Other");
        assert_eq!(f.to_text(), before);
    }

    #[test]
    fn groups_skips_invalid_entries() {
        let mut f = RunFile::empty();
        f.insert_new(json!({"id": "x", "group": "Ghost"}));
        assert!(f.groups().is_empty());
    }

    #[test]
    fn removal_keeps_order_of_remaining_keys() {
        let mut f = RunFile::parse(FIXTURE).unwrap();
        let mut edited = f.find(ID_API).unwrap().to_value();
        edited.as_object_mut().unwrap().remove("workspaceFolder");
        f.upsert(edited).unwrap();
        let keys: Vec<String> = f.find(ID_API).unwrap().to_value().as_object().unwrap().keys().cloned().collect();
        assert_eq!(&keys[..4], ["id", "name", "type", "projectPath"]);
        assert_eq!(keys[4], "env");
    }

    #[test]
    fn new_id_appends_and_new_file_uses_current_version() {
        let mut f = RunFile::empty();
        f.upsert(cc("id-a", "A", None)).unwrap();
        f.upsert(cc("id-b", "B", None)).unwrap();
        f.upsert(cc("id-a", "A2", None)).unwrap();
        let (configs, invalid) = f.configs();
        assert!(invalid.is_empty());
        assert_eq!(configs.iter().map(|c| c.name()).collect::<Vec<_>>(), ["A2", "B"]);
        assert!(f.to_text().starts_with("{\n  \"version\": \"1.1.0\""));
    }

    #[test]
    fn upsert_rejects_invalid_config() {
        let mut f = RunFile::empty();
        assert!(f.upsert(json!({"id": "x"})).is_err());
        assert!(f.configs().0.is_empty());
    }

    #[test]
    fn type_change_replaces_type_options() {
        let mut f = file_with(vec![cc("a", "A", None)]);
        let mut edited = cc("a", "A", None);
        edited["type"] = json!("docker");
        edited["typeOptions"] = json!({"containerId": "c1"});
        f.upsert(edited).unwrap();
        assert_eq!(f.find("a").unwrap().to_value()["typeOptions"], json!({"containerId": "c1"}));
    }

    #[test]
    fn invalid_entry_isolated() {
        let mut text = RunFile::empty();
        text.insert_new(cc("a", "A", None));
        let mut v: Value = serde_json::from_str(&text.to_text()).unwrap();
        v["configurations"].as_array_mut().unwrap().push(json!({"id": "x"}));
        v["configurations"].as_array_mut().unwrap().push(cc("b", "B", None));
        let f = RunFile::parse(&serde_json::to_string(&v).unwrap()).unwrap();
        let (configs, invalid) = f.configs();
        assert_eq!(configs.len(), 2);
        assert_eq!(invalid.len(), 1);
        assert_eq!(invalid[0].index, 1);
        assert_eq!(invalid[0].id.as_deref(), Some("x"));
        assert_eq!(invalid[0].name, None);
        assert!(invalid[0].reason.contains("name"), "{}", invalid[0].reason);
        // Invalid entries survive a write.
        assert!(f.to_text().contains("\"id\": \"x\""));
    }

    #[test]
    fn parse_errors() {
        assert!(RunFile::parse("not json").unwrap_err().contains("Invalid JSON"));
        assert!(RunFile::parse("[]").is_err());
        assert!(RunFile::parse("{\"version\": \"1.0.0\"}").is_err());
    }

    #[test]
    fn empty_file_text() {
        assert_eq!(RunFile::empty().to_text(), "{\n  \"version\": \"1.1.0\",\n  \"configurations\": []\n}\n");
    }

    #[test]
    fn json_stringify_parity() {
        let text = RunFile::parse(FIXTURE).unwrap().to_text();
        assert!(text.contains("Café / ü"), "non-ASCII and / are not escaped");
        assert!(text.contains("\"debugPort\": 5005,"));
        assert!(text.contains("\"queryParams\": [],"));
        assert!(text.contains("\"env\": {},"));
        assert!(text.contains("\"ratio\": 1.5"));
        assert!(text.contains("\"TOKEN\": \"a/b\\\\c \\\"q\\\"\""));
        assert!(!text.contains("5005.0"));
    }

    #[test]
    fn typed_accessors() {
        let f = RunFile::parse(FIXTURE).unwrap();
        let web = f.find(ID_WEB).unwrap();
        assert_eq!(web.kind(), "npm");
        assert_eq!(web.project_path(), "web");
        assert_eq!(web.workspace_folder(), "my-project");
        assert_eq!(web.env(), [("NODE_ENV".to_string(), "development".to_string()), ("API_URL".to_string(), "http://localhost:8080/api".to_string())]);
        assert_eq!(web.env_files(), [".env", ".env.local"]);
        assert_eq!(web.port(), Some(5173));
        assert_eq!(web.group(), Some("Frontend"));
        assert_eq!(web.program_args(), "--host");
        assert_eq!(web.opt_str("scriptName"), "dev");
        assert_eq!(web.opt_str("missing"), "");
        let api = f.find(ID_API).unwrap();
        assert_eq!(api.vm_args(), "-Xmx512m");
        assert_eq!(api.opt_bool("rebuildOnSave"), true);
        assert_eq!(api.opt_bool("missing"), false);
        assert_eq!(api.opt_u32("debugPort"), Some(5005));
        assert_eq!(api.opt_u32("missing"), None);
        assert_eq!(
            api.depends_on(),
            [
                DependencyEntry { reference: "rcm:00000000-0000-4000-8000-000000000004".into(), delay_seconds: 5 },
                DependencyEntry { reference: "rcm:00000000-0000-4000-8000-000000000003".into(), delay_seconds: 0 },
            ]
        );
    }

    #[test]
    fn delay_seconds_is_clamped() {
        let mut v = cc("a", "A", None);
        v["dependsOn"] = json!([{"ref": "x", "delaySeconds": 9999}, {"ref": "y", "delaySeconds": -3}, {"ref": ""}]);
        let c = RunConfig::from_value(v).unwrap();
        let d: Vec<u32> = c.depends_on().iter().map(|d| d.delay_seconds).collect();
        assert_eq!(d, [600, 0]);
    }

    #[test]
    fn validity_rules() {
        let ok = cc("a", "A", None);
        assert!(RunConfig::from_value(ok.clone()).is_ok());
        let mut v = ok.clone();
        v["type"] = json!("bogus");
        assert!(RunConfig::from_value(v).unwrap_err().contains("type"));
        let mut v = ok.clone();
        v["typeOptions"] = json!(3);
        assert!(RunConfig::from_value(v).unwrap_err().contains("typeOptions"));
        let mut v = ok.clone();
        v["env"] = json!({"A": 1});
        assert!(RunConfig::from_value(v).unwrap_err().contains("env"));
        let mut v = ok.clone();
        v["name"] = json!("");
        assert!(RunConfig::from_value(v).unwrap_err().contains("name"));
        assert!(RunConfig::from_value(json!(1)).is_err());
    }

    #[test]
    fn remove_deletes_by_id() {
        let mut f = file_with(vec![cc("a", "A", None), cc("b", "B", None)]);
        assert!(f.remove("a"));
        assert!(!f.remove("a"));
        assert_eq!(f.configs().0.len(), 1);
    }

    // ---- folderPath.test.ts ----

    #[test]
    fn folder_path_helpers() {
        assert_eq!(split_folder_path("Backend/API/Internal"), ["Backend", "API", "Internal"]);
        assert!(split_folder_path("").is_empty());
        assert_eq!(ancestor_paths("A/B/C"), ["A", "A/B", "A/B/C"]);
        assert_eq!(ancestor_paths("Solo"), ["Solo"]);
        assert!(ancestor_paths("").is_empty());
        assert!(is_strict_descendant("A/B", "A"));
        assert!(is_strict_descendant("A/B/C", "A"));
        assert!(!is_strict_descendant("A", "A"));
        assert!(!is_strict_descendant("A", "B"));
        assert!(!is_strict_descendant("Apple", "A"));
        assert!(!is_strict_descendant("A", ""));
    }

    #[test]
    fn is_valid_folder_path_cases() {
        assert!(is_valid_folder_path("A"));
        assert!(is_valid_folder_path("A/B"));
        for bad in ["", "   ", "/A", "A/", "A//B", "A/ /B"] {
            assert!(!is_valid_folder_path(bad), "{bad:?}");
        }
    }

    // ---- GroupService.test.ts ----

    #[test]
    fn groups_lists_sorted_unique_names() {
        let f = file_with(vec![
            cc("a", "A", Some("Backend")),
            cc("b", "B", Some("Frontend")),
            cc("c", "C", Some("Backend")),
            cc("d", "D", None),
        ]);
        assert_eq!(f.groups(), ["Backend", "Frontend"]);
    }

    #[test]
    fn groups_ignores_ungrouped_and_includes_ancestors_and_empty_folders() {
        assert!(file_with(vec![cc("a", "A", None)]).groups().is_empty());
        let mut f = file_with(vec![cc("a", "A", Some("X/Y"))]);
        f.add_group("Empty/Sub");
        assert_eq!(f.groups(), ["Empty", "Empty/Sub", "X", "X/Y"]);
    }

    #[test]
    fn set_group_sets_trims_and_registers_folders() {
        let mut f = file_with(vec![cc("a", "A", None)]);
        f.set_group("a", Some("  Backend/API  "));
        assert_eq!(group_of(&f, "a").as_deref(), Some("Backend/API"));
        let v: Value = serde_json::from_str(&f.to_text()).unwrap();
        assert_eq!(v["groups"], json!(["Backend", "Backend/API"]));
    }

    #[test]
    fn set_group_rejects_invalid_paths() {
        let mut f = file_with(vec![cc("a", "A", None)]);
        f.set_group("a", Some("   "));
        f.set_group("a", Some("A//B"));
        assert_eq!(group_of(&f, "a"), None);
    }

    #[test]
    fn set_group_none_clears_the_field() {
        let mut f = file_with(vec![cc("a", "A", Some("Backend"))]);
        f.set_group("a", None);
        assert_eq!(group_of(&f, "a"), None);
        assert!(f.find("a").unwrap().to_value().get("group").is_none());
    }

    #[test]
    fn rename_group_updates_members_and_descendants() {
        let mut f = file_with(vec![
            cc("a", "A", Some("Old")),
            cc("b", "B", Some("Old/Sub")),
            cc("c", "C", Some("Other")),
            cc("d", "D", Some("Older")),
        ]);
        f.add_group("Old/Empty");
        f.rename_group("Old", "New");
        assert_eq!(group_of(&f, "a").as_deref(), Some("New"));
        assert_eq!(group_of(&f, "b").as_deref(), Some("New/Sub"));
        assert_eq!(group_of(&f, "c").as_deref(), Some("Other"));
        assert_eq!(group_of(&f, "d").as_deref(), Some("Older"));
        assert_eq!(f.groups(), ["New", "New/Empty", "New/Sub", "Older", "Other"]);
    }

    #[test]
    fn rename_group_ignores_invalid_or_same_target() {
        let mut f = file_with(vec![cc("a", "A", Some("Old"))]);
        f.rename_group("Old", "  ");
        f.rename_group("Old", "A//B");
        f.rename_group("Old", "Old");
        assert_eq!(group_of(&f, "a").as_deref(), Some("Old"));
    }

    #[test]
    fn delete_group_clears_members_configs_survive() {
        let mut f = file_with(vec![
            cc("a", "A", Some("Backend")),
            cc("b", "B", Some("Backend/API")),
            cc("c", "C", Some("Other")),
        ]);
        f.add_group("Backend/Empty");
        f.delete_group("Backend");
        assert_eq!(f.configs().0.len(), 3);
        assert_eq!(group_of(&f, "a"), None);
        assert_eq!(group_of(&f, "b"), None);
        assert_eq!(group_of(&f, "c").as_deref(), Some("Other"));
        assert_eq!(f.groups(), ["Other"]);
    }

    #[test]
    fn group_edits_keep_unknown_keys_of_configs() {
        let mut f = RunFile::parse(FIXTURE).unwrap();
        f.rename_group("Backend", "Services");
        let c = f.find(ID_API).unwrap();
        assert_eq!(c.group(), Some("Services/API"));
        assert!(c.to_value().get("monitoring").is_some());
        assert_eq!(f.groups(), ["Empty Folder", "Frontend", "Services", "Services/API"]);
    }
    // ---- drag and drop ----

    fn order(f: &RunFile) -> Vec<(String, Option<String>)> {
        f.configs().0.iter().map(|c| (c.id().to_string(), c.group().map(str::to_string))).collect()
    }

    fn ids(v: &[(&str, Option<&str>)]) -> Vec<(String, Option<String>)> {
        v.iter().map(|(i, g)| (i.to_string(), g.map(str::to_string))).collect()
    }

    #[test]
    fn move_config_before_a_target_takes_its_folder() {
        let mut f = file_with(vec![cc("a", "A", None), cc("b", "B", Some("X")), cc("c", "C", Some("X"))]);
        assert!(f.move_config("a", Some("c"), Some("X")));
        assert_eq!(order(&f), ids(&[("b", Some("X")), ("a", Some("X")), ("c", Some("X"))]));
        assert_eq!(f.groups(), vec!["X".to_string()]);
        // Forward moves land right before the target too (the array shifts as VS Code adjusts for).
        assert!(f.move_config("b", Some("c"), Some("X")));
        assert_eq!(order(&f), ids(&[("a", Some("X")), ("b", Some("X")), ("c", Some("X"))]));
    }

    #[test]
    fn move_config_into_a_folder_or_the_top_level_goes_last() {
        let mut f = file_with(vec![cc("a", "A", Some("X")), cc("b", "B", None), cc("c", "C", None)]);
        assert!(f.move_config("a", None, None));
        assert_eq!(order(&f), ids(&[("b", None), ("c", None), ("a", None)]));
        assert!(!f.to_text().contains("\"group\""), "the key goes, not an empty value");
        assert!(f.move_config("b", None, Some("New/Sub")));
        assert_eq!(order(&f), ids(&[("c", None), ("a", None), ("b", Some("New/Sub"))]));
        assert_eq!(f.groups(), vec!["New".to_string(), "New/Sub".to_string()]);
    }

    #[test]
    fn move_config_refuses_nonsense() {
        let mut f = file_with(vec![cc("a", "A", None), cc("b", "B", None)]);
        let before = f.clone();
        assert!(!f.move_config("a", Some("a"), None));
        assert!(!f.move_config("zz", None, None));
        assert!(!f.move_config("a", None, Some("bad//path")));
        assert_eq!(f, before);
    }

    #[test]
    fn move_group_nests_and_unnests_with_members() {
        let mut f = file_with(vec![cc("a", "A", Some("API")), cc("b", "B", Some("API/v1")), cc("c", "C", Some("Backend"))]);
        f.move_group("API", "Backend").unwrap();
        assert_eq!(order(&f), ids(&[("a", Some("Backend/API")), ("b", Some("Backend/API/v1")), ("c", Some("Backend"))]));
        f.move_group("Backend/API/v1", "").unwrap();
        assert_eq!(order(&f), ids(&[("a", Some("Backend/API")), ("b", Some("v1")), ("c", Some("Backend"))]));
        f.move_group("v1", "").unwrap();
        assert_eq!(order(&f)[1], ("b".to_string(), Some("v1".to_string())), "already there: nothing changes");
    }

    #[test]
    fn move_group_refuses_cycles_and_collisions() {
        let mut f = file_with(vec![cc("a", "A", Some("A/B")), cc("b", "B", Some("C/B"))]);
        f.add_group("A/B/Deep");
        assert!(f.move_group("A", "A").is_err());
        assert!(f.move_group("A", "A/B/Deep").unwrap_err().contains("descendants"));
        assert!(f.move_group("C/B", "A").unwrap_err().contains("already exists"));
        assert_eq!(order(&f), ids(&[("a", Some("A/B")), ("b", Some("C/B"))]));
    }
}
