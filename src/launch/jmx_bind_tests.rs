//! Regression: the unauthenticated JMX connector the plugin opens listens on loopback only.
//!
//! These start a real JVM with the generated flags and read its listening sockets with `lsof`
//! (macOS, Linux) or `ss` (Linux). Without a JDK (`java` and `jcmd`, from JAVA_HOME or PATH) or
//! either tool they are skipped with a note on stderr; the flags themselves are covered by the unit
//! tests.
//!
//! One listener is allowed off loopback: the JDK's *local* connector, which the JDK starts with
//! every `jmxremote.port` and binds to the wildcard address itself (`LocalRMIServerSocketFactory`).
//! No property changes its bind address; it closes connections from peers that are not on this
//! host in `accept()`, before any JMX traffic (the same connector JConsole / VisualVM attach to).
//! The test identifies it by the port `jcmd <pid> ManagementAgent.status` reports and requires every
//! other listener, the JMX registry and RMI server included, to be on loopback.

use super::*;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const IDLE: &str = "public class Idle { public static void main(String[] a) throws Exception { Thread.sleep(120000); } }\n";

struct Jdk {
    java: PathBuf,
    jcmd: PathBuf,
}

fn runs(program: &Path, arg: &str) -> bool {
    Command::new(program).arg(arg).stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
}

fn jdk() -> Option<Jdk> {
    let from_home = std::env::var_os("JAVA_HOME").map(|h| Path::new(&h).join("bin"));
    let candidates = from_home.into_iter().map(|bin| Jdk { java: bin.join("java"), jcmd: bin.join("jcmd") }).chain([Jdk {
        java: PathBuf::from("java"),
        jcmd: PathBuf::from("jcmd"),
    }]);
    candidates.into_iter().find(|j| runs(&j.java, "-version") && runs(&j.jcmd, "-h"))
}

fn has(tool: &str) -> bool {
    Command::new("sh").args(["-c", &format!("command -v {tool}")]).stdout(Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

struct Jvm(Child);
impl Drop for Jvm {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start(jdk: &Jdk, flags: &[String]) -> Jvm {
    let dir = std::env::temp_dir().join(format!("rcm-jmx-bind-{}-{}", std::process::id(), free_port()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("Idle.java");
    std::fs::write(&src, IDLE).unwrap();
    let child = Command::new(&jdk.java).args(flags).arg(&src).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    Jvm(child)
}

/// The local addresses (`host:port`) the process listens on over TCP.
fn listening(pid: u32) -> Vec<String> {
    if has("lsof") {
        let out = Command::new("lsof").args(["-a", "-nP", "-iTCP", "-sTCP:LISTEN", "-p", &pid.to_string()]).output().unwrap();
        return String::from_utf8_lossy(&out.stdout)
            .lines()
            .skip(1)
            .filter_map(|l| l.split_whitespace().rev().nth(1).map(str::to_string))
            .collect();
    }
    let out = Command::new("ss").args(["-Htlnp"]).output().unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| l.contains(&format!("pid={pid},")))
        .filter_map(|l| l.split_whitespace().nth(3).map(str::to_string))
        .collect()
}

fn port_of(addr: &str) -> Option<u16> {
    addr.rsplit(':').next()?.parse().ok()
}

fn is_loopback(addr: &str) -> bool {
    addr.starts_with("127.0.0.1:") || addr.starts_with("[::1]:") || addr.starts_with("::1:")
}

/// Waits until the JVM listens on `port`, then returns all its listening addresses.
fn listeners_once_up(jvm: &Jvm, port: u16) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let l = listening(jvm.0.id());
        if l.iter().any(|a| port_of(a) == Some(port)) || Instant::now() > deadline {
            return l;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn base64(s: &str) -> Vec<u8> {
    let val = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' | b'-' => Some(62),
        b'/' | b'_' => Some(63),
        _ => None,
    };
    let (mut out, mut acc, mut bits) = (Vec::new(), 0u32, 0);
    for v in s.bytes().filter_map(val) {
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

/// The port of the JDK's local connector: its stub, in the `Connection Type: local` URL of
/// `ManagementAgent.status`, serialises the endpoint as host (UTF) then the port (big-endian i32).
fn local_connector_port(jdk: &Jdk, pid: u32) -> Option<u16> {
    let out = Command::new(&jdk.jcmd).args([&pid.to_string(), "ManagementAgent.status"]).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let local = text.split("Connection Type:").find(|s| s.trim_start().starts_with("local"))?;
    let url = local.lines().find_map(|l| l.trim().strip_prefix("URL").map(|r| r.trim_start_matches([' ', ':']).trim()))?;
    let stub = base64(url.rsplit("/stub/").next()?);
    let host = url.strip_prefix("service:jmx:rmi://")?.split('/').next()?;
    let mut needle = (host.len() as u16).to_be_bytes().to_vec();
    needle.extend_from_slice(host.as_bytes());
    let at = stub.windows(needle.len()).position(|w| w == needle.as_slice())? + needle.len();
    let port = u32::from_be_bytes(stub.get(at..at + 4)?.try_into().ok()?);
    u16::try_from(port).ok()
}

fn prerequisites() -> Option<Jdk> {
    let Some(jdk) = jdk() else {
        eprintln!("skipped: no JDK (java and jcmd) on JAVA_HOME or PATH");
        return None;
    };
    if !has("lsof") && !has("ss") {
        eprintln!("skipped: neither lsof nor ss");
        return None;
    }
    Some(jdk)
}

/// Starts a JVM with `flags`, waits for JMX on `port` and checks that the port is on loopback and
/// that nothing but the JDK's local connector listens anywhere else.
fn assert_loopback_only(jdk: &Jdk, flags: &[String], port: u16) {
    let jvm = start(jdk, flags);
    let l = listeners_once_up(&jvm, port);
    assert!(l.iter().any(|a| port_of(a) == Some(port)), "JMX never listened on {port}: {l:?}");
    let local = local_connector_port(jdk, jvm.0.id()).expect("jcmd reported no local connector");
    let exposed: Vec<&String> = l.iter().filter(|a| !is_loopback(a) && port_of(a) != Some(local)).collect();
    assert!(exposed.is_empty(), "non-loopback listener {exposed:?} (all: {l:?}; JDK local connector :{local})");
}

#[test]
fn monitoring_jmx_listens_on_loopback_only() {
    let Some(jdk) = prerequisites() else { return };

    // Control: without `jmxremote.host` the remote connector listens on every interface, which is
    // what this test must be able to see.
    let port = free_port();
    let unbound: Vec<String> = jmx_flags(port).into_iter().filter(|f| !f.contains("jmxremote.host=")).collect();
    let jvm = start(&jdk, &unbound);
    let l = listeners_once_up(&jvm, port);
    drop(jvm);
    assert!(l.iter().any(|a| port_of(a) == Some(port) && !is_loopback(a)), "control saw no wildcard JMX listener: {l:?}");

    let port = free_port();
    assert_loopback_only(&jdk, &jmx_flags(port), port);
}

#[test]
fn configured_tomcat_jmx_port_listens_on_loopback_only() {
    let Some(jdk) = prerequisites() else { return };
    // The RMI server port is the JVM's choice here; it must be on loopback as well.
    let port = free_port();
    assert_loopback_only(&jdk, &configured_jmx_flags(port.into()), port);
}
