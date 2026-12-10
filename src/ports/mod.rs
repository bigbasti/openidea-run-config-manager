//! Listening TCP ports, the ports a configuration binds, and the processes holding them
//! (port of `src/services/PortScanner.ts` and `src/services/configPorts.ts`).
//!
//! The scan goes through the platform shell (`process:sh` / `process:powershell`):
//! macOS `lsof -iTCP -sTCP:LISTEN -nP`, Linux `ss -tlnp` (fallback `netstat -tlnp`),
//! Windows `netstat -ano` plus `tasklist` for the process names.

pub mod dialog;
pub mod guard;

use openidea_plugin::{Error, Project};
use serde::Serialize;

use crate::model::RunConfig;
use crate::probe;
use crate::util::platform::{self, Platform};

/// One listening socket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortEntry {
    pub port: u16,
    pub address: String,
    /// 0 when the owner is not visible (another user's process without privileges).
    pub pid: u32,
    pub process_name: String,
    pub protocol: &'static str,
}

// ---- parsing (pure) ----

fn protocol_of(addr: &str) -> &'static str {
    if addr.contains('[') || addr.starts_with("::") {
        "tcp6"
    } else {
        "tcp"
    }
}

/// `127.0.0.1:8080`, `*:3000`, `[::1]:5432`, `:::80` → address and port (0 when none).
fn split_addr(s: &str) -> (String, u16) {
    match s.rfind(':') {
        Some(i) => (s[..i].to_string(), s[i + 1..].parse().unwrap_or(0)),
        None => (s.to_string(), 0),
    }
}

/// `lsof -iTCP -sTCP:LISTEN -nP`: `COMMAND PID USER FD TYPE DEVICE SIZE/OFF NODE NAME (LISTEN)`.
pub fn parse_lsof(out: &str) -> Vec<PortEntry> {
    let mut rows = Vec::new();
    for line in out.lines() {
        if line.starts_with("COMMAND") {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 9 || !matches!(parts[7], "TCP" | "IPv4" | "IPv6") {
            continue;
        }
        let (address, port) = split_addr(parts[8]);
        if port == 0 {
            continue;
        }
        rows.push(PortEntry {
            port,
            protocol: if parts[4] == "IPv6" { "tcp6" } else { protocol_of(&address) },
            address,
            pid: parts[1].parse().unwrap_or(0),
            // lsof escapes spaces in command names as `\x20`.
            process_name: parts[0].replace("\\x20", " "),
        });
    }
    rows
}

/// `ss -tlnp`: `State Recv-Q Send-Q Local:Port Peer:Port Process` (`users:(("java",pid=42,fd=7))`).
pub fn parse_ss(out: &str) -> Vec<PortEntry> {
    let mut rows = Vec::new();
    for line in out.lines().filter(|l| l.starts_with("LISTEN")) {
        let parts: Vec<&str> = line.split_whitespace().collect();
        let Some(local) = parts.get(3) else { continue };
        let (address, port) = split_addr(local);
        if port == 0 {
            continue;
        }
        let info = parts.get(5..).map(|p| p.join(" ")).unwrap_or_default();
        let pid = info
            .split("pid=")
            .nth(1)
            .and_then(|s| s.split(|c: char| !c.is_ascii_digit()).next())
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let process_name = info.split("((\"").nth(1).and_then(|s| s.split('"').next()).unwrap_or("").to_string();
        rows.push(PortEntry { port, protocol: protocol_of(&address), address, pid, process_name });
    }
    rows
}

/// `netstat -tlnp` (Linux): `Proto Recv-Q Send-Q Local Foreign State PID/Program`.
pub fn parse_linux_netstat(out: &str) -> Vec<PortEntry> {
    let mut rows = Vec::new();
    for line in out.lines().filter(|l| l.starts_with("tcp")) {
        let parts: Vec<&str> = line.split_whitespace().collect();
        let Some(local) = parts.get(3) else { continue };
        let (address, port) = split_addr(local);
        if port == 0 {
            continue;
        }
        let (pid, name) = parts.get(6).and_then(|s| s.split_once('/')).unwrap_or(("", ""));
        rows.push(PortEntry {
            port,
            address,
            pid: pid.parse().unwrap_or(0),
            process_name: name.to_string(),
            protocol: if parts[0].contains('6') { "tcp6" } else { "tcp" },
        });
    }
    rows
}

/// `netstat -ano` (Windows) and `tasklist /FO CSV /NH` (PID → image name).
pub fn parse_windows(netstat: &str, tasklist: &str) -> Vec<PortEntry> {
    let names: std::collections::HashMap<u32, String> = tasklist
        .lines()
        .filter_map(|l| {
            let mut cols = l.trim().split("\",\"");
            let name = cols.next()?.trim_start_matches('"').to_string();
            let pid = cols.next()?.trim_end_matches('"').parse().ok()?;
            Some((pid, name))
        })
        .collect();
    let mut rows = Vec::new();
    for line in netstat.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 5 || !parts[0].eq_ignore_ascii_case("TCP") || !parts[3].eq_ignore_ascii_case("LISTENING") {
            continue;
        }
        let (address, port) = split_addr(parts[1]);
        if port == 0 {
            continue;
        }
        let pid = parts[4].parse().unwrap_or(0);
        rows.push(PortEntry {
            port,
            protocol: protocol_of(&address),
            address,
            pid,
            process_name: names.get(&pid).cloned().unwrap_or_default(),
        });
    }
    rows
}

/// The same socket listed twice (lsof lists one per file descriptor) shows once.
fn dedup(mut rows: Vec<PortEntry>) -> Vec<PortEntry> {
    rows.sort_by(|a, b| (a.port, &a.address, a.pid).cmp(&(b.port, &b.address, b.pid)));
    rows.dedup();
    rows
}

// ---- scanning and killing ----

/// Every listening TCP port. `Err` only when the shell could not run (capability missing).
pub fn scan(project: &Project) -> Result<Vec<PortEntry>, Error> {
    let p = platform::current();
    let rows = match p {
        Platform::Windows => {
            let net = probe::run_script(project, "netstat -ano")?;
            let tasks = probe::run_script(project, "tasklist /FO CSV /NH").map(|o| o.stdout).unwrap_or_default();
            parse_windows(&net.stdout, &tasks)
        }
        Platform::Mac => parse_lsof(&probe::run_script(project, "lsof -iTCP -sTCP:LISTEN -nP 2>/dev/null")?.stdout),
        Platform::Linux => {
            let ss = probe::run_script(project, "ss -tlnp 2>/dev/null")?;
            if ss.status == Some(0) {
                parse_ss(&ss.stdout)
            } else {
                parse_linux_netstat(&probe::run_script(project, "netstat -tlnp 2>/dev/null")?.stdout)
            }
        }
    };
    Ok(dedup(rows))
}

/// The script that ends `pids` (SIGTERM; `taskkill /F` on Windows) and waits up to `wait_ms` for
/// them to exit. Exit status 0: all gone.
pub fn kill_script(p: Platform, pids: &[u32], wait_ms: u32) -> String {
    let list = pids.iter().map(u32::to_string).collect::<Vec<_>>();
    if p.is_windows() {
        let kills = list.iter().map(|pid| format!("taskkill /F /PID {pid} | Out-Null")).collect::<Vec<_>>().join("; ");
        format!(
            "{kills}; Wait-Process -Id {} -Timeout {} -ErrorAction SilentlyContinue; exit 0",
            list.join(","),
            wait_ms.div_ceil(1000).max(1)
        )
    } else {
        let all = list.join(" ");
        let tries = (wait_ms / 100).max(1);
        format!(
            "kill -TERM {all} 2>/dev/null; i=0; while [ $i -lt {tries} ]; do alive=0; for p in {all}; do kill -0 $p 2>/dev/null && alive=1; done; [ $alive = 0 ] && exit 0; sleep 0.1; i=$((i+1)); done; exit 1"
        )
    }
}

/// Ends `pids`, waiting up to `wait_ms` for them to exit. `Err` with the shell's message when a
/// process could not be signalled (another user's, say).
pub fn kill(project: &Project, pids: &[u32], wait_ms: u32) -> Result<bool, String> {
    let pids: Vec<u32> = pids.iter().copied().filter(|p| *p > 0).collect();
    if pids.is_empty() {
        return Ok(true);
    }
    let out = probe::run_script(project, &kill_script(platform::current(), &pids, wait_ms)).map_err(|e| e.to_string())?;
    Ok(out.status == Some(0))
}

// ---- the ports of a configuration ----

/// `prefix=N` or `prefix N` in `text` (`scanForPort`).
fn port_after(text: &str, prefix: &str) -> Option<u16> {
    let mut rest = text;
    while let Some(i) = rest.find(prefix) {
        let after = &rest[i + prefix.len()..];
        if let Some(tail) = after.strip_prefix('=').or_else(|| after.strip_prefix(' ')) {
            let digits: String = tail.chars().take_while(char::is_ascii_digit).collect();
            if let Ok(n) = digits.parse::<u16>() {
                return Some(n);
            }
        }
        rest = after;
    }
    None
}

fn env_port(cfg: &RunConfig, key: &str) -> Option<u16> {
    cfg.env().into_iter().find(|(k, _)| k == key).and_then(|(_, v)| v.trim().parse().ok())
}

fn opt_port(cfg: &RunConfig, key: &str) -> Option<u16> {
    cfg.opt_u32(key).and_then(|n| u16::try_from(n).ok())
}

/// The ports the user declared for `cfg` (`inferConfigPortsDetailed().explicit`): the `port`
/// field, `--port` / `server.port` / `quarkus.http.port` in the arguments or environment, Tomcat's
/// HTTP port, and debug ports. Framework defaults are not guessed: a wrong guess would mark an
/// unrelated process as the configuration's.
pub fn declared_ports(cfg: &RunConfig) -> Vec<u16> {
    let mut out: Vec<u16> = cfg.port().into_iter().collect();
    let (args, vm) = (cfg.program_args(), cfg.vm_args());
    match cfg.kind() {
        "npm" => out.extend(port_after(args, "--port")),
        "spring-boot" => {
            out.extend(
                port_after(args, "--server.port")
                    .or_else(|| port_after(vm, "-Dserver.port"))
                    .or_else(|| env_port(cfg, "server.port"))
                    .or_else(|| env_port(cfg, "SERVER_PORT")),
            );
            if matches!(cfg.opt_str("launchMode"), "gradle" | "maven") {
                out.extend(opt_port(cfg, "debugPort"));
            }
        }
        "tomcat" => {
            out.extend(opt_port(cfg, "httpPort"));
            out.extend(opt_port(cfg, "debugPort"));
        }
        "quarkus" => {
            out.extend(port_after(args, "-Dquarkus.http.port").or_else(|| port_after(vm, "-Dquarkus.http.port")));
            out.extend(opt_port(cfg, "debugPort"));
        }
        "java" => out.extend(opt_port(cfg, "debugPort")),
        _ => {}
    }
    let mut seen = Vec::new();
    for p in out.into_iter().filter(|p| *p > 0) {
        if !seen.contains(&p) {
            seen.push(p);
        }
    }
    seen
}

/// The ports `cfg` is expected to bind when it runs (`resolveExpectedPorts`): [`declared_ports`]
/// plus the port the project files declare (Spring Boot `application.*`, Quarkus
/// `application.*`, the npm script / framework). Empty: nothing to check.
pub fn expected_ports(project: &Project, cfg: &RunConfig) -> Vec<u16> {
    use crate::adapters::java_shared::fs::Fs;
    let mut ports = declared_ports(cfg);
    let detected = match cfg.kind() {
        "spring-boot" => {
            let fs = Fs::new(project);
            let profiles = Some(cfg.opt_str("profiles")).filter(|s| !s.is_empty());
            crate::adapters::spring_boot::detect::detect_spring_boot_port(&fs, &fs.abs(cfg.project_path()), profiles)
        }
        "quarkus" => {
            let fs = Fs::new(project);
            let profile = Some(cfg.opt_str("profile")).filter(|s| !s.is_empty());
            crate::adapters::quarkus::detect::detect_quarkus_port(&fs, &fs.abs(cfg.project_path()), profile)
        }
        "npm" => crate::adapters::npm::framework::detect_npm_port(project, cfg.project_path(), cfg.opt_str("scriptName")),
        _ => None,
    };
    if let Some(p) = detected.and_then(|p| u16::try_from(p).ok()).filter(|p| *p > 0) {
        if !ports.contains(&p) {
            ports.push(p);
        }
    }
    ports
}

#[cfg(test)]
mod tests;
