//! `findProfiles.ts`: Spring profiles from `<prefix>-<profile>.{properties,yml,yaml}` resource files.
//!
//! Recognised in a `resources` directory: `application-<profile>.*` always; `<prefix>-<profile>.*`
//! when a `<prefix>.*` base file exists or two or more variants share the prefix. Every module's
//! `resources` directory under the folder counts (at most 10 directories deep, build output skipped).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use regex::Regex;

use super::detect::{Fs, EXCLUDE_DIRS};
use crate::probe;

const MAX_DEPTH: usize = 10;
/// Directories listed through the shell as well (files the project index ignores, such as a
/// `.gitignore`d `application-local.yml`).
const MAX_LISTED_DIRS: usize = 32;

static PROFILE_FILE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([^.]+)-([^.]+)\.(properties|yml|yaml)$").expect("regex"));
static BASE_FILE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([^.]+)\.(properties|yml|yaml)$").expect("regex"));

/// The `resources` directories under `folder` (relative, `/`) with the files directly inside them.
fn resource_dirs(fs: &Fs, folder: &str) -> BTreeMap<String, BTreeSet<String>> {
    let mut dirs: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for rel in fs.find(folder, "**/resources/*", 20_000) {
        let segs: Vec<&str> = rel.split('/').collect();
        // The walk stops at the first `resources` directory and scans only its direct children.
        let Some(i) = segs.iter().position(|s| *s == "resources") else { continue };
        if i + 2 != segs.len() || i > MAX_DEPTH || segs[..i].iter().any(|s| EXCLUDE_DIRS.contains(s)) {
            continue;
        }
        dirs.entry(segs[..=i].join("/")).or_default().insert(segs[i + 1].to_string());
    }
    dirs
}

pub fn find_spring_profiles(fs: &Fs, folder: &str) -> Vec<String> {
    let mut found: BTreeSet<String> = BTreeSet::new();
    for (i, (dir, mut files)) in resource_dirs(fs, folder).into_iter().enumerate() {
        if i < MAX_LISTED_DIRS {
            files.extend(probe::list_dir(fs.project, &fs.child(folder, &dir)));
        }
        scan_resources(&files, &mut found);
    }
    found.into_iter().collect()
}

fn scan_resources(files: &BTreeSet<String>, out: &mut BTreeSet<String>) {
    let mut base_files: BTreeSet<&str> = BTreeSet::new();
    let mut by_prefix: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for name in files {
        if let Some(c) = BASE_FILE.captures(name) {
            base_files.insert(c.get(1).map_or("", |m| m.as_str()));
        }
        if let Some(c) = PROFILE_FILE.captures(name) {
            let (prefix, profile) = (c.get(1).map_or("", |m| m.as_str()), c.get(2).map_or("", |m| m.as_str()));
            by_prefix.entry(prefix).or_default().insert(profile);
        }
    }
    for (prefix, profiles) in by_prefix {
        let trusted = prefix == "application" || base_files.contains(prefix) || profiles.len() >= 2;
        if trusted {
            out.extend(profiles.into_iter().map(str::to_string));
        }
    }
}
