//! `findGoMains.ts`: the package directories that hold `package main` with a `func main()`, and
//! the module name of `go.mod`.
//!
//! The TS code walks the directory tree; here the project index lists the `*.go` files (it leaves
//! out what the IDE ignores), which are then filtered with the same skip rules and depth limit.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use regex::Regex;

use crate::adapters::java_shared::fs::Fs;

/// `SCAN_DEPTH`: folders below the project folder that are looked into.
const SCAN_DEPTH: usize = 4;
/// `MAX_FILES` of the TS code: the `.go` files one scan reads.
pub const MAX_READS: usize = 500;
/// Upper bound of the `.go` files the index lists for a scan.
const LIST_LIMIT: u32 = 20_000;

/// The file reads a scan may still make, so a large module cannot spend the slow detection's time
/// before the Go installations are probed.
pub struct ReadBudget(pub usize);

impl ReadBudget {
    pub fn new() -> ReadBudget {
        ReadBudget(MAX_READS)
    }

    /// Takes one read; false when none is left.
    fn take(&mut self) -> bool {
        if self.0 == 0 {
            return false;
        }
        self.0 -= 1;
        true
    }
}

impl Default for ReadBudget {
    fn default() -> Self {
        Self::new()
    }
}

/// Hidden entries, `vendor` and `testdata` are skipped (files and folders alike).
fn skipped(name: &str) -> bool {
    name.starts_with('.') || name == "vendor" || name == "testdata"
}

/// `isMainFile`: both markers, no parsing.
pub fn is_main_file(text: &str) -> bool {
    static PACKAGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s*package\s+main\b").expect("regex"));
    static FUNC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bfunc\s+main\s*\(\s*\)").expect("regex"));
    PACKAGE.is_match(text) && FUNC.is_match(text)
}

/// `findGoMains`: package paths relative to `dir` (`.`, `./cmd/server`), sorted.
pub fn find_go_mains(fs: &Fs, dir: &str, budget: &mut ReadBudget) -> Vec<String> {
    let mut files: Vec<String> = fs
        .find(dir, "**/*.go", LIST_LIMIT)
        .into_iter()
        .filter(|rel| {
            let segs: Vec<&str> = rel.split('/').collect();
            let (name, dirs) = segs.split_last().expect("a path has a segment");
            dirs.len() <= SCAN_DEPTH && !skipped(name) && !name.ends_with("_test.go") && dirs.iter().all(|d| !skipped(d))
        })
        .collect();
    files.sort_by(|a, b| a.split('/').cmp(b.split('/')));
    let mut found: BTreeSet<String> = BTreeSet::new();
    for rel in files {
        if !budget.take() {
            break;
        }
        let pkg = match rel.rsplit_once('/') {
            Some((d, _)) => format!("./{d}"),
            None => ".".to_string(),
        };
        if found.contains(&pkg) {
            continue;
        }
        if fs.read_in(dir, &rel).is_some_and(|text| is_main_file(&text)) {
            found.insert(pkg);
        }
    }
    found.into_iter().collect()
}

/// The first `module <name>` line of `go.mod`.
pub fn module_name(go_mod: &str) -> Option<String> {
    static MODULE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^module\s+(\S+)").expect("regex"));
    MODULE.captures(go_mod).map(|c| c[1].to_string())
}
