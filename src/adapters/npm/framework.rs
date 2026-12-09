//! Framework detection of an npm project and the dev-server port that follows from it.
//! Port of `src/adapters/npm/detectNpmFramework.ts` and `detectNpmPort` of `src/services/detectProjectPort.ts`.

use openidea_plugin::{FileKind, Project};
use regex::Regex;
use serde_json::{json, Value};

use super::package_json::rel;

/// What the detector reads from the project: file names present at the root (the `.storybook`
/// directory as `.storybook/`), dependency names, script names and the scripts map.
#[derive(Clone, Debug, Default)]
pub struct Signals {
    pub files: Vec<String>,
    pub dependencies: Vec<String>,
    pub scripts: Vec<String>,
    pub pkg_scripts: Vec<(String, String)>,
}

/// `NpmFrameworkInfo`: the context key `npmFramework` is its JSON form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NpmFrameworkInfo {
    pub name: Option<&'static str>,
    pub source: String,
    pub default_script: String,
    pub default_port: Option<u16>,
}

impl NpmFrameworkInfo {
    pub fn to_json(&self) -> Value {
        json!({
            "name": self.name,
            "source": self.source,
            "defaultScript": self.default_script,
            "defaultPort": self.default_port,
        })
    }
}

struct Spec {
    name: &'static str,
    files: &'static [&'static str],
    deps: &'static [&'static str],
    script_tokens: &'static [&'static str],
    preferred_scripts: &'static [&'static str],
    default_port: u16,
}

/// Detection priority is the order of this table: the first entry whose signals match wins.
/// Meta-frameworks come before generic Vite, which they transitively use.
const SPECS: &[Spec] = &[
    Spec { name: "nextjs", files: &["next.config.js", "next.config.mjs", "next.config.ts"], deps: &["next"], script_tokens: &[], preferred_scripts: &["dev"], default_port: 3000 },
    Spec { name: "nuxt", files: &["nuxt.config.js", "nuxt.config.ts"], deps: &["nuxt"], script_tokens: &[], preferred_scripts: &["dev"], default_port: 3000 },
    Spec { name: "sveltekit", files: &[], deps: &["@sveltejs/kit"], script_tokens: &[], preferred_scripts: &["dev"], default_port: 5173 },
    Spec { name: "astro", files: &["astro.config.js", "astro.config.mjs", "astro.config.ts"], deps: &["astro"], script_tokens: &[], preferred_scripts: &["dev"], default_port: 4321 },
    Spec { name: "remix", files: &["remix.config.js", "remix.config.ts"], deps: &["@remix-run/dev"], script_tokens: &[], preferred_scripts: &["dev"], default_port: 3000 },
    Spec { name: "gatsby", files: &["gatsby-config.js", "gatsby-config.ts"], deps: &["gatsby"], script_tokens: &[], preferred_scripts: &["develop"], default_port: 8000 },
    Spec { name: "angular", files: &["angular.json"], deps: &["@angular/core"], script_tokens: &[], preferred_scripts: &["start"], default_port: 4200 },
    Spec { name: "storybook", files: &[".storybook/"], deps: &["@storybook/cli"], script_tokens: &[], preferred_scripts: &["storybook"], default_port: 6006 },
    Spec { name: "svelte", files: &["svelte.config.js", "svelte.config.ts"], deps: &["svelte"], script_tokens: &[], preferred_scripts: &["dev"], default_port: 5173 },
    Spec { name: "vue", files: &["vue.config.js"], deps: &["@vue/cli-service"], script_tokens: &[], preferred_scripts: &["serve"], default_port: 8080 },
    Spec { name: "react", files: &[], deps: &["react-scripts"], script_tokens: &["react-scripts"], preferred_scripts: &["start"], default_port: 3000 },
    Spec { name: "vite", files: &["vite.config.js", "vite.config.ts", "vite.config.mjs"], deps: &["vite"], script_tokens: &[], preferred_scripts: &["dev"], default_port: 5173 },
];

/// Root files the detector looks for (`.storybook` is a directory).
const PROBED_FILES: &[&str] = &[
    "next.config.js", "next.config.mjs", "next.config.ts",
    "nuxt.config.js", "nuxt.config.ts",
    "astro.config.js", "astro.config.mjs", "astro.config.ts",
    "remix.config.js", "remix.config.ts",
    "gatsby-config.js", "gatsby-config.ts",
    "angular.json",
    "svelte.config.js", "svelte.config.ts",
    "vue.config.js",
    "vite.config.js", "vite.config.ts", "vite.config.mjs",
    ".storybook",
];

/// `detectNpmFrameworkFrom`: the first matching spec, its default script and port.
pub fn detect_npm_framework_from(signals: &Signals) -> NpmFrameworkInfo {
    for spec in SPECS {
        let file = spec.files.iter().find(|f| signals.files.iter().any(|s| s == *f));
        let dep = spec.deps.iter().find(|d| signals.dependencies.iter().any(|s| s == *d));
        let token = spec.script_tokens.iter().find(|t| {
            Regex::new(&format!(r"\b{}\b", regex::escape(t))).is_ok_and(|re| signals.pkg_scripts.iter().any(|(_, line)| re.is_match(line)))
        });
        let source = match (file, dep, token) {
            (Some(f), _, _) => f.to_string(),
            (None, Some(d), _) => format!("{d} in dependencies"),
            (None, None, Some(t)) => format!("{t} in scripts"),
            (None, None, None) => continue,
        };
        let default_script = spec
            .preferred_scripts
            .iter()
            .find(|p| signals.scripts.iter().any(|s| s == *p))
            .map(|p| p.to_string())
            .unwrap_or_else(|| signals.scripts.first().cloned().unwrap_or_default());
        return NpmFrameworkInfo { name: Some(spec.name), source, default_script, default_port: Some(spec.default_port) };
    }
    NpmFrameworkInfo { name: None, source: String::new(), default_script: signals.scripts.first().cloned().unwrap_or_default(), default_port: None }
}

/// `detectNpmFramework`: probes the root files, then hands off to [`detect_npm_framework_from`].
pub fn detect_npm_framework(
    project: &Project,
    folder: &str,
    scripts: &[String],
    pkg_scripts: &[(String, String)],
    dependencies: &[String],
) -> NpmFrameworkInfo {
    let mut files = Vec::new();
    for name in PROBED_FILES {
        let path = rel(folder, name);
        if *name == ".storybook" {
            // The Storybook signal is a directory; everything else is a file.
            if project.stat(&path).is_ok_and(|s| s.kind == FileKind::Directory) {
                files.push(".storybook/".to_string());
            }
        } else if project.exists(&path).unwrap_or(false) {
            files.push(name.to_string());
        }
    }
    detect_npm_framework_from(&Signals {
        files,
        dependencies: dependencies.to_vec(),
        scripts: scripts.to_vec(),
        pkg_scripts: pkg_scripts.to_vec(),
    })
}

/// `scanForPortInArgs`: `--port 4200`, `--port=4200`, `-p 4200`.
fn port_in_args(text: &str) -> Option<u32> {
    let re = Regex::new(r"(?:^|\s)(?:--port|-p)[= ](\d+)").ok()?;
    re.captures(text)?.get(1)?.as_str().parse().ok()
}

/// `readAngularServePort`: the only project's `serve.options.port` (or that of `defaultProject`).
fn angular_serve_port(project: &Project, folder: &str) -> Option<u32> {
    let json: Value = serde_json::from_str(&project.read_file(&rel(folder, "angular.json")).ok()?).ok()?;
    let projects = json.get("projects")?.as_object()?;
    let entry = match projects.len() {
        0 => return None,
        1 => projects.values().next()?,
        _ => projects.get(json.get("defaultProject")?.as_str()?)?,
    };
    let serve = entry.get("architect").and_then(|a| a.get("serve")).or_else(|| entry.get("targets").and_then(|t| t.get("serve")))?;
    serve.get("options")?.get("port")?.as_u64().filter(|p| *p > 0).and_then(|p| u32::try_from(p).ok())
}

/// `detectNpmPort`: `--port N` / `-p N` of the chosen script, else the port angular.json declares,
/// else the framework convention. `None` for plain Node scripts.
pub fn detect_npm_port(project: &Project, folder: &str, script: &str) -> Option<u32> {
    let pkg: Value = serde_json::from_str(&project.read_file(&rel(folder, "package.json")).ok()?).ok()?;
    let scripts = pkg.get("scripts").and_then(Value::as_object);
    let line = scripts.and_then(|s| s.get(script)).and_then(Value::as_str).unwrap_or("");
    if let Some(port) = port_in_args(line) {
        return Some(port);
    }
    let pkg_scripts: Vec<(String, String)> = scripts
        .map(|s| s.iter().filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string()))).collect())
        .unwrap_or_default();
    let script_keys: Vec<String> = scripts.map(|s| s.keys().cloned().collect()).unwrap_or_default();
    let mut dependencies: Vec<String> = Vec::new();
    for key in ["dependencies", "devDependencies"] {
        if let Some(d) = pkg.get(key).and_then(Value::as_object) {
            dependencies.extend(d.keys().cloned());
        }
    }
    let fw = detect_npm_framework(project, folder, &script_keys, &pkg_scripts, &dependencies);
    // A multi-project workspace declares each project's own port; the 4200 convention would be wrong.
    if fw.name == Some("angular") {
        if let Some(port) = angular_serve_port(project, folder) {
            return Some(port);
        }
    }
    fw.default_port.map(u32::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::mock::MockHost;

    fn sig(files: &[&str], deps: &[&str], scripts: &[&str]) -> Signals {
        Signals {
            files: files.iter().map(|s| s.to_string()).collect(),
            dependencies: deps.iter().map(|s| s.to_string()).collect(),
            scripts: scripts.iter().map(|s| s.to_string()).collect(),
            pkg_scripts: vec![],
        }
    }

    fn detect(files: &[&str], deps: &[&str], scripts: &[&str]) -> NpmFrameworkInfo {
        detect_npm_framework_from(&sig(files, deps, scripts))
    }

    // ---- ports of test/detectNpmFramework.test.ts ----

    #[test]
    fn nextjs_wins_on_next_config_even_with_vite() {
        let r = detect(&["next.config.ts", "vite.config.ts"], &["next", "vite"], &["dev", "build", "start"]);
        assert_eq!(r.name, Some("nextjs"));
        assert_eq!(r.default_script, "dev");
        assert_eq!(r.default_port, Some(3000));
        assert!(r.source.contains("next.config.ts"));
    }

    #[test]
    fn nuxt_via_nuxt_config() {
        let r = detect(&["nuxt.config.js"], &[], &["dev", "build"]);
        assert_eq!((r.name, r.default_port), (Some("nuxt"), Some(3000)));
    }

    #[test]
    fn sveltekit_via_dep_wins_over_vite() {
        let r = detect(&["vite.config.ts"], &["@sveltejs/kit", "vite"], &["dev"]);
        assert_eq!(r.name, Some("sveltekit"));
    }

    #[test]
    fn astro_via_config() {
        let r = detect(&["astro.config.mjs"], &[], &["dev", "build", "preview"]);
        assert_eq!((r.name, r.default_port), (Some("astro"), Some(4321)));
    }

    #[test]
    fn remix_via_config() {
        let r = detect(&["remix.config.js"], &[], &["dev"]);
        assert_eq!((r.name, r.default_port), (Some("remix"), Some(3000)));
    }

    #[test]
    fn gatsby_uses_develop() {
        let r = detect(&["gatsby-config.js"], &[], &["develop", "build", "serve"]);
        assert_eq!((r.name, r.default_script.as_str(), r.default_port), (Some("gatsby"), "develop", Some(8000)));
    }

    #[test]
    fn angular_uses_start() {
        let r = detect(&["angular.json"], &["@angular/core"], &["ng", "start", "build", "test"]);
        assert_eq!((r.name, r.default_script.as_str(), r.default_port), (Some("angular"), "start", Some(4200)));
    }

    #[test]
    fn storybook_via_directory() {
        let r = detect(&[".storybook/"], &[], &["storybook", "build-storybook"]);
        assert_eq!((r.name, r.default_script.as_str(), r.default_port), (Some("storybook"), "storybook", Some(6006)));
    }

    #[test]
    fn vue_cli_via_config() {
        let r = detect(&["vue.config.js"], &["@vue/cli-service"], &["serve", "build", "lint"]);
        assert_eq!((r.name, r.default_script.as_str(), r.default_port), (Some("vue"), "serve", Some(8080)));
    }

    #[test]
    fn cra_via_react_scripts_dep() {
        let r = detect(&[], &["react-scripts"], &["start", "build", "test"]);
        assert_eq!((r.name, r.default_script.as_str(), r.default_port), (Some("react"), "start", Some(3000)));
    }

    #[test]
    fn plain_vite_when_no_meta_framework() {
        let r = detect(&["vite.config.ts"], &["vite"], &["dev", "build", "preview"]);
        assert_eq!((r.name, r.default_script.as_str(), r.default_port), (Some("vite"), "dev", Some(5173)));
    }

    #[test]
    fn first_script_when_nothing_matches() {
        let r = detect(&[], &[], &["build", "test"]);
        assert_eq!((r.name, r.default_script.as_str(), r.default_port), (None, "build", None));
        assert_eq!(r.source, "");
    }

    #[test]
    fn convention_script_missing_falls_back_to_first() {
        let r = detect(&["angular.json"], &[], &["ng", "build"]);
        assert_eq!((r.name, r.default_script.as_str()), (Some("angular"), "ng"));
    }

    #[test]
    fn no_scripts_means_empty_default_script() {
        assert_eq!(detect(&["angular.json"], &[], &[]).default_script, "");
    }

    // ---- extras ----

    #[test]
    fn source_names_why_it_matched() {
        assert_eq!(detect(&[], &["next"], &["dev"]).source, "next in dependencies");
        let s = Signals { pkg_scripts: vec![("start".into(), "react-scripts start".into())], scripts: vec!["start".into()], ..Default::default() };
        let r = detect_npm_framework_from(&s);
        assert_eq!((r.name, r.source.as_str()), (Some("react"), "react-scripts in scripts"));
        let s = Signals { pkg_scripts: vec![("start".into(), "preact-scripts start".into())], ..Default::default() };
        assert_eq!(detect_npm_framework_from(&s).name, None, "whole-word match only");
    }

    #[test]
    fn json_shape_is_the_context_contract() {
        let r = detect(&["angular.json"], &[], &["start"]);
        assert_eq!(r.to_json(), json!({"name": "angular", "source": "angular.json", "defaultScript": "start", "defaultPort": 4200}));
        let none = detect(&[], &[], &[]);
        assert_eq!(none.to_json(), json!({"name": null, "source": "", "defaultScript": "", "defaultPort": null}));
    }

    fn project(host: &MockHost) -> Project {
        host.invocation().project().unwrap()
    }

    #[test]
    fn probes_root_files_and_the_storybook_directory() {
        let host = MockHost::install();
        host.add_file("web/next.config.mjs", "");
        host.add_file("web/vite.config.ts", "");
        host.add_dir("web/.storybook");
        let fw = detect_npm_framework(&project(&host), "web", &["dev".to_string()], &[], &[]);
        assert_eq!((fw.name, fw.source.as_str()), (Some("nextjs"), "next.config.mjs"));

        let host = MockHost::install();
        host.add_dir("sb/.storybook");
        let fw = detect_npm_framework(&project(&host), "sb", &["storybook".to_string()], &[], &[]);
        assert_eq!((fw.name, fw.source.as_str()), (Some("storybook"), ".storybook/"));

        // A *file* called .storybook is not the Storybook signal.
        let host = MockHost::install();
        host.add_file("f/.storybook", "");
        assert_eq!(detect_npm_framework(&project(&host), "f", &[], &[], &[]).name, None);
    }

    fn port_of(files: &[(&str, &str)], script: &str) -> Option<u32> {
        let host = MockHost::install();
        for (p, t) in files {
            host.add_file(p, t);
        }
        detect_npm_port(&project(&host), "app", script)
    }

    #[test]
    fn port_flag_in_the_chosen_script_wins() {
        let pkg = r#"{"scripts":{"dev":"vite --port 4000","a":"serve -p 9000","b":"x --port=7000","c":"x -pp 1"},"devDependencies":{"vite":"5"}}"#;
        assert_eq!(port_of(&[("app/package.json", pkg)], "dev"), Some(4000));
        assert_eq!(port_of(&[("app/package.json", pkg)], "a"), Some(9000));
        assert_eq!(port_of(&[("app/package.json", pkg)], "b"), Some(7000));
        // `-pp 1` is not a port flag; the vite convention applies.
        assert_eq!(port_of(&[("app/package.json", pkg)], "c"), Some(5173));
    }

    #[test]
    fn port_falls_back_to_the_framework_convention() {
        let pkg = r#"{"scripts":{"start":"react-scripts start"}}"#;
        assert_eq!(port_of(&[("app/package.json", pkg)], "start"), Some(3000));
        assert_eq!(port_of(&[("app/package.json", r#"{"scripts":{"start":"node server.js"}}"#)], "start"), None);
        assert_eq!(port_of(&[], "start"), None);
        assert_eq!(port_of(&[("app/package.json", "not json")], "start"), None);
    }

    #[test]
    fn angular_json_declares_the_real_port() {
        let pkg = r#"{"scripts":{"start":"ng serve"},"dependencies":{"@angular/core":"17"}}"#;
        let one = r#"{"projects":{"web":{"architect":{"serve":{"options":{"port":4300}}}}}}"#;
        assert_eq!(port_of(&[("app/package.json", pkg), ("app/angular.json", one)], "start"), Some(4300));
        let targets = r#"{"projects":{"web":{"targets":{"serve":{"options":{"port":4400}}}}}}"#;
        assert_eq!(port_of(&[("app/package.json", pkg), ("app/angular.json", targets)], "start"), Some(4400));
        let default = r#"{"defaultProject":"admin","projects":{"web":{"architect":{"serve":{"options":{"port":4300}}}},"admin":{"architect":{"serve":{"options":{"port":4500}}}}}}"#;
        assert_eq!(port_of(&[("app/package.json", pkg), ("app/angular.json", default)], "start"), Some(4500));
        // Several projects and no default: do not guess, use the convention.
        let ambiguous = r#"{"projects":{"web":{"architect":{"serve":{"options":{"port":4300}}}},"admin":{}}}"#;
        assert_eq!(port_of(&[("app/package.json", pkg), ("app/angular.json", ambiguous)], "start"), Some(4200));
        // No serve port: the convention.
        assert_eq!(port_of(&[("app/package.json", pkg), ("app/angular.json", r#"{"projects":{"web":{}}}"#)], "start"), Some(4200));
    }
}
