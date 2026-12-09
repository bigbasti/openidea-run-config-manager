//! Project-file detection of `detectSpringBoot.ts`, `findBuildRoot.ts`, `detectDevTools.ts`,
//! `detectCustomLogback.ts`, `readServerPort.ts`, `suggestClasspath.ts` and the Spring Boot part of
//! `services/detectProjectPort.ts`.
//!
//! Paths are absolute (the TS code works on `fsPath`s). Inside the project they are read through
//! `Project`; ancestors above the project root (a Maven reactor or Gradle root the project is a
//! module of) through `probe`, i.e. the platform shell.

use std::sync::LazyLock;

use regex::Regex;

pub use crate::adapters::java_shared::fs::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpringBootInfo {
    pub build_tool: BuildTool,
    pub has_spring_boot_application: bool,
}


fn re(s: &str) -> Regex {
    Regex::new(s).expect("valid regex")
}

static SPRING_BUILD: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)spring-boot-starter|spring-boot-maven-plugin|org\.springframework\.boot"));

/// `readSpringBootInfo`: `None` when the folder is no Maven / Gradle build at all.
pub fn read_spring_boot_info(fs: &Fs, folder: &str) -> Option<SpringBootInfo> {
    let has_pom = fs.exists(&fs.child(folder, "pom.xml"));
    let has_kts = fs.exists(&fs.child(folder, "build.gradle.kts"));
    let has_gradle = fs.exists(&fs.child(folder, "build.gradle")) || has_kts;
    if !has_pom && !has_gradle {
        return None;
    }
    let build_tool = if has_pom { BuildTool::Maven } else { BuildTool::Gradle };
    let build_file = if has_pom {
        "pom.xml"
    } else if has_kts {
        "build.gradle.kts"
    } else {
        "build.gradle"
    };
    let text = fs.read_in(folder, build_file).unwrap_or_default();
    let has_spring_boot_application = SPRING_BUILD.is_match(&text) || find_spring_boot_annotation(fs, folder);
    Some(SpringBootInfo { build_tool, has_spring_boot_application })
}

/// `findSpringBootAnnotation`: `.java` / `.kt` files at most three directories below
/// `src/main/java` or `src/main/kotlin` mention `@SpringBootApplication`.
fn find_spring_boot_annotation(fs: &Fs, folder: &str) -> bool {
    for src in ["src/main/java", "src/main/kotlin"] {
        let root = fs.child(folder, src);
        for rel in fs.find(&root, "**", 5000) {
            if rel.split('/').count() > 4 || !(rel.ends_with(".java") || rel.ends_with(".kt")) {
                continue;
            }
            if fs.read(&fs.child(&root, &rel)).is_some_and(|t| t.contains("@SpringBootApplication")) {
                return true;
            }
        }
    }
    false
}

static POM_DEVTOOLS: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)<artifactId>\s*spring-boot-devtools\s*</artifactId>"));

/// `hasSpringBootDevTools`: the build file declares `spring-boot-devtools`.
pub fn has_spring_boot_devtools(fs: &Fs, folder: &str) -> bool {
    for name in ["build.gradle", "build.gradle.kts"] {
        if fs.read_in(folder, name).is_some_and(|t| t.contains("spring-boot-devtools")) {
            return true;
        }
    }
    fs.read_in(folder, "pom.xml").is_some_and(|t| POM_DEVTOOLS.is_match(&t))
}

static LOGBACK_PATTERN: LazyLock<Regex> = LazyLock::new(|| re(r"(?is)<pattern\b[^>]*>.*?</pattern>"));
static LOG4J_PATTERN: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)<PatternLayout\b[^>]*\bpattern\s*="));

/// `hasCustomLogback`: a Logback / Log4j2 config of the module declares its own console pattern.
pub fn has_custom_logback(fs: &Fs, folder: &str) -> bool {
    ["logback-spring.xml", "logback.xml", "log4j2.xml", "log4j2-spring.xml"].iter().any(|name| {
        fs.read_in(folder, &format!("src/main/resources/{name}"))
            .is_some_and(|t| !t.is_empty() && (LOGBACK_PATTERN.is_match(&t) || LOG4J_PATTERN.is_match(&t)))
    })
}

fn profile_list(profiles: &str) -> Vec<&str> {
    profiles.split(',').map(str::trim).filter(|p| !p.is_empty()).collect()
}

static PROP_PORT: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^\s*server\.port\s*[=:]\s*(\d+)\s*$"));
static YAML_SERVER: LazyLock<Regex> = LazyLock::new(|| re(r"^server:\s*$"));
static YAML_NESTED_PORT: LazyLock<Regex> = LazyLock::new(|| re(r"^\s+port:\s*(\d+)\s*$"));
static YAML_FLAT_PORT: LazyLock<Regex> = LazyLock::new(|| re(r"^server\.port:\s*(\d+)\s*$"));

/// `extractServerPort` of `readServerPort.ts`: `server.port` of a properties file, or the
/// `server:` / `  port:` (or flat `server.port:`) form of a YAML file. Placeholders are no port.
fn extract_server_port(text: &str, file: &str) -> Option<u32> {
    if file.ends_with(".properties") {
        return PROP_PORT.captures(&text.replace('\r', "")).and_then(|c| c[1].parse().ok());
    }
    let mut in_server = false;
    for line in text.lines() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if YAML_SERVER.is_match(line) {
            in_server = true;
            continue;
        }
        if in_server {
            if line.starts_with(|c: char| !c.is_whitespace()) {
                in_server = false;
                continue;
            }
            if let Some(c) = YAML_NESTED_PORT.captures(line) {
                return c[1].parse().ok();
            }
        }
        if let Some(c) = YAML_FLAT_PORT.captures(line) {
            return c[1].parse().ok();
        }
    }
    None
}

/// `detectSpringBootPort`: `server.port` of `src/main/resources/application[-<profile>].*` of the
/// folder itself; the last active profile wins, then the plain `application.*`.
pub fn detect_spring_boot_port(fs: &Fs, folder: &str, profiles: Option<&str>) -> Option<u32> {
    let scan = |suffix: &str| {
        ["properties", "yml", "yaml"].iter().find_map(|ext| {
            let name = format!("application{suffix}.{ext}");
            let text = fs.read_in(folder, &format!("src/main/resources/{name}"))?;
            extract_server_port(&text, &name).filter(|p| *p > 0)
        })
    };
    let list = profile_list(profiles.unwrap_or(""));
    list.iter().rev().find_map(|p| scan(&format!("-{p}"))).or_else(|| scan(""))
}

/// `readServerPort`: like [`detect_spring_boot_port`] over every `src/main/resources` of the
/// project (multi-module), at most 8 directories deep.
pub fn read_server_port(fs: &Fs, folder: &str, profiles: &str) -> Option<u32> {
    let dirs = resource_dirs(fs, folder);
    let from = |profile: Option<&str>| -> Option<u32> {
        let names: Vec<String> = match profile {
            Some(p) => ["properties", "yml", "yaml"].iter().map(|e| format!("application-{p}.{e}")).collect(),
            None => ["properties", "yml", "yaml"].iter().map(|e| format!("application.{e}")).collect(),
        };
        dirs.iter().find_map(|dir| names.iter().find_map(|n| extract_server_port(&fs.read_in(dir, n)?, n)))
    };
    profile_list(profiles).iter().rev().find_map(|p| from(Some(p))).or_else(|| from(None))
}

/// Every `<…>/src/main/resources` directory under `folder` (absolute), outside excluded dirs.
fn resource_dirs(fs: &Fs, folder: &str) -> Vec<String> {
    let mut dirs: Vec<String> = Vec::new();
    for rel in fs.find(folder, "**/src/main/resources/*", 10_000) {
        let segs: Vec<&str> = rel.split('/').collect();
        let Some(i) = segs.windows(3).position(|w| w == ["src", "main", "resources"]) else { continue };
        if segs[..i].iter().any(|s| EXCLUDE_DIRS.contains(s)) || i > 8 {
            continue;
        }
        let dir = segs[..i + 3].join("/");
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs.sort();
    dirs.into_iter().map(|d| fs.child(folder, &d)).collect()
}
