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
    let title: String = title.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let env: Vec<&(String, Word)> = spec.env.iter().filter(|(k, _)| valid_env_name(k)).collect();
    let mut out: Vec<String> = Vec::new();
    let main = command_line(&spec.program, &spec.args, p);
    let exit = spec.on_exit.as_ref().map(|(prog, args)| command_line(prog, args, p));
    if p.is_windows() {
        out.push(format!("\u{feff}# {title}"));
        out.push("$PSNativeCommandArgumentPassing = 'Legacy'".into());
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
        out.push("#!/bin/sh".into());
        out.push(format!("# {title}"));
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
    let mut text = out.join("\n");
    text.push('\n');
    text.retain(|c| c != '\0');
    text
}
