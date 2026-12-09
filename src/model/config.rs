//! A single run configuration: a `serde_json` object with typed read accessors.

use serde_json::{Map, Value};

use super::KNOWN_TYPES;

/// One entry of `dependsOn` (`{ "ref": ..., "delaySeconds": ... }`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyEntry {
    pub reference: String,
    /// Clamped to `0..=600`.
    pub delay_seconds: u32,
}

/// A `configurations` entry that failed validation; it is kept in the file untouched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidConfig {
    pub index: usize,
    pub id: Option<String>,
    pub name: Option<String>,
    pub reason: String,
}

/// A validated configuration. Wraps the raw object so unknown keys survive.
#[derive(Debug, Clone, PartialEq)]
pub struct RunConfig {
    map: Map<String, Value>,
}

fn non_empty_string<'a>(map: &'a Map<String, Value>, key: &str) -> Result<&'a str, String> {
    match map.get(key) {
        Some(Value::String(s)) if !s.is_empty() => Ok(s),
        Some(Value::String(_)) => Err(format!("{key} must not be empty")),
        Some(_) => Err(format!("{key} must be a string")),
        None => Err(format!("{key} is required")),
    }
}

impl RunConfig {
    /// Validates only what the port needs; everything else is accepted and preserved.
    pub fn from_value(value: Value) -> Result<RunConfig, String> {
        let Value::Object(map) = value else {
            return Err("configuration must be an object".to_string());
        };
        non_empty_string(&map, "id")?;
        non_empty_string(&map, "name")?;
        let kind = non_empty_string(&map, "type")?;
        if !KNOWN_TYPES.contains(&kind) {
            return Err(format!("unknown type \"{kind}\""));
        }
        if !matches!(map.get("typeOptions"), Some(Value::Object(_))) {
            return Err("typeOptions must be an object".to_string());
        }
        match map.get("env") {
            None => {}
            Some(Value::Object(env)) if env.values().all(Value::is_string) => {}
            _ => return Err("env must be an object of strings".to_string()),
        }
        Ok(RunConfig { map })
    }

    pub fn to_value(&self) -> Value {
        Value::Object(self.map.clone())
    }

    pub(crate) fn map(&self) -> &Map<String, Value> {
        &self.map
    }

    /// Top-level string field, `""` when absent or not a string.
    fn top_str(&self, key: &str) -> &str {
        self.map.get(key).and_then(Value::as_str).unwrap_or("")
    }

    pub fn id(&self) -> &str {
        self.top_str("id")
    }

    pub fn name(&self) -> &str {
        self.top_str("name")
    }

    pub fn kind(&self) -> &str {
        self.top_str("type")
    }

    pub fn project_path(&self) -> &str {
        self.top_str("projectPath")
    }

    pub fn workspace_folder(&self) -> &str {
        self.top_str("workspaceFolder")
    }

    pub fn program_args(&self) -> &str {
        self.top_str("programArgs")
    }

    pub fn vm_args(&self) -> &str {
        self.top_str("vmArgs")
    }

    /// Environment variables in file order.
    pub fn env(&self) -> Vec<(String, String)> {
        match self.map.get("env") {
            Some(Value::Object(env)) => env
                .iter()
                .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string())))
                .collect(),
            _ => Vec::new(),
        }
    }

    pub fn env_files(&self) -> Vec<String> {
        match self.map.get("envFiles") {
            Some(Value::Array(items)) => items.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
            _ => Vec::new(),
        }
    }

    pub fn port(&self) -> Option<u16> {
        self.map.get("port").and_then(Value::as_u64).and_then(|p| u16::try_from(p).ok())
    }

    /// The folder path, `None` when absent or empty.
    pub fn group(&self) -> Option<&str> {
        self.map.get("group").and_then(Value::as_str).filter(|g| !g.is_empty())
    }

    pub fn depends_on(&self) -> Vec<DependencyEntry> {
        let Some(Value::Array(items)) = self.map.get("dependsOn") else {
            return Vec::new();
        };
        items
            .iter()
            .filter_map(|item| {
                let reference = item.get("ref")?.as_str().filter(|r| !r.is_empty())?;
                let delay = item.get("delaySeconds").and_then(Value::as_f64).unwrap_or(0.0);
                Some(DependencyEntry { reference: reference.to_string(), delay_seconds: delay.clamp(0.0, 600.0) as u32 })
            })
            .collect()
    }

    fn type_options(&self) -> Option<&Map<String, Value>> {
        self.map.get("typeOptions").and_then(Value::as_object)
    }

    /// A `typeOptions` value, `None` when absent.
    pub fn opt(&self, key: &str) -> Option<&Value> {
        self.type_options().and_then(|o| o.get(key))
    }

    /// `typeOptions` string, `""` when absent or not a string.
    pub fn opt_str(&self, key: &str) -> &str {
        self.opt(key).and_then(Value::as_str).unwrap_or("")
    }

    /// `typeOptions` boolean, `false` when absent or not a boolean.
    pub fn opt_bool(&self, key: &str) -> bool {
        self.opt(key).and_then(Value::as_bool).unwrap_or(false)
    }

    /// `typeOptions` unsigned integer, `None` when absent or not representable.
    pub fn opt_u32(&self, key: &str) -> Option<u32> {
        self.opt(key).and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok())
    }
}
