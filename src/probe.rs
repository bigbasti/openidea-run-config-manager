//! Typed probes of the user's machine through the platform shell (`process:sh` / `process:powershell`).
//! Every script is built from `Word`s rendered with the platform renderer, never from raw strings.

use openidea_plugin::host::{self, Command};
use openidea_plugin::{Error, ProcessOutput, Project, SdkInfo};

use crate::util::platform::{self, Platform};
use crate::util::shell::Word;

fn shell(project: &Project, script: &str) -> Result<ProcessOutput, Error> {
    let p = platform::current();
    #[cfg(test)]
    crate::util::calls::hit("run_command");
    host::run_command(&Command::new(p.shell_program()).args(p.probe_args(script)), Some(project), None)
}

fn q(p: Platform, s: &str) -> String {
    Word::lit(s).render(p)
}

/// stdout followed by stderr, the way a terminal shows a command's output.
pub fn combined(out: &ProcessOutput) -> String {
    format!("{}{}", out.stdout, out.stderr)
}

/// Runs `program args…` as one quoted command line through the platform shell.
/// A non-zero exit is not an error (inspect `status`); host errors (e.g. `Denied`) are.
pub fn run(project: &Project, program: &str, args: &[&str]) -> Result<ProcessOutput, Error> {
    shell(project, &line(program, args))
}

/// The script [`run`] sends: `program args…` quoted for the platform shell. For callers that run
/// it themselves under a watched process (`proc::run_script_watched`).
pub fn line(program: &str, args: &[&str]) -> String {
    let p = platform::current();
    let mut parts = vec![Word::lit(program).render_arg(p)];
    parts.extend(args.iter().map(|a| Word::lit(a).render_arg(p)));
    let line = parts.join(" ");
    // PowerShell needs the call operator to run a quoted program name.
    if p.is_windows() { format!("& {line}") } else { line }
}

/// Runs a rendered launch script (`launch::render_script`) through the platform shell and returns
/// its output; the BOM a script file carries is dropped. A non-zero exit is not an error.
pub fn run_script(project: &Project, script: &str) -> Result<ProcessOutput, Error> {
    shell(project, script.trim_start_matches('\u{feff}'))
}

/// Expands a leading `~` / `%USERPROFILE%` through [`home`] (probed only when needed).
fn expand_home(project: &Project, path: &str) -> String {
    let rest = if let Some(r) = path.strip_prefix('~') {
        r
    } else if path.get(..13).is_some_and(|s| s.eq_ignore_ascii_case("%USERPROFILE%")) {
        &path[13..]
    } else {
        return path.to_string();
    };
    if !(rest.is_empty() || rest.starts_with('/') || rest.starts_with('\\')) {
        return path.to_string();
    }
    match home(project) {
        Some(h) => format!("{}{rest}", h.trim_end_matches(['/', '\\'])),
        None => path.to_string(),
    }
}

/// Entry names of a directory (hidden ones included); empty when missing or unreadable.
pub fn list_dir(project: &Project, path: &str) -> Vec<String> {
    let p = platform::current();
    let path = expand_home(project, path);
    let script = if p.is_windows() {
        format!("Get-ChildItem -Force -Name -LiteralPath {} -ErrorAction SilentlyContinue", q(p, &path))
    } else {
        format!("ls -1A -- {} 2>/dev/null", q(p, &path))
    };
    match shell(project, &script) {
        Ok(out) if out.status == Some(0) || p.is_windows() => lines(&out.stdout),
        _ => Vec::new(),
    }
}

fn lines(s: &str) -> Vec<String> {
    s.lines().map(|l| l.strip_suffix('\r').unwrap_or(l)).filter(|l| !l.is_empty()).map(String::from).collect()
}

/// Contents of a file outside the project; `None` when missing or unreadable.
pub fn read_text(project: &Project, path: &str) -> Option<String> {
    let p = platform::current();
    let path = expand_home(project, path);
    let script = if p.is_windows() {
        format!("Get-Content -Raw -LiteralPath {} -ErrorAction Stop", q(p, &path))
    } else {
        format!("cat -- {}", q(p, &path))
    };
    shell(project, &script).ok().filter(|o| o.status == Some(0)).map(|o| o.stdout)
}

/// Path of `name` on the shell's `PATH`.
pub fn which(project: &Project, name: &str) -> Option<String> {
    let p = platform::current();
    let script = if p.is_windows() {
        format!("(Get-Command {} -ErrorAction SilentlyContinue).Source", q(p, name))
    } else {
        format!("command -v {}", q(p, name))
    };
    let out = shell(project, &script).ok()?;
    lines(&out.stdout).into_iter().next().map(|l| l.trim().to_string()).filter(|l| !l.is_empty())
}

/// The IDE's SDKs of `kind` (needs `build.read`; empty when denied or unavailable).
pub fn sdks(project: &Project, kind: &str) -> Vec<SdkInfo> {
    #[cfg(test)]
    crate::util::calls::hit("sdks");
    match project.sdks(Some(kind)) {
        Ok(v) => v,
        Err(Error::Denied(_)) => Vec::new(),
        Err(e) => {
            host::log(openidea_plugin::LogLevel::Warn, &format!("sdks({kind}) failed: {e}"));
            Vec::new()
        }
    }
}

/// First line of the combined output of `<path_or_name> <flag>`.
pub fn tool_version(project: &Project, path_or_name: &str, flag: &str) -> Option<String> {
    let out = run(project, path_or_name, &[flag]).ok()?;
    combined(&out).lines().map(str::trim).find(|l| !l.is_empty()).map(String::from)
}

fn env_script(p: Platform) -> &'static str {
    if p.is_windows() { "Get-ChildItem env: | ForEach-Object { \"$($_.Name)=$($_.Value)\" }" } else { "env" }
}

/// `NAME=value` lines; lines without `=` (continuations of multi-line values) are dropped.
fn parse_env(stdout: &str) -> Vec<(String, String)> {
    stdout
        .lines()
        .filter_map(|l| {
            let l = l.strip_suffix('\r').unwrap_or(l);
            let (k, v) = l.split_once('=')?;
            (!k.is_empty()).then(|| (k.to_string(), v.to_string()))
        })
        .collect()
}

/// The environment the platform shell sees (empty when the probe fails).
pub fn env(project: &Project) -> Vec<(String, String)> {
    match shell(project, env_script(platform::current())) {
        Ok(out) => parse_env(&out.stdout),
        Err(e) => {
            host::log(openidea_plugin::LogLevel::Warn, &format!("env probe failed: {e}"));
            Vec::new()
        }
    }
}

/// `HOME` / `USERPROFILE` of [`env`].
pub fn home(project: &Project) -> Option<String> {
    home_in(&env(project), platform::current())
}

/// The home directory within an [`env`] result (Windows names are case-insensitive).
pub fn home_in(env: &[(String, String)], p: Platform) -> Option<String> {
    let var = p.home_var();
    env.iter()
        .find(|(k, _)| if p.is_windows() { k.eq_ignore_ascii_case(var) } else { k == var })
        .map(|(_, v)| v.clone())
        .filter(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::mock::MockHost;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn ok(stdout: &str) -> Result<ProcessOutput, Error> {
        Ok(ProcessOutput { status: Some(0), stdout: stdout.into(), stderr: String::new() })
    }

    /// Records the args of the shell program and answers `stdout`.
    fn capture(host: &MockHost, program: &str, stdout: &'static str) -> Rc<RefCell<Vec<Vec<String>>>> {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let s = seen.clone();
        host.on_process(program, move |args, _| {
            s.borrow_mut().push(args.to_vec());
            ok(stdout)
        });
        seen
    }

    #[test]
    fn probes_use_sh_on_mac() {
        let host = MockHost::install().with_capabilities(&["process:sh"]);
        platform::set_for_test(Platform::Mac);
        let seen = capture(&host, "sh", "a\n.b\n");
        let project = host.invocation().project().unwrap();
        assert_eq!(list_dir(&project, "/x"), ["a", ".b"]);
        assert_eq!(seen.borrow()[0], ["-c", "ls -1A -- '/x' 2>/dev/null"]);
        assert_eq!(read_text(&project, "/it's").as_deref(), Some("a\n.b\n"));
        assert_eq!(seen.borrow()[1], ["-c", "cat -- '/it'\\''s'"]);
        assert_eq!(which(&project, "java").as_deref(), Some("a"));
        assert_eq!(seen.borrow()[2], ["-c", "command -v 'java'"]);
        run(&project, "/opt/j dk/bin/java", &["-version"]).unwrap();
        assert_eq!(seen.borrow()[3], ["-c", "'/opt/j dk/bin/java' '-version'"]);
        assert_eq!(env(&project).len(), 0);
        assert_eq!(seen.borrow()[4], ["-c", "env"]);
    }

    #[test]
    fn probes_use_powershell_on_windows() {
        let host = MockHost::install().with_capabilities(&["process:powershell"]);
        platform::set_for_test(Platform::Windows);
        let seen = capture(&host, "powershell", "C:\\a\r\nb\r\n");
        let project = host.invocation().project().unwrap();
        let last = |i: usize| {
            let a = &seen.borrow()[i];
            assert_eq!(a[a.len() - 2], "-Command");
            a.last().unwrap().clone()
        };
        assert_eq!(list_dir(&project, "C:\\x y"), ["C:\\a", "b"]);
        assert_eq!(last(0), "Get-ChildItem -Force -Name -LiteralPath 'C:\\x y' -ErrorAction SilentlyContinue");
        read_text(&project, "C:\\f.txt").unwrap();
        assert_eq!(last(1), "Get-Content -Raw -LiteralPath 'C:\\f.txt' -ErrorAction Stop");
        assert_eq!(which(&project, "java").as_deref(), Some("C:\\a"));
        assert_eq!(last(2), "(Get-Command 'java' -ErrorAction SilentlyContinue).Source");
        env(&project);
        assert_eq!(last(3), "Get-ChildItem env: | ForEach-Object { \"$($_.Name)=$($_.Value)\" }");
    }

    #[test]
    fn home_relative_paths_are_expanded() {
        let host = MockHost::install().with_capabilities(&["process:sh"]);
        platform::set_for_test(Platform::Mac);
        let seen = Rc::new(RefCell::new(Vec::new()));
        let s = seen.clone();
        host.on_process("sh", move |args, _| {
            s.borrow_mut().push(args[1].clone());
            ok(if args[1] == "env" { "HOME=/Users/u\n" } else { "m2\n" })
        });
        let project = host.invocation().project().unwrap();
        assert_eq!(list_dir(&project, "~/.m2"), ["m2"]);
        assert_eq!(seen.borrow().last().unwrap(), "ls -1A -- '/Users/u/.m2' 2>/dev/null");
        list_dir(&project, "~x");
        assert_eq!(seen.borrow().last().unwrap(), "ls -1A -- '~x' 2>/dev/null");
    }

    #[test]
    fn nonzero_exit_is_output_and_missing_is_none() {
        let host = MockHost::install().with_capabilities(&["process:sh"]);
        platform::set_for_test(Platform::Linux);
        host.on_process("sh", |_, _| Ok(ProcessOutput { status: Some(1), stdout: String::new(), stderr: "openjdk 17\nmore\n".into() }));
        let project = host.invocation().project().unwrap();
        assert_eq!(run(&project, "java", &["-version"]).unwrap().status, Some(1));
        assert_eq!(tool_version(&project, "java", "-version").as_deref(), Some("openjdk 17"));
        assert_eq!(read_text(&project, "/nope"), None);
        assert_eq!(which(&project, "nope"), None);
        assert!(list_dir(&project, "/nope").is_empty());
    }

    #[test]
    fn denied_shell_is_err_for_run_and_empty_for_the_rest() {
        let host = MockHost::install().with_capabilities(&[]);
        platform::set_for_test(Platform::Linux);
        let project = host.invocation().project().unwrap();
        assert!(matches!(run(&project, "java", &[]), Err(Error::Denied(_))));
        assert_eq!(tool_version(&project, "java", "-v"), None);
        assert_eq!(which(&project, "java"), None);
    }

    #[test]
    fn non_ascii_paths_do_not_panic() {
        let host = MockHost::install().with_capabilities(&["process:sh"]);
        platform::set_for_test(Platform::Mac);
        let seen = capture(&host, "sh", "x\n");
        let project = host.invocation().project().unwrap();
        assert_eq!(list_dir(&project, "/Users/\u{e9}\u{e9}\u{65e5}\u{672c}/x"), ["x"]);
        assert_eq!(seen.borrow()[0][1], "ls -1A -- '/Users/\u{e9}\u{e9}\u{65e5}\u{672c}/x' 2>/dev/null");
        list_dir(&project, "%USERPROFI\u{65e5}\u{672c}");
    }

    #[test]
    fn windows_run_quotes_with_the_call_operator() {
        let host = MockHost::install().with_capabilities(&["process:powershell"]);
        platform::set_for_test(Platform::Windows);
        let seen = capture(&host, "powershell", "");
        let project = host.invocation().project().unwrap();
        run(&project, "C:\\Program Files\\java.exe", &["-version"]).unwrap();
        assert_eq!(seen.borrow()[0].last().unwrap(), "& 'C:\\Program Files\\java.exe' '-version'");
    }

    #[test]
    fn windows_nonzero_exit_and_denied() {
        let host = MockHost::install().with_capabilities(&["process:powershell"]);
        platform::set_for_test(Platform::Windows);
        host.on_process("powershell", |_, _| Ok(ProcessOutput { status: Some(1), stdout: String::new(), stderr: "java version 17\r\nx".into() }));
        let project = host.invocation().project().unwrap();
        assert_eq!(run(&project, "java", &["-version"]).unwrap().status, Some(1));
        assert_eq!(tool_version(&project, "java", "-version").as_deref(), Some("java version 17"));
        assert_eq!(which(&project, "java"), None);
        assert_eq!(read_text(&project, "C:\\nope"), None);
        let denied = MockHost::install().with_capabilities(&[]);
        platform::set_for_test(Platform::Windows);
        let project = denied.invocation().project().unwrap();
        assert!(matches!(run(&project, "java", &[]), Err(Error::Denied(_))));
        assert!(list_dir(&project, "C:\\x").is_empty());
    }

    #[test]
    fn windows_home_relative_paths_are_expanded() {
        let host = MockHost::install().with_capabilities(&["process:powershell"]);
        platform::set_for_test(Platform::Windows);
        let seen = Rc::new(RefCell::new(Vec::new()));
        let s = seen.clone();
        host.on_process("powershell", move |args, _| {
            let script = args.last().unwrap().clone();
            s.borrow_mut().push(script.clone());
            ok(if script.starts_with("Get-ChildItem env:") { "USERPROFILE=C:\\Users\\u\r\n" } else { "m2\r\n" })
        });
        let project = host.invocation().project().unwrap();
        let want = "Get-ChildItem -Force -Name -LiteralPath 'C:\\Users\\u\\.m2' -ErrorAction SilentlyContinue";
        assert_eq!(list_dir(&project, "~\\.m2"), ["m2"]);
        assert_eq!(seen.borrow().last().unwrap(), want);
        assert_eq!(list_dir(&project, "%userprofile%\\.m2"), ["m2"]);
        assert_eq!(seen.borrow().last().unwrap(), want);
        assert_eq!(list_dir(&project, "~x"), ["m2"]);
        assert!(seen.borrow().last().unwrap().contains("'~x'"));
    }

    #[test]
    fn sdks_of_a_kind_and_empty_when_denied() {
        let sdk = SdkInfo {
            kind: "jdk".into(),
            name: "17".into(),
            path: "/jdk17".into(),
            version: Some("17.0.1".into()),
            source: "idea".into(),
            home: Some("/jdk17".into()),
            active: true,
        };
        let host = MockHost::install().with_capabilities(&["build.read"]);
        host.set_sdks(vec![sdk.clone()]);
        let project = host.invocation().project().unwrap();
        assert_eq!(sdks(&project, "jdk"), vec![sdk]);
        assert!(sdks(&project, "node").is_empty());
        let denied = MockHost::install().with_capabilities(&[]);
        let project = denied.invocation().project().unwrap();
        assert!(sdks(&project, "jdk").is_empty());
    }

    #[test]
    fn env_and_home_through_the_shell() {
        let host = MockHost::install().with_capabilities(&["process:sh"]);
        platform::set_for_test(Platform::Mac);
        host.on_process("sh", |args, _| {
            assert_eq!(args, ["-c", "env"]);
            Ok(ProcessOutput { status: Some(0), stdout: "HOME=/Users/u\nX=a=b\ncontinued\n".into(), stderr: String::new() })
        });
        let project = host.invocation().project().unwrap();
        assert_eq!(env(&project), [("HOME".to_string(), "/Users/u".to_string()), ("X".to_string(), "a=b".to_string())]);
        assert_eq!(home(&project).as_deref(), Some("/Users/u"));
    }

    #[test]
    fn windows_env_uses_powershell() {
        let host = MockHost::install().with_capabilities(&["process:powershell"]);
        platform::set_for_test(Platform::Windows);
        host.on_process("powershell", |args, _| {
            assert_eq!(args.last().unwrap(), "Get-ChildItem env: | ForEach-Object { \"$($_.Name)=$($_.Value)\" }");
            Ok(ProcessOutput { status: Some(0), stdout: "UserProfile=C:\\Users\\u\r\nPath=C:\\bin\r\n".into(), stderr: String::new() })
        });
        let project = host.invocation().project().unwrap();
        assert_eq!(home(&project).as_deref(), Some("C:\\Users\\u"));
    }

    #[test]
    fn failed_probe_is_empty() {
        let host = MockHost::install();
        platform::set_for_test(Platform::Linux);
        let project = host.invocation().project().unwrap();
        assert!(env(&project).is_empty());
        assert_eq!(home(&project), None);
    }
}
