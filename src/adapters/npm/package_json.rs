//! `package.json` of an npm project: scripts, dependencies, package manager, default script.
//! Port of `src/adapters/npm/detectPackageJson.ts`.

use openidea_plugin::Project;
use serde_json::Value;

use super::framework::detect_npm_framework;

pub struct PackageJsonInfo {
    pub scripts: Vec<String>,
    pub package_manager: &'static str,
    pub default_script: String,
    /// script name -> command line, in file order.
    pub pkg_scripts: Vec<(String, String)>,
    /// `dependencies` and `devDependencies` names, without duplicates.
    pub dependencies: Vec<String>,
}

/// `file` inside the project folder `folder` (root-relative, `/`-separated; `""` is the root).
pub(super) fn rel(folder: &str, file: &str) -> String {
    let base = folder.replace('\\', "/");
    let base = base.trim_matches('/');
    if base.is_empty() { file.to_string() } else { format!("{base}/{file}") }
}

/// `None` when package.json is missing or not JSON.
pub fn read_package_json_info(project: &Project, folder: &str) -> Option<PackageJsonInfo> {
    let parsed: Value = serde_json::from_str(&project.read_file(&rel(folder, "package.json")).ok()?).ok()?;
    let pkg_scripts: Vec<(String, String)> = parsed
        .get("scripts")
        .and_then(Value::as_object)
        .map(|s| s.iter().filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string()))).collect())
        .unwrap_or_default();
    let scripts: Vec<String> = pkg_scripts.iter().map(|(k, _)| k.clone()).collect();

    let mut dependencies: Vec<String> = Vec::new();
    for key in ["dependencies", "devDependencies"] {
        for name in parsed.get(key).and_then(Value::as_object).into_iter().flat_map(|d| d.keys()) {
            if !dependencies.contains(name) {
                dependencies.push(name.clone());
            }
        }
    }

    // A detected framework knows its own convention script; otherwise the historic preference.
    let fw = detect_npm_framework(project, folder, &scripts, &pkg_scripts, &dependencies);
    let default_script = if fw.name.is_some() && !fw.default_script.is_empty() {
        fw.default_script
    } else if scripts.iter().any(|s| s == "start") {
        "start".to_string()
    } else if scripts.iter().any(|s| s == "dev") {
        "dev".to_string()
    } else {
        scripts.first().cloned().unwrap_or_default()
    };

    let has = |file: &str| project.exists(&rel(folder, file)).unwrap_or(false);
    let package_manager = if has("pnpm-lock.yaml") {
        "pnpm"
    } else if has("yarn.lock") {
        "yarn"
    } else {
        "npm"
    };
    Some(PackageJsonInfo { scripts, package_manager, default_script, pkg_scripts, dependencies })
}

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::mock::MockHost;

    fn info(host: &MockHost) -> Option<PackageJsonInfo> {
        read_package_json_info(&host.invocation().project().unwrap(), "proj")
    }

    // ---- ports of test/NpmAdapter.detect.test.ts (detect part) ----

    #[test]
    fn missing_or_malformed_package_json_is_none() {
        let host = MockHost::install();
        assert!(info(&host).is_none());
        host.add_file("proj/package.json", "not json {");
        assert!(info(&host).is_none());
    }

    #[test]
    fn scripts_in_file_order_and_start_preferred() {
        let host = MockHost::install();
        host.add_file("proj/package.json", r#"{"scripts":{"build":"tsc","start":"node server.js","dev":"node --inspect server.js"}}"#);
        let i = info(&host).unwrap();
        assert_eq!(i.scripts, ["build", "start", "dev"]);
        assert_eq!(i.default_script, "start");
        assert_eq!(i.pkg_scripts[1], ("start".to_string(), "node server.js".to_string()));
    }

    #[test]
    fn dev_preferred_when_no_start() {
        let host = MockHost::install();
        host.add_file("proj/package.json", r#"{"scripts":{"build":"tsc","dev":"ng serve"}}"#);
        assert_eq!(info(&host).unwrap().default_script, "dev");
    }

    #[test]
    fn first_script_when_no_start_or_dev() {
        let host = MockHost::install();
        host.add_file("proj/package.json", r#"{"scripts":{"build":"tsc","lint":"eslint ."}}"#);
        assert_eq!(info(&host).unwrap().default_script, "build");
    }

    #[test]
    fn package_manager_from_lockfile() {
        for (lock, pm) in [("yarn.lock", "yarn"), ("pnpm-lock.yaml", "pnpm")] {
            let host = MockHost::install();
            host.add_file("proj/package.json", r#"{"scripts":{"start":"x"}}"#);
            host.add_file(&format!("proj/{lock}"), "");
            assert_eq!(info(&host).unwrap().package_manager, pm);
        }
        let host = MockHost::install();
        host.add_file("proj/package.json", r#"{"scripts":{"start":"x"}}"#);
        assert_eq!(info(&host).unwrap().package_manager, "npm");
        // pnpm wins over yarn when both exist.
        host.add_file("proj/yarn.lock", "");
        host.add_file("proj/pnpm-lock.yaml", "");
        assert_eq!(info(&host).unwrap().package_manager, "pnpm");
    }

    #[test]
    fn no_scripts_object_means_empty() {
        let host = MockHost::install();
        host.add_file("proj/package.json", r#"{"name":"x"}"#);
        let i = info(&host).unwrap();
        assert!(i.scripts.is_empty());
        assert_eq!(i.default_script, "");
    }

    // ---- extras ----

    #[test]
    fn non_string_scripts_dropped_and_deps_united() {
        let host = MockHost::install();
        host.add_file(
            "proj/package.json",
            r#"{"scripts":{"a":"x","b":1,"c":null},"dependencies":{"react":"1","vite":"1"},"devDependencies":{"vite":"2","jest":"1"}}"#,
        );
        let i = info(&host).unwrap();
        assert_eq!(i.scripts, ["a"]);
        assert_eq!(i.dependencies, ["react", "vite", "jest"]);
    }

    #[test]
    fn framework_default_script_beats_start_dev_preference() {
        let host = MockHost::install();
        host.add_file("proj/package.json", r#"{"scripts":{"start":"gatsby develop","develop":"gatsby develop"},"dependencies":{"gatsby":"5"}}"#);
        assert_eq!(info(&host).unwrap().default_script, "develop");
    }

    #[test]
    fn rel_joins_with_forward_slashes() {
        assert_eq!(rel("", "a.json"), "a.json");
        assert_eq!(rel("web", "a.json"), "web/a.json");
        assert_eq!(rel("web\\x/", "a.json"), "web/x/a.json");
    }
}
