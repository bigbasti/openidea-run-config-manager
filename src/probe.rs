//! Typed probes of the user's machine through the platform shell (`process:sh` / `process:powershell`).
//! Started for the editor's variable test; the adapter tasks add the other helpers.

use openidea_plugin::host::{self, Command};
use openidea_plugin::{Error, ProcessOutput, Project};

use crate::util::platform::{self, Platform};

fn shell(project: &Project, script: &str) -> Result<ProcessOutput, Error> {
    let p = platform::current();
    host::run_command(&Command::new(p.shell_program()).args(p.probe_args(script)), Some(project), None)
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
