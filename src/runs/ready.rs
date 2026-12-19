//! Output patterns that tell when a run is ready, failed or rebuilding.
//! Port of `src/services/readyPatterns.ts`; JS flags `i`/`m` become `(?i)`/`(?m)`.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use crate::model::RunConfig;

/// The kinds that have patterns of some sort (every other kind has none).
const KINDS: [&str; 10] = ["spring-boot", "tomcat", "quarkus", "go", "npm", "python", "http-request", "java", "maven-goal", "gradle-task"];

/// Each set is compiled once per plugin instance (the run-output hot path reads them per chunk).
fn cached(table: &'static LazyLock<HashMap<&'static str, Vec<Regex>>>, kind: &str) -> &'static [Regex] {
    table.get(kind).map_or(&[], Vec::as_slice)
}

static READY: LazyLock<HashMap<&'static str, Vec<Regex>>> = LazyLock::new(|| KINDS.iter().map(|k| (*k, build_ready(k))).collect());
static FAILURE: LazyLock<HashMap<&'static str, Vec<Regex>>> = LazyLock::new(|| KINDS.iter().map(|k| (*k, build_failure(k))).collect());
static REBUILD: LazyLock<HashMap<&'static str, Vec<Regex>>> = LazyLock::new(|| KINDS.iter().map(|k| (*k, build_rebuild(k))).collect());

fn compile(sources: &[&str]) -> Vec<Regex> {
    sources.iter().map(|s| Regex::new(s).expect("built-in pattern")).collect()
}

/// `BUILD FAILED` / `BUILD FAILURE` end a Gradle or Maven build that bailed before the app started.
const BUILD_TOOL_FAILURES: [&str; 2] = [r"(?m)^BUILD FAILED\b", r"(?m)^BUILD FAILURE\b"];

fn with_build_failures(own: &[&str]) -> Vec<Regex> {
    let mut all: Vec<&str> = own.to_vec();
    all.extend(BUILD_TOOL_FAILURES);
    compile(&all)
}

/// Patterns whose first match signals that the app finished starting. Types without a universal
/// marker (java, maven-goal, gradle-task, custom-command, ...) have none.
pub fn ready_for(kind: &str) -> &'static [Regex] {
    cached(&READY, kind)
}

fn build_ready(kind: &str) -> Vec<Regex> {
    match kind {
        "spring-boot" => compile(&[
            r"Started [\w$.]+ in [\d.]+ seconds",
            r"Tomcat started on port\s*(?:\(s?\))?:?\s*\d+",
            r"Netty started on port \d+",
            r"Jetty started on port \d+",
            r"Undertow started .* on port\s*\d+",
        ]),
        "tomcat" => compile(&[
            r"Server startup in \[?\d+\]? (ms|milliseconds)",
            r"Started [\w$.]+ in [\d.]+ seconds",
        ]),
        "quarkus" => compile(&[
            r"Listening on:\s*https?://",
            r"Profile \w+ activated\. Live Coding activated",
        ]),
        "go" => compile(&[
            r"(?i)listening on .*:\d+",
            r"(?i)server (is )?(running|listening|started) on",
            r"(?i)Listening and serving (HTTP|HTTPS) on",
            r"(?i)http server started on",
            r"(?i)Listening on [\d.:]+:\d+",
            r"(?i)grpc server (listening|started)",
            r"(?i)running on https?://",
            r"(?m)^ok\s+\S+\s+[\d.]+s",
        ]),
        "npm" => compile(&[
            r"Compiled successfully",
            r"Application bundle generation complete",
            r"Angular Live Development Server is listening",
            r"(?i)ready in \d+\s*(ms|milliseconds)",
            r"Local:\s+https?://[^\s]+",
            r"(?i)webpack [\d.]+ compiled successfully",
            r"(?i)compiled successfully in \d+\s*ms",
            // webpack / Rspack's own summary, e.g. Docusaurus: `client (Rspack 1.7.12) compiled successfully`.
            r"(?i)\((?:webpack|rspack) [\w.-]+\) compiled successfully",
            r"(?i)\brspack [\w.-]* ?compiled successfully",
            r"(?i)running at:? https?://",
            r"(?i)ready - started server on",
            r"Ready in \d+(\.\d+)?\s*(ms|s)",
            r"(?i)server (is )?(running|listening) on",
            r"(?i)listening (on )?(port |:)\d+",
            r"(?i)listening on https?://",
            r"(?i)running on https?://",
        ]),
        "python" => compile(&[
            r"(?i)\* Running on https?://",
            r"(?i)Starting development server at https?://",
            r"(?i)Quit the server with CONTROL-C",
            r"(?i)Uvicorn running on https?://",
            r"(?i)Application startup complete",
            r"(?i)Listening at: https?://",
            r"(?i)Listening on https?://",
            r"(?i)celery@\S+ ready",
            r"(?i)server (is )?(running|listening) on",
            r"(?i)listening (on )?(port |:)\d+",
            r"(?i)running on https?://",
        ]),
        // curl -i: the response's status line.
        "http-request" => compile(&[r"(?m)^HTTP/\d(?:\.\d)?\s+\d{3}\b"]),
        _ => Vec::new(),
    }
}

static HTTP_STATUS_LINE: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| Regex::new(r"^HTTP/\d(?:\.\d)?\s+(\d{3})\b").expect("built-in pattern"));

/// Reads curl's `-i` output line by line (complete lines of `text` only): a status line starts a
/// header block, the blank line ends it. 1xx and 3xx answers leave the next hop (`-L`) open; the
/// first other answer is final and `true` is returned: nothing later (the body) is read.
pub fn scan_http(text: &str, status: &mut Option<u16>, in_headers: &mut bool) -> bool {
    let mut lines = text.split('\n').collect::<Vec<_>>();
    lines.pop(); // the partial line stays in the carried tail
    for line in lines {
        let line = line.trim_end_matches('\r');
        if !*in_headers {
            if let Some(c) = HTTP_STATUS_LINE.captures(line) {
                *status = c[1].parse().ok();
                *in_headers = true;
            }
        } else if line.is_empty() {
            *in_headers = false;
            if status.is_some_and(|s| !(100..200).contains(&s) && !(300..400).contains(&s)) {
                return true;
            }
        }
    }
    false
}

/// Patterns whose first match signals that startup failed.
pub fn failure_for(kind: &str) -> &'static [Regex] {
    cached(&FAILURE, kind)
}

fn build_failure(kind: &str) -> Vec<Regex> {
    match kind {
        "spring-boot" => with_build_failures(&[
            r"APPLICATION FAILED TO START",
            r"Application run failed",
            r"Error starting ApplicationContext",
            r"Web server failed to start",
        ]),
        "tomcat" => with_build_failures(&[
            r"A child container failed during start",
            r"Context \[[^\]]*\] startup failed due to previous errors",
            r"Error deploying web application",
            r"Failed to initialize (?:connector|end ?point)",
            r"java\.net\.BindException",
        ]),
        "quarkus" => with_build_failures(&[r"(?i)Failed to start (?:application|quarkus)", r"Port \d+ is already in use"]),
        "java" => with_build_failures(&[
            r#"Exception in thread "[^"]+" "#,
            r"Error: Could not find or load main class",
            r"Error: Main method not found",
            r"java\.lang\.NoClassDefFoundError",
        ]),
        "maven-goal" | "gradle-task" => with_build_failures(&[]),
        "npm" => compile(&[
            r"Application bundle generation failed",
            r"Failed to compile\.",
            r"(?i)webpack [\w.]+ compiled with \d+ errors?",
            r"npm ERR!",
            r"Error: listen EADDRINUSE",
        ]),
        "go" => compile(&[
            r"(?m)^#\s+\S",
            r"(?m)^goroutine \d+ \[",
            r"(?m)^panic:",
            r"(?m)^FAIL\s+\S+",
            r"(?i)listen tcp.*address already in use",
            r"(?i)bind: address already in use",
            r"no Go files in",
            r"cannot find package",
            r"build constraints exclude all Go files",
            r"no required module provides",
            r"(?im)^build failed\b",
        ]),
        "python" => compile(&[
            r"(?m)^Traceback \(most recent call last\):",
            r"(?m)^ModuleNotFoundError:",
            r"(?m)^ImportError:",
            r"Address already in use",
            r"OSError: \[Errno 98\]",
            r"(?i)That port is already in use",
            r"(?m)^Error: (While importing|Could not (?:import|locate))",
            r"(?i)Application startup failed",
            r"\[ERROR\] (?:Worker .* was sent|Connection in use)",
            r"(?i)consumer: Cannot connect to ",
        ]),
        _ => Vec::new(),
    }
}

/// Patterns signalling that a running dev server recompiles after a file change (npm only).
pub fn rebuild_for(kind: &str) -> &'static [Regex] {
    cached(&REBUILD, kind)
}

fn build_rebuild(kind: &str) -> Vec<Regex> {
    match kind {
        "npm" => compile(&[
            r"(?i)Changes detected\.?\s*Rebuilding",
            r"(?mi)^\s*Rebuilding\.\.\.",
            r"(?m)^\s*Compiling\.\.\.",
            r"(?i)webpack is watching the files",
            r"(?i)\[vite\] (page reload|hmr update)",
            r"(?i)\[vite\] restarting server",
            r"(?im)^\s*(wait|event)\s+-\s+(compiling|compiled)",
            r"(?im)^\s*- event compiled",
            r"(?m)^\s*Compiling\.\.\. ?$",
            r"(?i)hmr update",
            r"(?i)rebuilding\b",
            r"(?i)\[nodemon\] restarting due to changes",
            r"(?i)\[nodemon\] starting",
            r"(?i)ts-node-dev\b.*(restarting|compilation)",
        ]),
        _ => Vec::new(),
    }
}

pub fn ready_patterns(cfg: &RunConfig) -> &'static [Regex] {
    ready_for(cfg.kind())
}

pub fn failure_patterns(cfg: &RunConfig) -> &'static [Regex] {
    failure_for(cfg.kind())
}

pub fn rebuild_patterns(cfg: &RunConfig) -> &'static [Regex] {
    rebuild_for(cfg.kind())
}

static ANSI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[@-Z\\-_])").expect("built-in pattern"));

/// True when any pattern matches `text`. Colour and cursor escapes (dev servers colour their
/// output) are ignored: `\x1b[32mCompiled\x1b[39m successfully` reads as `Compiled successfully`.
pub fn signals(text: &str, patterns: &[Regex]) -> bool {
    let text = if text.contains('\x1b') { ANSI.replace_all(text, "") } else { std::borrow::Cow::Borrowed(text) };
    patterns.iter().any(|p| p.is_match(&text))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready(kind: &str, text: &str) -> bool {
        signals(text, &ready_for(kind))
    }
    fn fail(kind: &str, text: &str) -> bool {
        signals(text, &failure_for(kind))
    }
    fn rebuild(text: &str) -> bool {
        signals(text, &rebuild_for("npm"))
    }

    /// I3: the sets are compiled once per kind, not per output chunk.
    #[test]
    fn pattern_sets_are_compiled_once() {
        for kind in ["npm", "spring-boot", "python", "http-request"] {
            assert_eq!(ready_for(kind).as_ptr(), ready_for(kind).as_ptr(), "{kind}");
        }
        assert_eq!(failure_for("java").as_ptr(), failure_for("java").as_ptr());
        assert_eq!(rebuild_for("npm").as_ptr(), rebuild_for("npm").as_ptr());
    }

    #[test]
    fn every_kind_with_patterns_is_cached() {
        for kind in crate::adapters::registry().iter().map(|a| a.kind()) {
            let any = !build_ready(kind).is_empty() || !build_failure(kind).is_empty() || !build_rebuild(kind).is_empty();
            assert_eq!(any, KINDS.contains(&kind), "{kind}");
        }
    }

    #[test]
    fn spring_boot_ready() {
        assert!(ready("spring-boot", "Started DdsSWebApiApplication in 8.123 seconds"));
        assert!(ready("spring-boot", "Tomcat started on port: 8181 (http)"));
        assert!(ready("spring-boot", "Tomcat started on port 8080"));
        assert!(ready("spring-boot", "Tomcat started on port(s): 8080 (http)"));
        assert!(ready("spring-boot", "Netty started on port 8080"));
        assert!(!ready("spring-boot", "INFO  Starting Tomcat"));
        assert!(!ready("spring-boot", "DEBUG  Creating bean"));
    }

    #[test]
    fn tomcat_ready() {
        assert!(ready("tomcat", "INFO  Server startup in [4224] milliseconds"));
        assert!(ready("tomcat", "Server startup in 1234 ms"));
    }

    #[test]
    fn npm_ready() {
        assert!(ready("npm", "✔ Compiled successfully."));
        assert!(ready("npm", "  VITE v5.0.0  ready in 324 ms"));
        assert!(ready("npm", "webpack 5.89.0 compiled successfully in 2.3s"));
        assert!(ready("npm", "Server listening on port 3000"));
        assert!(ready("npm", "App is running on http://localhost:3000"));
        assert!(ready("npm", "TARDIS mock listening on http://127.0.0.1:9191"));
        // Docusaurus on Rspack (webpackbar's summary, then the infrastructure logger's line).
        assert!(ready("npm", "Client\n  ██████████ (100%) emitting after emit\n\n  client (Rspack 1.7.12) compiled successfully\n"));
        assert!(ready("npm", "\u{1b}[32m✔\u{1b}[39m Client\n  \u{1b}[32mCompiled\u{1b}[39m successfully in 2.1s"));
        assert!(ready("npm", "[SUCCESS] Docusaurus website is running at: http://localhost:3000/"));
        assert!(ready("npm", "Rspack compiled successfully"));
    }

    #[test]
    fn http_request_status_line() {
        assert!(ready("http-request", "HTTP/1.1 200 OK\r\n"));
        assert!(ready("http-request", "x\nHTTP/2 404 \n"));
        assert!(!ready("http-request", "see HTTP/1.1 200 here"));
        let scan = |t: &str| {
            let (mut st, mut inh) = (None, false);
            let fin = scan_http(t, &mut st, &mut inh);
            (st, fin)
        };
        assert_eq!(scan("HTTP/1.1 301 Moved\nLocation: /\n\nHTTP/2 204\n\nHTTP/1.1 404 body\n"), (Some(204), true));
        assert_eq!(scan("HTTP/1.1 100 Continue\n\nHTTP/1.1 200 OK\r\nA: b\r\n\r\n"), (Some(200), true));
        assert_eq!(scan("HTTP/1.1 200 OK\nA: b\n"), (Some(200), false), "headers not finished");
        assert_eq!(scan("no status\n"), (None, false));
        assert_eq!(scan("HTTP/1.1 200 OK"), (None, false), "partial line waits");
    }

    #[test]
    fn unknown_and_java_have_no_ready_patterns() {
        assert!(ready_for("unknown").is_empty());
        assert!(!ready("unknown", "anything"));
        assert!(ready_for("java").is_empty());
        assert!(!ready("java", "Hello, world!"));
        assert!(ready_for("custom-command").is_empty() && failure_for("custom-command").is_empty());
        assert!(ready_for("maven-goal").is_empty() && ready_for("gradle-task").is_empty());
    }

    #[test]
    fn quarkus_ready_and_noise() {
        assert!(ready("quarkus", "__  ____  __  _____   ___  __ ____  ______\nListening on: http://0.0.0.0:8080"));
        assert!(ready("quarkus", "Listening on:  http://localhost:8080"));
        assert!(ready("quarkus", "Profile dev activated. Live Coding activated."));
        assert!(!ready("quarkus", "> Task :compileJava"));
        assert!(!ready("quarkus", "[INFO] BUILD SUCCESS"));
    }

    #[test]
    fn go_and_python_ready() {
        assert!(ready("go", "Listening and serving HTTP on :8080"));
        assert!(ready("go", "ok  \tgithub.com/foo/bar\t0.123s"));
        assert!(ready("python", " * Running on http://127.0.0.1:5000"));
        assert!(ready("python", "celery@host ready."));
    }

    #[test]
    fn spring_boot_failure() {
        let k = "spring-boot";
        assert!(fail(k, "***************************\nAPPLICATION FAILED TO START\n***************************"));
        assert!(fail(k, "Web server failed to start. Port 8080 was already in use."));
        assert!(fail(k, "BUILD FAILED in 3s"));
        assert!(!fail(k, "INFO  Started DdsSWebApiApplication in 8.1 seconds"));
        assert!(!fail(k, "BUILD SUCCESSFUL in 4s"));
    }

    #[test]
    fn tomcat_failure() {
        assert!(fail("tomcat", "Caused by: java.net.BindException: Address already in use"));
        assert!(fail("tomcat", "Context [/api] startup failed due to previous errors"));
    }

    #[test]
    fn npm_failure() {
        assert!(fail("npm", "✘ Application bundle generation failed. [2.345 seconds]"));
        assert!(fail("npm", "Error: listen EADDRINUSE: address already in use :::3000"));
        assert!(fail("npm", "npm ERR! Missing script: \"stort\""));
        assert!(!fail("npm", "✔ Compiled successfully."));
    }

    #[test]
    fn unknown_failure_empty() {
        assert!(failure_for("unknown").is_empty());
    }

    #[test]
    fn quarkus_failure() {
        assert!(fail("quarkus", "ERROR [io.quarkus] Failed to start application"));
        assert!(fail("quarkus", "Failed to start quarkus: ..."));
        assert!(fail("quarkus", "Port 8080 is already in use"));
        assert!(fail("quarkus", "BUILD FAILED in 4s"));
    }

    #[test]
    fn java_failure() {
        assert!(fail("java", "Exception in thread \"main\" java.lang.NullPointerException"));
        assert!(fail("java", "Exception in thread \"pool-1-thread-2\" java.lang.IllegalArgumentException"));
        assert!(fail("java", "Error: Could not find or load main class com.example.App"));
        assert!(fail("java", "Caused by: java.lang.NoClassDefFoundError: com/foo/Bar"));
        assert!(fail("java", "BUILD FAILED in 3s"));
    }

    #[test]
    fn build_tool_failures_only() {
        assert!(fail("maven-goal", "BUILD FAILURE"));
        assert!(!fail("maven-goal", "Build succeeded"));
        assert!(fail("gradle-task", "BUILD FAILED in 2s"));
        assert!(ready_for("maven-goal").is_empty());
    }

    #[test]
    fn go_and_python_failure() {
        assert!(fail("go", "panic: runtime error"));
        assert!(fail("go", "FAIL\tgithub.com/foo/bar\t0.123s"));
        assert!(fail("python", "Traceback (most recent call last):"));
    }

    #[test]
    fn rebuild_angular_webpack_vite() {
        assert!(rebuild("Changes detected. Rebuilding..."));
        assert!(rebuild("Rebuilding..."));
        assert!(rebuild("Compiling..."));
        assert!(rebuild("webpack is watching the files…"));
        assert!(rebuild("[vite] page reload src/App.tsx"));
        assert!(rebuild("[vite] hmr update /src/App.tsx"));
        assert!(rebuild("[vite] restarting server..."));
    }

    #[test]
    fn rebuild_next_nodemon() {
        assert!(rebuild("wait  - compiling /page (client and server)"));
        assert!(rebuild("event - compiled client and server successfully in 1.2s"));
        assert!(rebuild("[nodemon] restarting due to changes..."));
        assert!(rebuild("[nodemon] starting `node dist/app.js`"));
        assert!(rebuild("[INFO] ts-node-dev ver. 2.0.0 restarting compilation"));
    }

    #[test]
    fn non_npm_has_no_rebuild_patterns() {
        for k in ["spring-boot", "java", "quarkus", "tomcat", "unknown"] {
            assert!(rebuild_for(k).is_empty(), "{k}");
        }
    }

    #[test]
    fn rebuild_no_false_positive_on_ready_lines() {
        assert!(!rebuild("✔ Compiled successfully."));
        assert!(!rebuild("Application bundle generation complete."));
    }

    #[test]
    fn config_wrappers_use_the_kind() {
        let cfg = crate::model::RunConfig::from_value(serde_json::json!({"id":"a","name":"a","type":"npm","typeOptions":{}})).unwrap();
        assert!(signals("ready in 3 ms", &ready_patterns(&cfg)));
        assert!(signals("npm ERR! x", &failure_patterns(&cfg)));
        assert!(signals("Compiling...", &rebuild_patterns(&cfg)));
    }
}
