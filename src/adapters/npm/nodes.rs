//! Node installs: the IDE's Node SDKs first, then nvm / nvm-windows and the other places the
//! VS Code extension looks (`detectNodes.ts`, `detectNvm.ts`, `probeNodesStreaming.ts`).
//! Everything outside the project goes through the typed `probe::*` helpers.

use std::collections::HashSet;

use openidea_plugin::{host, Project};
use regex::Regex;
use serde_json::{json, Value};

use crate::probe;
use crate::util::platform::{self, Platform};

/// `NodeInfo`: an install directory (it holds `bin/node` on Unix, `node.exe` on Windows).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeInfo {
    pub path: String,
    pub version: Option<String>,
}

impl NodeInfo {
    pub fn to_json(&self) -> Value {
        match &self.version {
            Some(v) => json!({"path": self.path, "version": v}),
            None => json!({"path": self.path}),
        }
    }
}

/// `NvmInstall` of `detectNvm.ts`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NvmInstall {
    pub available: bool,
    pub nvm_dir: Option<String>,
    pub nvm_sh_path: Option<String>,
}

/// `v20.10.0` (surrounding text allowed) -> `20.10.0`.
pub fn parse_node_version(text: &str) -> Option<String> {
    let re = Regex::new(r"v?(\d+\.\d+\.\d+(?:[-+][\w.-]+)?)").ok()?;
    Some(re.captures(text)?.get(1)?.as_str().to_string())
}

/// The last component of a path with either separator.
fn base_name(path: &str) -> &str {
    path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or("")
}

/// The directory of `path` (without its last component); `None` when there is none.
fn parent(path: &str) -> Option<&str> {
    let trimmed = path.trim_end_matches(['/', '\\']);
    let i = trimmed.rfind(['/', '\\'])?;
    Some(if i == 0 { &trimmed[..1] } else { &trimmed[..i] })
}

/// The install directory a node binary belongs to (`<home>/bin/node`, or `node.exe` at the root on Windows).
pub fn node_home_from_bin(node_bin: &str, p: Platform) -> Option<String> {
    let dir = parent(node_bin)?;
    if p.is_windows() {
        return Some(dir.to_string());
    }
    if base_name(dir).eq_ignore_ascii_case("bin") { parent(dir).map(String::from) } else { None }
}

fn var<'a>(env: &'a [(String, String)], name: &str, p: Platform) -> Option<&'a str> {
    env.iter()
        .find(|(k, _)| if p.is_windows() { k.eq_ignore_ascii_case(name) } else { k == name })
        .map(|(_, v)| v.as_str())
        .filter(|v| !v.is_empty())
}

/// `detectNvm`: `$NVM_DIR/nvm.sh`, then `~/.nvm/nvm.sh`; never available on Windows
/// (nvm-windows is a different tool, see [`nvm_windows_root`]).
pub fn detect_nvm(project: &Project, env: &[(String, String)]) -> NvmInstall {
    let none = NvmInstall { available: false, nvm_dir: None, nvm_sh_path: None };
    let p = platform::current();
    if p.is_windows() {
        return none;
    }
    let mut candidates: Vec<String> = var(env, "NVM_DIR", p).map(String::from).into_iter().collect();
    if let Some(home) = probe::home_in(env, p) {
        candidates.push(p.join(&home, ".nvm"));
    }
    for dir in candidates {
        if probe::list_dir(project, &dir).iter().any(|n| n == "nvm.sh") {
            let sh = p.join(&dir, "nvm.sh");
            return NvmInstall { available: true, nvm_dir: Some(dir), nvm_sh_path: Some(sh) };
        }
    }
    none
}

/// The directory nvm-windows keeps its versions in: `root:` of `%NVM_HOME%\settings.txt`, else `%NVM_HOME%`.
pub fn nvm_windows_root(project: &Project, env: &[(String, String)]) -> Option<String> {
    let p = platform::current();
    let nvm_home = var(env, "NVM_HOME", p)?;
    let from_settings = probe::read_text(project, &p.join(nvm_home, "settings.txt")).and_then(|t| {
        t.lines().find_map(|l| l.trim().strip_prefix("root:").map(|r| r.trim().to_string())).filter(|r| !r.is_empty())
    });
    Some(from_settings.unwrap_or_else(|| nvm_home.to_string()))
}

fn node_bin(home: &str, p: Platform) -> String {
    if p.is_windows() { p.join(home, "node.exe") } else { p.join(home, "bin/node") }
}

/// Does `home` contain a node binary (`bin/node`, `node.exe` on Windows)?
fn has_node(project: &Project, home: &str, p: Platform) -> bool {
    if p.is_windows() {
        probe::list_dir(project, home).iter().any(|n| n.eq_ignore_ascii_case("node.exe"))
    } else {
        probe::list_dir(project, &p.join(home, "bin")).iter().any(|n| n == "node")
    }
}

/// Child directories of `dir` (names only are known: non-directories fail the node binary check later).
fn children(project: &Project, dir: &str, p: Platform) -> Vec<String> {
    probe::list_dir(project, dir).into_iter().map(|n| p.join(dir, &n)).collect()
}

fn sdk_nodes(project: &Project, p: Platform) -> Vec<NodeInfo> {
    let mut sdks = probe::sdks(project, "node");
    sdks.sort_by_key(|s| !s.active);
    sdks.into_iter()
        .filter_map(|s| {
            let at = s.home.clone().filter(|h| !h.is_empty()).unwrap_or_else(|| s.path.clone());
            // The IDE may name the binary instead of the install.
            let path = if matches!(base_name(&at).to_ascii_lowercase().as_str(), "node" | "node.exe") {
                node_home_from_bin(&at, p)?
            } else {
                at.trim_end_matches(['/', '\\']).to_string()
            };
            let version = s.version.as_deref().and_then(parse_node_version);
            (!path.is_empty()).then_some(NodeInfo { path, version })
        })
        .collect()
}

/// Where `node` on the shell's PATH really lives (symlinks resolved on Unix, as `realpath` did).
fn which_node_home(project: &Project, p: Platform) -> Option<String> {
    let bin = probe::which(project, "node")?;
    let real = if p.is_windows() {
        bin
    } else {
        probe::run(project, "readlink", &["-f", &bin])
            .ok()
            .filter(|o| o.status == Some(0))
            .and_then(|o| o.stdout.lines().next().map(|l| l.trim().to_string()))
            .filter(|l| !l.is_empty())
            .unwrap_or(bin)
    };
    node_home_from_bin(&real, p)
}

/// Install directory candidates of this machine, best first, not yet checked for a node binary.
fn candidates(project: &Project, env: &[(String, String)], p: Platform) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(h) = var(env, "NODE_HOME", p) {
        out.push(h.to_string());
    }
    if !p.is_windows() {
        if let Some(nvm) = var(env, "NVM_DIR", p) {
            out.extend(children(project, &p.join(nvm, "versions/node"), p));
        }
    }
    out.extend(which_node_home(project, p));
    let home = probe::home_in(env, p);
    if p.is_windows() {
        // nvm-windows: <root>\v20.10.0\node.exe
        if let Some(root) = nvm_windows_root(project, env) {
            out.extend(
                probe::list_dir(project, &root)
                    .into_iter()
                    .filter(|n| n.strip_prefix(['v', 'V']).is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit())))
                    .map(|n| p.join(&root, &n)),
            );
        }
        out.push("C:\\Program Files\\nodejs".into());
        out.push("C:\\Program Files (x86)\\nodejs".into());
        return out;
    }
    if let Some(home) = home {
        let nvm = detect_nvm(project, env);
        if let Some(dir) = nvm.nvm_dir {
            out.extend(children(project, &p.join(&dir, "versions/node"), p));
        }
        out.extend(children(project, &p.join(&home, ".nvm/versions/node"), p));
        out.extend(children(project, &p.join(&home, ".volta/tools/image/node"), p));
        out.extend(children(project, &p.join(&home, ".asdf/installs/nodejs"), p));
        for v in children(project, &p.join(&home, ".fnm/node-versions"), p) {
            out.push(p.join(&v, "installation"));
        }
        out.extend(children(project, &p.join(&home, ".n/versions/node"), p));
        out.extend(children(project, &p.join(&home, "n/versions/node"), p));
    }
    for root in ["/opt", "/opt/homebrew/opt", "/usr/local/opt"] {
        out.extend(children(project, root, p).into_iter().filter(|c| base_name(c).to_ascii_lowercase().starts_with("node")));
    }
    out
}

/// Every Node install found, best first. SDK entries carry the IDE's version.
pub fn detect_nodes(project: &Project) -> Vec<NodeInfo> {
    let p = platform::current();
    let key = |path: &str| {
        let k = path.trim_end_matches(['/', '\\']);
        if p.is_windows() { k.to_ascii_lowercase().replace('/', "\\") } else { k.to_string() }
    };
    let mut out: Vec<NodeInfo> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for n in sdk_nodes(project, p) {
        if seen.insert(key(&n.path)) {
            out.push(n);
        }
    }
    let env = probe::env(project);
    for path in candidates(project, &env, p) {
        if path.is_empty() || !seen.insert(key(&path)) {
            continue;
        }
        if has_node(project, &path, p) {
            out.push(NodeInfo { path, version: None });
        }
    }
    out
}

/// Fills in `version` by running `node --version` for the entries without one.
pub fn probe_versions(project: &Project, nodes: &[NodeInfo]) -> Vec<NodeInfo> {
    let p = platform::current();
    let task = host::begin_task("Detecting Node versions", false);
    let total = nodes.len() as u32;
    nodes
        .iter()
        .enumerate()
        .map(|(i, n)| {
            task.report(i as u32, Some(total), Some(&n.path));
            let version = n
                .version
                .clone()
                .or_else(|| probe::tool_version(project, &node_bin(&n.path, p), "--version").and_then(|l| parse_node_version(&l)));
            NodeInfo { path: n.path.clone(), version }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::platform;
    use openidea_plugin::mock::MockHost;
    use openidea_plugin::{Error, ProcessOutput, SdkInfo};
    use std::collections::HashMap;
    use std::rc::Rc;

    /// A machine as the probes see it.
    #[derive(Default)]
    struct Machine {
        dirs: HashMap<String, Vec<String>>,
        files: HashMap<String, String>,
        env: String,
        which: Option<String>,
        readlink: HashMap<String, String>,
        versions: HashMap<String, String>,
    }

    fn quoted(s: &str) -> Option<&str> {
        let s = s.trim_start_matches('&').trim();
        let s = s.strip_prefix('\'')?;
        Some(&s[..s.find('\'')?])
    }

    fn install(host: &MockHost, p: Platform, m: Machine) {
        platform::set_for_test(p);
        let m = Rc::new(m);
        let out = |s: String| Ok(ProcessOutput { status: Some(0), stdout: s, stderr: String::new() });
        let fail = || Ok::<_, Error>(ProcessOutput { status: Some(1), stdout: String::new(), stderr: String::new() });
        let name = if p.is_windows() { "powershell" } else { "sh" };
        host.on_process(name, move |args, _| {
            let script = args.last().unwrap().as_str();
            if script == "env" || script.starts_with("Get-ChildItem env:") {
                return out(m.env.clone());
            }
            if let Some(rest) = script.strip_prefix("ls -1A -- ").or_else(|| script.strip_prefix("Get-ChildItem -Force -Name -LiteralPath ")) {
                return match m.dirs.get(quoted(rest).unwrap()) {
                    Some(v) => out(v.join("\n") + "\n"),
                    None => fail(),
                };
            }
            if script.starts_with("command -v ") || script.starts_with("(Get-Command ") {
                return match &m.which {
                    Some(w) => out(format!("{w}\n")),
                    None => fail(),
                };
            }
            if let Some(rest) = script.strip_prefix("cat -- ").or_else(|| script.strip_prefix("Get-Content -Raw -LiteralPath ")) {
                return match m.files.get(quoted(rest).unwrap()) {
                    Some(t) => out(t.clone()),
                    None => fail(),
                };
            }
            if script.starts_with("'readlink' '-f' ") {
                let arg = script.rsplit_once(" '").map(|(_, a)| a.trim_end_matches('\'')).unwrap();
                return out(format!("{}\n", m.readlink.get(arg).cloned().unwrap_or_else(|| arg.to_string())));
            }
            if script.ends_with("'--version'") {
                return match m.versions.get(quoted(script).unwrap()) {
                    Some(v) => out(format!("{v}\n")),
                    None => fail(),
                };
            }
            panic!("unexpected probe: {script}");
        });
    }

    fn dir(m: &mut Machine, path: &str, entries: &[&str]) {
        m.dirs.insert(path.to_string(), entries.iter().map(|s| s.to_string()).collect());
    }

    fn sdk(path: &str, version: Option<&str>, active: bool) -> SdkInfo {
        SdkInfo { kind: "node".into(), name: "node".into(), path: path.into(), version: version.map(String::from), source: "idea".into(), home: None, active }
    }

    fn project(host: &MockHost) -> Project {
        host.invocation().project().unwrap()
    }

    fn paths(v: &[NodeInfo]) -> Vec<&str> {
        v.iter().map(|n| n.path.as_str()).collect()
    }

    // ---- ports of test/detectNodes.test.ts (version parser) and test/detectNvm.test.ts ----

    #[test]
    fn parses_node_versions() {
        assert_eq!(parse_node_version("v20.10.0\n").as_deref(), Some("20.10.0"));
        assert_eq!(parse_node_version("").as_deref(), None);
        assert_eq!(parse_node_version("hello world").as_deref(), None);
        assert_eq!(parse_node_version("  v18.19.1  ").as_deref(), Some("18.19.1"));
        assert_eq!(parse_node_version("v21.0.0-nightly2023").as_deref(), Some("21.0.0-nightly2023"));
    }

    #[test]
    fn nvm_is_unavailable_on_windows_without_probing() {
        let host = MockHost::install().with_capabilities(&["process:powershell"]);
        install(&host, Platform::Windows, Machine::default());
        let env = [("NVM_DIR".to_string(), "C:\\nvm".to_string())];
        assert_eq!(detect_nvm(&project(&host), &env), NvmInstall { available: false, nvm_dir: None, nvm_sh_path: None });
        assert!(host.process_runs().is_empty());
    }

    #[test]
    fn nvm_uses_nvm_dir_when_nvm_sh_exists() {
        let host = MockHost::install().with_capabilities(&["process:sh"]);
        let mut m = Machine::default();
        dir(&mut m, "/custom/nvm", &["nvm.sh", "versions"]);
        install(&host, Platform::Linux, m);
        let env = [("NVM_DIR".to_string(), "/custom/nvm".to_string()), ("HOME".to_string(), "/home/u".to_string())];
        assert_eq!(
            detect_nvm(&project(&host), &env),
            NvmInstall { available: true, nvm_dir: Some("/custom/nvm".into()), nvm_sh_path: Some("/custom/nvm/nvm.sh".into()) }
        );
    }

    #[test]
    fn nvm_falls_back_to_home_nvm() {
        let host = MockHost::install().with_capabilities(&["process:sh"]);
        let mut m = Machine::default();
        dir(&mut m, "/home/u/.nvm", &["nvm.sh"]);
        install(&host, Platform::Mac, m);
        let env = [("HOME".to_string(), "/home/u".to_string())];
        assert_eq!(
            detect_nvm(&project(&host), &env),
            NvmInstall { available: true, nvm_dir: Some("/home/u/.nvm".into()), nvm_sh_path: Some("/home/u/.nvm/nvm.sh".into()) }
        );
    }

    #[test]
    fn nvm_unavailable_when_nvm_sh_is_absent_everywhere() {
        let host = MockHost::install().with_capabilities(&["process:sh"]);
        let mut m = Machine::default();
        dir(&mut m, "/custom/nvm", &["versions"]);
        install(&host, Platform::Linux, m);
        let env = [("NVM_DIR".to_string(), "/custom/nvm".to_string()), ("HOME".to_string(), "/home/u".to_string())];
        assert_eq!(detect_nvm(&project(&host), &env), NvmInstall { available: false, nvm_dir: None, nvm_sh_path: None });
    }

    // ---- home from a binary ----

    #[test]
    fn home_from_bin_per_platform() {
        assert_eq!(node_home_from_bin("/opt/node/bin/node", Platform::Linux).as_deref(), Some("/opt/node"));
        assert_eq!(node_home_from_bin("/usr/local/bin/node", Platform::Mac).as_deref(), Some("/usr/local"));
        assert_eq!(node_home_from_bin("/opt/node/node", Platform::Linux), None);
        assert_eq!(node_home_from_bin("C:\\Program Files\\nodejs\\node.exe", Platform::Windows).as_deref(), Some("C:\\Program Files\\nodejs"));
        assert_eq!(node_home_from_bin("node.exe", Platform::Windows), None);
    }

    // ---- detection ----

    #[test]
    fn ide_sdks_come_first_active_first_with_their_versions() {
        let host = MockHost::install().with_capabilities(&["process:sh", "build.read"]);
        host.set_sdks(vec![sdk("/opt/node-18", Some("18.19.1"), false), sdk("/opt/node-20/bin/node", Some("v20.10.0"), true)]);
        let mut m = Machine::default();
        m.env = "HOME=/home/u\n".into();
        install(&host, Platform::Linux, m);
        let nodes = detect_nodes(&project(&host));
        assert_eq!(
            nodes,
            vec![
                NodeInfo { path: "/opt/node-20".into(), version: Some("20.10.0".into()) },
                NodeInfo { path: "/opt/node-18".into(), version: Some("18.19.1".into()) },
            ]
        );
    }

    #[test]
    fn nvm_versions_on_unix_need_a_node_binary_and_are_deduped() {
        let host = MockHost::install().with_capabilities(&["process:sh"]);
        let mut m = Machine::default();
        m.env = "HOME=/home/u\nNVM_DIR=/home/u/.nvm\nNODE_HOME=/opt/node-22\n".into();
        dir(&mut m, "/home/u/.nvm/versions/node", &["v20.10.0", "v18.19.1", "broken"]);
        dir(&mut m, "/home/u/.nvm/versions/node/v20.10.0/bin", &["node", "npm"]);
        dir(&mut m, "/home/u/.nvm/versions/node/v18.19.1/bin", &["node"]);
        dir(&mut m, "/home/u/.nvm/versions/node/broken/bin", &["npm"]);
        dir(&mut m, "/opt/node-22/bin", &["node"]);
        install(&host, Platform::Mac, m);
        // NVM_DIR and ~/.nvm name the same directory: each install appears once.
        let nodes = detect_nodes(&project(&host));
        assert_eq!(
            paths(&nodes),
            ["/opt/node-22", "/home/u/.nvm/versions/node/v20.10.0", "/home/u/.nvm/versions/node/v18.19.1"]
        );
        assert!(nodes.iter().all(|n| n.version.is_none()));
    }

    #[test]
    fn which_node_resolves_symlinks_to_its_home() {
        let host = MockHost::install().with_capabilities(&["process:sh"]);
        let mut m = Machine::default();
        m.env = "HOME=/home/u\n".into();
        m.which = Some("/opt/homebrew/bin/node".into());
        m.readlink.insert("/opt/homebrew/bin/node".into(), "/opt/homebrew/Cellar/node/22.1.0/bin/node".into());
        dir(&mut m, "/opt/homebrew/Cellar/node/22.1.0/bin", &["node"]);
        install(&host, Platform::Mac, m);
        assert_eq!(paths(&detect_nodes(&project(&host))), ["/opt/homebrew/Cellar/node/22.1.0"]);
    }

    #[test]
    fn other_version_managers_and_fixed_roots() {
        let host = MockHost::install().with_capabilities(&["process:sh"]);
        let mut m = Machine::default();
        m.env = "HOME=/home/u\n".into();
        dir(&mut m, "/home/u/.volta/tools/image/node", &["20.1.0"]);
        dir(&mut m, "/home/u/.volta/tools/image/node/20.1.0/bin", &["node"]);
        dir(&mut m, "/home/u/.asdf/installs/nodejs", &["18.0.0"]);
        dir(&mut m, "/home/u/.asdf/installs/nodejs/18.0.0/bin", &["node"]);
        dir(&mut m, "/home/u/.fnm/node-versions", &["v16.0.0"]);
        dir(&mut m, "/home/u/.fnm/node-versions/v16.0.0/installation/bin", &["node"]);
        dir(&mut m, "/home/u/.n/versions/node", &["14.0.0"]);
        dir(&mut m, "/home/u/.n/versions/node/14.0.0/bin", &["node"]);
        dir(&mut m, "/opt", &["node-v20", "other"]);
        dir(&mut m, "/opt/node-v20/bin", &["node"]);
        dir(&mut m, "/opt/homebrew/opt", &["node@20", "openssl"]);
        dir(&mut m, "/opt/homebrew/opt/node@20/bin", &["node"]);
        install(&host, Platform::Mac, m);
        assert_eq!(
            paths(&detect_nodes(&project(&host))),
            [
                "/home/u/.volta/tools/image/node/20.1.0",
                "/home/u/.asdf/installs/nodejs/18.0.0",
                "/home/u/.fnm/node-versions/v16.0.0/installation",
                "/home/u/.n/versions/node/14.0.0",
                "/opt/node-v20",
                "/opt/homebrew/opt/node@20",
            ]
        );
    }

    #[test]
    fn windows_nvm_home_settings_root_where_node_and_program_files() {
        let host = MockHost::install().with_capabilities(&["process:powershell"]);
        let mut m = Machine::default();
        m.env = "USERPROFILE=C:\\Users\\u\r\nNVM_HOME=C:\\nvm4w\r\n".into();
        m.files.insert("C:\\nvm4w\\settings.txt".into(), "root: D:\\nvm\r\npath: C:\\nodejs\r\n".into());
        dir(&mut m, "D:\\nvm", &["v20.10.0", "v18.19.1", "settings.txt", "nvm.exe"]);
        dir(&mut m, "D:\\nvm\\v20.10.0", &["node.exe", "npm.cmd"]);
        dir(&mut m, "D:\\nvm\\v18.19.1", &["NODE.EXE"]);
        m.which = Some("C:\\Program Files\\nodejs\\node.exe".into());
        dir(&mut m, "C:\\Program Files\\nodejs", &["node.exe"]);
        install(&host, Platform::Windows, m);
        assert_eq!(
            paths(&detect_nodes(&project(&host))),
            ["C:\\Program Files\\nodejs", "D:\\nvm\\v20.10.0", "D:\\nvm\\v18.19.1"]
        );
    }

    #[test]
    fn nvm_windows_root_falls_back_to_nvm_home() {
        let host = MockHost::install().with_capabilities(&["process:powershell"]);
        install(&host, Platform::Windows, Machine::default());
        let env = [("NVM_HOME".to_string(), "C:\\nvm4w".to_string())];
        assert_eq!(nvm_windows_root(&project(&host), &env).as_deref(), Some("C:\\nvm4w"));
        assert_eq!(nvm_windows_root(&project(&host), &[]), None);
    }

    #[test]
    fn nothing_found_is_empty_and_denied_shell_does_not_panic() {
        let host = MockHost::install().with_capabilities(&["process:sh"]);
        install(&host, Platform::Linux, Machine { env: "HOME=/home/u\n".into(), ..Default::default() });
        assert!(detect_nodes(&project(&host)).is_empty());
        let denied = MockHost::install().with_capabilities(&[]);
        platform::set_for_test(Platform::Linux);
        assert!(detect_nodes(&project(&denied)).is_empty());
    }

    #[test]
    fn versions_are_probed_only_where_missing() {
        let host = MockHost::install().with_capabilities(&["process:sh"]);
        let mut m = Machine::default();
        m.versions.insert("/opt/a/bin/node".into(), "v20.1.0".into());
        install(&host, Platform::Linux, m);
        let nodes = vec![
            NodeInfo { path: "/opt/a".into(), version: None },
            NodeInfo { path: "/opt/b".into(), version: None },
            NodeInfo { path: "/opt/c".into(), version: Some("1.2.3".into()) },
        ];
        let out = probe_versions(&project(&host), &nodes);
        assert_eq!(out[0].version.as_deref(), Some("20.1.0"));
        assert_eq!(out[1].version, None);
        assert_eq!(out[2].version.as_deref(), Some("1.2.3"));
    }

    #[test]
    fn windows_version_probe_runs_node_exe_at_the_root() {
        let host = MockHost::install().with_capabilities(&["process:powershell"]);
        let mut m = Machine::default();
        m.versions.insert("C:\\nvm\\v20.1.0\\node.exe".into(), "v20.1.0".into());
        install(&host, Platform::Windows, m);
        let out = probe_versions(&project(&host), &[NodeInfo { path: "C:\\nvm\\v20.1.0".into(), version: None }]);
        assert_eq!(out[0].version.as_deref(), Some("20.1.0"));
    }

    #[test]
    fn json_shape() {
        assert_eq!(NodeInfo { path: "/a".into(), version: None }.to_json(), json!({"path": "/a"}));
        assert_eq!(NodeInfo { path: "/a".into(), version: Some("1.0.0".into()) }.to_json(), json!({"path": "/a", "version": "1.0.0"}));
    }
}
