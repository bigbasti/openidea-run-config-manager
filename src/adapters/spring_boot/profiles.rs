//! `findProfiles.ts`: Spring profiles from `<prefix>-<profile>.{properties,yml,yaml}` resource files.
//!
//! Recognised in a `resources` directory: `application-<profile>.*` always; `<prefix>-<profile>.*`
//! when a `<prefix>.*` base file exists or two or more variants share the prefix. Every module's
//! `resources` directory under the folder counts (at most 10 directories deep, build output skipped).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use regex::Regex;

use super::detect::{resources_dirs, Fs};
use crate::probe;

/// Directories listed through the shell as well (files the project index ignores, such as a
/// `.gitignore`d `application-local.yml`).
const MAX_LISTED_DIRS: usize = 32;

static PROFILE_FILE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([^.]+)-([^.]+)\.(properties|yml|yaml)$").expect("regex"));
static BASE_FILE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([^.]+)\.(properties|yml|yaml)$").expect("regex"));

pub fn find_spring_profiles(fs: &Fs, folder: &str) -> Vec<String> {
    let mut found: BTreeSet<String> = BTreeSet::new();
    for (i, (dir, mut files)) in resources_dirs(fs, folder).into_iter().enumerate() {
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
