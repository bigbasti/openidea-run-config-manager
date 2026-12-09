//! OS platform detection and platform-dependent naming/path helpers.

use std::cell::Cell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Mac,
    Linux,
    Windows,
}

thread_local! {
    static CACHE: Cell<Option<Platform>> = const { Cell::new(None) };
}

/// The platform of the running host, derived once from `host::fs::plugin_dir()`.
pub fn current() -> Platform {
    if let Some(p) = CACHE.with(|c| c.get()) {
        return p;
    }
    match openidea_plugin::host::fs::plugin_dir() {
        Ok(dir) => {
            let p = Platform::from_plugin_dir(&dir);
            CACHE.with(|c| c.set(Some(p)));
            p
        }
        Err(_) => Platform::Linux,
    }
}

#[cfg(test)]
pub fn set_for_test(p: Platform) {
    CACHE.with(|c| c.set(Some(p)));
}

fn has_drive_prefix(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

fn is_drive_absolute(s: &str) -> bool {
    let b = s.as_bytes();
    has_drive_prefix(s) && b.len() >= 3 && (b[2] == b'\\' || b[2] == b'/')
}

impl Platform {
    /// Rule D8: drive letter or UNC prefix -> Windows; `/Library/Application Support/` -> Mac; else Linux.
    pub fn from_plugin_dir(path: &str) -> Platform {
        if is_drive_absolute(path) || path.starts_with("\\\\") {
            Platform::Windows
        } else if path.contains("/Library/Application Support/") {
            Platform::Mac
        } else {
            Platform::Linux
        }
    }

    /// Maps a Node `process.platform` name.
    pub fn from_ts(name: &str) -> Platform {
        match name {
            "darwin" => Platform::Mac,
            "win32" => Platform::Windows,
            _ => Platform::Linux,
        }
    }

    pub fn is_windows(self) -> bool {
        self == Platform::Windows
    }

    pub fn shell_program(self) -> &'static str {
        if self.is_windows() { "powershell" } else { "sh" }
    }

    pub fn shell_capability(self) -> &'static str {
        if self.is_windows() { "process:powershell" } else { "process:sh" }
    }

    pub fn script_ext(self) -> &'static str {
        if self.is_windows() { "ps1" } else { "sh" }
    }

    pub fn launcher_args(self, script: &str) -> Vec<String> {
        if self.is_windows() {
            ["-NoLogo", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", script]
                .iter()
                .map(|s| s.to_string())
                .collect()
        } else {
            vec![script.to_string()]
        }
    }

    pub fn probe_args(self, script: &str) -> Vec<String> {
        if self.is_windows() {
            ["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", script]
                .iter()
                .map(|s| s.to_string())
                .collect()
        } else {
            vec!["-c".to_string(), script.to_string()]
        }
    }

    pub fn path_list_sep(self) -> char {
        if self.is_windows() { ';' } else { ':' }
    }

    pub fn home_var(self) -> &'static str {
        if self.is_windows() { "USERPROFILE" } else { "HOME" }
    }

    /// Executable file name of a well-known tool on this platform.
    pub fn tool(self, name: &str) -> String {
        if !self.is_windows() {
            return name.to_string();
        }
        let ext = match name {
            "java" | "node" | "python" | "go" | "docker" | "curl" => ".exe",
            "npm" | "npx" | "yarn" | "pnpm" | "mvn" | "mvnw" => ".cmd",
            "gradle" | "gradlew" => ".bat",
            _ => "",
        };
        format!("{name}{ext}")
    }

    pub fn venv_bin(self) -> &'static str {
        if self.is_windows() { "Scripts" } else { "bin" }
    }

    /// Joins `rel` onto `base`. `rel` may use `/` or `\`; an absolute `rel` wins.
    pub fn join(self, base: &str, rel: &str) -> String {
        let win = self.is_windows();
        let sep = if win { '\\' } else { '/' };
        let norm = |s: &str| -> String {
            s.chars().map(|c| if c == '/' || c == '\\' { sep } else { c }).collect()
        };
        let rel_abs = if win {
            is_drive_absolute(rel) || rel.starts_with('/') || rel.starts_with('\\')
        } else {
            rel.starts_with('/')
        };
        let parts: Vec<&str> = rel
            .split(['/', '\\'])
            .filter(|p| !p.is_empty() && *p != ".")
            .collect();
        if rel_abs {
            let n = norm(rel);
            return if win { n } else { n.replace("//", "/") };
        }
        let mut out = norm(base);
        if parts.is_empty() {
            return out;
        }
        if !out.ends_with(sep) && !out.is_empty() {
            out.push(sep);
        }
        out.push_str(&parts.join(&sep.to_string()));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_detection() {
        let p = Platform::from_plugin_dir;
        assert_eq!(p("/Users/x/Library/Application Support/ai.l0ng.openidea/plugins/.data/p"), Platform::Mac);
        assert_eq!(p("/home/x/.local/share/ai.l0ng.openidea/plugins/.data/p"), Platform::Linux);
        assert_eq!(p("C:\\Users\\x\\AppData\\Roaming\\ai.l0ng.openidea\\p"), Platform::Windows);
        assert_eq!(p("C:/Users/x/AppData/Roaming/p"), Platform::Windows);
        assert_eq!(p("\\\\?\\C:\\Users\\x\\p"), Platform::Windows);
        assert_eq!(p("\\\\server\\share\\p"), Platform::Windows);
    }

    #[test]
    fn windows_paths_join() {
        assert_eq!(Platform::Windows.join("C:\\work", "api/sub"), "C:\\work\\api\\sub");
        assert_eq!(Platform::Windows.join("C:\\work", "sub\\module"), "C:\\work\\sub\\module");
        assert_eq!(Platform::Windows.join("C:\\work", "D:\\other"), "D:\\other");
        assert_eq!(Platform::Windows.join("C:/work/", "x"), "C:\\work\\x");
        assert_eq!(Platform::Mac.join("/w", "sub\\m"), "/w/sub/m");
        assert_eq!(Platform::Linux.join("/w", "/abs/p"), "/abs/p");
        assert_eq!(Platform::Mac.join("/w/", "a/b"), "/w/a/b");
        assert_eq!(Platform::Mac.join("/w", ""), "/w");
    }

    #[test]
    fn tool_names() {
        assert_eq!(Platform::Windows.tool("gradlew"), "gradlew.bat");
        assert_eq!(Platform::Mac.tool("gradlew"), "gradlew");
        assert_eq!(Platform::Windows.tool("npm"), "npm.cmd");
        assert_eq!(Platform::Windows.tool("java"), "java.exe");
        assert_eq!(Platform::Windows.tool("mvnw"), "mvnw.cmd");
        assert_eq!(Platform::Windows.tool("cargo"), "cargo");
    }

    #[test]
    fn platform_misc() {
        assert_eq!(Platform::from_ts("darwin"), Platform::Mac);
        assert_eq!(Platform::from_ts("linux"), Platform::Linux);
        assert_eq!(Platform::from_ts("win32"), Platform::Windows);
        assert_eq!(Platform::Mac.launcher_args("s.sh"), vec!["s.sh"]);
        assert_eq!(Platform::Windows.launcher_args("s.ps1").last().unwrap(), "s.ps1");
        assert_eq!(Platform::Linux.probe_args("x"), vec!["-c", "x"]);
        assert_eq!(Platform::Windows.probe_args("x")[3], "-Command");
        assert_eq!(Platform::Windows.shell_capability(), "process:powershell");
        assert_eq!(Platform::Mac.home_var(), "HOME");
        assert_eq!(Platform::Windows.path_list_sep(), ';');
        assert_eq!(Platform::Windows.venv_bin(), "Scripts");
    }

    #[test]
    fn current_uses_host_and_caches() {
        use openidea_plugin::mock::MockHost;
        let _host = MockHost::install();
        set_for_test(Platform::Windows);
        assert_eq!(current(), Platform::Windows);
        set_for_test(Platform::Mac);
        assert_eq!(current(), Platform::Mac);
    }
}
