//! Launch specifications and their rendering into platform shell scripts.

use crate::util::platform::Platform;
use crate::util::shell::Word;

pub mod cleanup;
pub mod ids;
pub mod env_files;
pub mod scripts;

/// What a launch needs to know about where it runs.
pub struct LaunchCtx {
    pub root: String,
    /// The IDE id of the configuration's main run (watch launches carry the main id too).
    pub ide_id: String,
    pub workspace_folder_name: String,
    pub platform: Platform,
}

pub struct LaunchSpec {
    pub cwd: Word,
    pub env: Vec<(String, Word)>,
    pub path_prepend: Vec<Word>,
    pub program: Word,
    pub args: Vec<Word>,
    /// Absolute paths under `plugin_dir` and their contents, written before the script.
    pub files: Vec<(String, String)>,
    /// Runs when the run ends or is stopped (e.g. `docker stop`).
    pub on_exit: Option<(Word, Vec<Word>)>,
}

/// The argument the tree's Debug button appends to the launch script: it runs the script's debug
/// branch, in which the debuggee listens on its debug port without suspending (JDWP, debugpy,
/// Delve headless) for the user to attach to. The host attaches no debugger to a run a plugin
/// starts (OpenIDEA 0.1.59 refuses `attach-child` there), except js-debug for npm.
pub const DEBUG_ARG: &str = "--rcm-debug";

/// The debugger of a configuration type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DebugKind {
    /// npm: js-debug starts the launch script and attaches to every Node process it starts (the
    /// VS Code `pwa-node` launch of `npm run <script>`). The tree's Debug button starts it too.
    Node,
    /// The JVM types: JDWP on `port`, on the application JVM only. The IDE's own Debug cannot
    /// debug them: OpenIDEA 0.1.59 runs a `java` launch debugger only for its own Java
    /// configurations, and an `attach-child` run gives the script no sign that it is debugged.
    Jvm { port: u16 },
    /// Python: `-m debugpy --listen 127.0.0.1:<port>`; the IDE's Debug attaches to the first
    /// Python process of a plain run.
    Python { port: u16 },
    /// Go `run`: `dlv debug --headless` on `port`; the IDE's Debug attaches Delve to the binary
    /// `go run` / `go test` builds (its path contains `go-build`).
    Go { port: u16 },
}

impl DebugKind {
    /// The debugger the IDE's own Debug action uses for the configuration (`None`: it has none).
    pub fn debugger(self) -> Option<openidea_plugin::Debugger> {
        use openidea_plugin::Debugger;
        match self {
            DebugKind::Node => Some(Debugger::Launch { language: "javascript".into() }),
            DebugKind::Jvm { .. } => None,
            DebugKind::Python { .. } => Some(Debugger::AttachChild { kind: "python".into(), command_contains: None }),
            DebugKind::Go { .. } => Some(Debugger::AttachChild { kind: "go".into(), command_contains: Some("go-build".into()) }),
        }
    }

    /// Whether the tree's Debug button runs the debug branch of the script ([`DEBUG_ARG`]; all
    /// but npm, which the host debugs itself).
    pub fn listens(self) -> bool {
        !matches!(self, DebugKind::Node)
    }
}

/// The JDWP agent of a debug launch: listening on loopback `port`, not suspending (as the VS Code
/// extension's attach flow, which bound `*:<port>`).
pub fn jdwp_agent(port: u16) -> String {
    format!("-agentlib:jdwp=transport=dt_socket,server=y,suspend=n,address=127.0.0.1:{port}")
}

/// A `debugPort` type option, or `default` when it is missing or out of range.
pub fn debug_port(cfg: &crate::model::RunConfig, default: u16) -> u16 {
    cfg.opt("debugPort").and_then(serde_json::Value::as_u64).and_then(|p| u16::try_from(p).ok()).filter(|p| *p > 0).unwrap_or(default)
}

/// A helper file of a launch next to its script: `<plugin_dir>/launch-<fnv(root)>-<ide_id><suffix>`.
pub fn side_file(ctx: &LaunchCtx, suffix: &str) -> Result<String, String> {
    let dir = openidea_plugin::host::fs::plugin_dir().map_err(|e| e.to_string())?;
    let sep = if dir.contains('\\') { '\\' } else { '/' };
    Ok(format!("{dir}{sep}launch-{}-{}{suffix}", crate::util::hash::fnv1a64_hex(&ctx.root), ctx.ide_id))
}

/// A Gradle init script that gives `jvm_opts` (the JDWP agent and/or the JMX flags) to the JVM of
/// the tasks `select` matches (a Groovy expression over `it`, e.g. `it.name == 'bootRun'`), so the
/// daemon stays a plain JVM.
pub fn gradle_agent_init_script(select: &str, jvm_opts: &[String]) -> String {
    let quote = |o: &String| format!("'{}'", o.replace('\\', "\\\\").replace('\'', "\\'"));
    [
        "allprojects {".to_string(),
        "  afterEvaluate {".to_string(),
        format!("    tasks.matching {{ {select} }}.configureEach {{"),
        format!("      jvmArgs {}", jvm_opts.iter().map(quote).collect::<Vec<_>>().join(", ")),
        "    }".to_string(),
        "  }".to_string(),
        "}".to_string(),
        String::new(),
    ]
    .join("\n")
}

/// What the start-time branch of a launch script adds to a plain run (`--rcm-debug` selects it):
/// the debugger, JMX for the Monitor view (`Run with Monitoring`), the network agent
/// (`Run with Network Monitor`), or the debugger with one of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Variant {
    pub debug: bool,
    /// The JMX port of a monitored run.
    pub jmx_port: Option<u16>,
    /// The relay port of a network-monitored run (the agent's `port=`).
    pub net_port: Option<u16>,
}

impl Variant {
    pub const DEBUG: Variant = Variant { debug: true, jmx_port: None, net_port: None };

    pub fn monitor(debug: bool, port: u16) -> Variant {
        Variant { debug, jmx_port: Some(port), net_port: None }
    }

    pub fn network(debug: bool, port: u16) -> Variant {
        Variant { debug, jmx_port: None, net_port: Some(port) }
    }

    /// Anything beyond the debugger.
    pub fn watched(&self) -> bool {
        self.jmx_port.is_some() || self.net_port.is_some()
    }
}

/// The address every JMX listener the plugin opens binds to. The connectors are unauthenticated,
/// so they must never listen on another interface.
pub const JMX_BIND_HOST: &str = "127.0.0.1";

/// `buildMonitorJvmArgs`: a loopback-only, unauthenticated JMX server on `port` (RMI pinned to the
/// same port), as VisualVM / JConsole use it for local monitoring. `jmxremote.host` binds the remote
/// connector's sockets (registry and RMI server) to loopback; `java.rmi.server.hostname` only sets
/// the address advertised in the stub, and `local.only` only concerns the local connector.
pub fn jmx_flags(port: u16) -> Vec<String> {
    vec![
        "-Dcom.sun.management.jmxremote=true".to_string(),
        format!("-Dcom.sun.management.jmxremote.port={port}"),
        format!("-Dcom.sun.management.jmxremote.rmi.port={port}"),
        format!("-Dcom.sun.management.jmxremote.host={JMX_BIND_HOST}"),
        "-Dcom.sun.management.jmxremote.local.only=true".to_string(),
        "-Dcom.sun.management.jmxremote.authenticate=false".to_string(),
        "-Dcom.sun.management.jmxremote.ssl=false".to_string(),
        format!("-Djava.rmi.server.hostname={JMX_BIND_HOST}"),
    ]
}

/// The flags of a Tomcat configuration's own `jmxPort`: JMX remote on that port, bound to loopback
/// like [`jmx_flags`] (the RMI server port stays the JVM's choice, also bound to loopback).
pub fn configured_jmx_flags(port: u32) -> Vec<String> {
    vec![
        "-Dcom.sun.management.jmxremote".to_string(),
        format!("-Dcom.sun.management.jmxremote.port={port}"),
        format!("-Dcom.sun.management.jmxremote.host={JMX_BIND_HOST}"),
        "-Dcom.sun.management.jmxremote.ssl=false".to_string(),
        "-Dcom.sun.management.jmxremote.authenticate=false".to_string(),
        format!("-Djava.rmi.server.hostname={JMX_BIND_HOST}"),
    ]
}

/// The JVM options `v` adds to the application JVM: the JDWP agent on `debug_port` (debug) and the
/// JMX flags (monitoring).
pub fn jvm_extras(v: Variant, debug_port: u16) -> Vec<String> {
    let mut out = Vec::new();
    if v.debug {
        out.push(jdwp_agent(debug_port));
    }
    if let Some(port) = v.jmx_port {
        out.extend(jmx_flags(port));
    }
    out
}

fn valid_env_name(n: &str) -> bool {
    let mut cs = n.chars();
    matches!(cs.next(), Some(c) if c.is_ascii_alphabetic() || c == '_') && cs.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn command_line(program: &Word, args: &[Word], p: Platform) -> String {
    let mut parts = vec![program.render_arg(p)];
    parts.extend(args.iter().map(|a| a.render_arg(p)));
    parts.join(" ")
}

/// The run's identity file (`<plugin_dir>/launch-<fnv(root)>-<ide-id>_pid`): the script writes
/// `pid=`, `start=` (the process start time, which tells a reused pid apart) and `nonce=` lines
/// right before the program runs, so a later plugin instance can re-attach to the run.
pub struct PidFile {
    pub path: String,
    pub nonce: String,
}

/// Unix: `var` is `$`, the script's shell: kept by `exec`, and in the trap form the wrapper that
/// leads the process group (a group kill reaches the program, the trap still runs on-exit).
fn pid_line_unix(var: &str, f: &PidFile, p: Platform) -> String {
    format!(
        "{{ echo \"pid=${var}\"; echo \"start=$(LC_ALL=C TZ=UTC0 ps -o lstart= -p \"${var}\" 2>/dev/null)\"; echo {}; }} > {} 2>/dev/null",
        Word::lit(&format!("nonce={}", f.nonce)).render(p),
        Word::lit(&f.path).render(p)
    )
}

/// PowerShell runs the program as its child, so the shell's own process (`$PID`) is the run's.
fn pid_line_windows(f: &PidFile, p: Platform) -> String {
    format!(
        "try {{ Set-Content -LiteralPath {} -Encoding Ascii -Value @(\"pid=$PID\", ('start=' + (Get-Process -Id $PID).StartTime.ToUniversalTime().ToString('o')), {}) }} catch {{ }}",
        Word::lit(&f.path).render(p),
        Word::lit(&format!("nonce={}", f.nonce)).render(p)
    )
}

/// Renders the launch script. NUL characters never reach the file; the title is one line.
pub fn render_script(spec: &LaunchSpec, title: &str, p: Platform) -> String {
    render_launch(spec, title, p, None)
}

/// [`render_script`] that also writes the run's [`PidFile`].
pub fn render_launch(spec: &LaunchSpec, title: &str, p: Platform, pid: Option<&PidFile>) -> String {
    render_launch_with_debug(spec, None, title, p, pid)
}

/// [`render_launch`] with a debug branch in front of the main launch: it runs when the script's
/// first argument is [`DEBUG_ARG`] and ends the script (`exec` / `exit`), so the main launch runs
/// only without it.
pub fn render_launch_with_debug(spec: &LaunchSpec, debug: Option<&LaunchSpec>, title: &str, p: Platform, pid: Option<&PidFile>) -> String {
    let title: String = title.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let mut out: Vec<String> = Vec::new();
    if p.is_windows() {
        out.push(format!("\u{feff}# {title}"));
        out.push("$PSNativeCommandArgumentPassing = 'Legacy'".into());
        if let Some(debug) = debug {
            out.push(format!("if ($args.Count -gt 0 -and $args[0] -eq '{DEBUG_ARG}') {{"));
            out.extend(body(debug, p, pid));
            out.push("}".into());
        }
    } else {
        out.push("#!/bin/sh".into());
        out.push(format!("# {title}"));
        if let Some(debug) = debug {
            out.push(format!("if [ \"${{1:-}}\" = '{DEBUG_ARG}' ]; then"));
            out.extend(body(debug, p, pid));
            out.push("fi".into());
        }
    }
    out.extend(body(spec, p, pid));
    let mut text = out.join("\n");
    text.push('\n');
    text.retain(|c| c != '\0');
    text
}

/// The lines of one launch: helper files, directory, environment, pid file, program.
fn body(spec: &LaunchSpec, p: Platform, pid: Option<&PidFile>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let env: Vec<&(String, Word)> = spec.env.iter().filter(|(k, _)| valid_env_name(k)).collect();
    let main = command_line(&spec.program, &spec.args, p);
    let exit = spec.on_exit.as_ref().map(|(prog, args)| command_line(prog, args, p));
    if p.is_windows() {
        for (path, content) in &spec.files {
            let dir = path.rsplit_once(['/', '\\']).map_or(".", |(d, _)| d);
            out.push(format!("New-Item -ItemType Directory -Force -Path {} | Out-Null", Word::lit(dir).render(p)));
            out.push(format!(
                "[System.IO.File]::WriteAllText({}, {}, (New-Object System.Text.UTF8Encoding ${}))",
                Word::lit(path).render(p),
                Word::lit(content).render(p),
                // PowerShell 5.1 reads a BOM-less .ps1 as ANSI.
                if path.ends_with(".ps1") { "true" } else { "false" }
            ));
        }
        out.push(format!("Set-Location -LiteralPath {}", spec.cwd.render(p)));
        for (k, v) in env {
            out.push(format!("$env:{k} = {}", v.render(p)));
        }
        if !spec.path_prepend.is_empty() {
            let mut parts: Vec<String> = spec.path_prepend.iter().map(|w| w.render(p)).collect();
            parts.push("$env:PATH".into());
            out.push(format!("$env:PATH = {}", parts.join(" + ';' + ")));
        }
        if let Some(f) = pid {
            out.push(pid_line_windows(f, p));
        }
        match exit {
            None => {
                out.push(format!("& {main}"));
                out.push("if ($null -eq $LASTEXITCODE) { exit 1 }".into());
                out.push("exit $LASTEXITCODE".into());
            }
            Some(exit) => {
                out.push("try {".into());
                out.push(format!("  & {main}"));
                out.push("  $code = $LASTEXITCODE".into());
                out.push("  if ($null -eq $code) { $code = 1 }".into());
                out.push("} finally {".into());
                out.push(format!("  & {exit}"));
                out.push("}".into());
                out.push("exit $code".into());
            }
        }
    } else {
        for (path, content) in &spec.files {
            let dir = path.rsplit_once('/').map_or(".", |(d, _)| if d.is_empty() { "/" } else { d });
            out.push(format!("mkdir -p {} || exit 1", Word::lit(dir).render(p)));
            out.push(format!("printf '%s' {} > {} || exit 1", Word::lit(content).render(p), Word::lit(path).render(p)));
        }
        out.push(format!("cd {} || exit 1", spec.cwd.render(p)));
        for (k, v) in env {
            out.push(format!("export {k}={}", v.render(p)));
        }
        if !spec.path_prepend.is_empty() {
            let mut parts: Vec<String> = spec.path_prepend.iter().map(|w| w.render(p)).collect();
            parts.push("\"$PATH\"".into());
            out.push(format!("export PATH={}", parts.join(":")));
        }
        match exit {
            None => {
                if let Some(f) = pid {
                    out.push(pid_line_unix("$", f, p));
                }
                out.push(format!("exec {main}"));
            }
            Some(exit) => {
                out.push(format!("{main} <&0 & child=$!"));
                if let Some(f) = pid {
                    out.push(pid_line_unix("$", f, p));
                }
                out.push(format!(
                    "trap 'kill \"$child\" 2>/dev/null; wait \"$child\"; {}; exit 143' TERM INT HUP",
                    exit.replace('\'', "'\\''")
                ));
                out.push("wait \"$child\"; status=$?".into());
                out.push(exit);
                out.push("exit $status".into());
            }
        }
    }
    out
}

#[cfg(test)]
mod debug_tests;
#[cfg(test)]
mod jmx_bind_tests;
