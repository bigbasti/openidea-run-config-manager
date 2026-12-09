//! `${...}` variable resolution into shell words, plus the argument splitter.
//!
//! Port of `src/utils/resolveVars.ts` and `src/adapters/npm/splitArgs.ts`.
//! Differences by design: where the TS code resolves `${VAR}`/`${env:VAR}` from
//! `process.env`, we yield `Seg::Env(VAR)` (the shell expands it at launch), so
//! there is no "unresolved" list; names that are not valid identifiers stay literal.

use crate::util::platform::Platform;
use crate::util::shell::{Seg, Word};

pub struct VarCtx {
    pub workspace_folder: String,
    pub cwd: String,
    pub platform: Platform,
}

fn valid_name(n: &str) -> bool {
    let mut cs = n.chars();
    matches!(cs.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && cs.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn push_lit(segs: &mut Vec<Seg>, s: &str) {
    if s.is_empty() {
        return;
    }
    if let Some(Seg::Lit(l)) = segs.last_mut() {
        l.push_str(s);
    } else {
        segs.push(Seg::Lit(s.to_string()));
    }
}

pub fn resolve(input: &str, ctx: &VarCtx) -> Word {
    let mut segs: Vec<Seg> = Vec::new();
    let mut rest = input;
    while let Some(start) = rest.find("${") {
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else { break };
        let raw = &after[..end];
        // TS regex needs at least one char in the body.
        if raw.is_empty() {
            push_lit(&mut segs, &rest[..start + 2]);
            rest = after;
            continue;
        }
        let name = raw.trim();
        push_lit(&mut segs, &rest[..start]);
        match name {
            "workspaceFolder" => push_lit(&mut segs, &ctx.workspace_folder),
            "cwd" | "projectPath" => push_lit(&mut segs, &ctx.cwd),
            "userHome" => segs.push(Seg::Env(ctx.platform.home_var().to_string())),
            _ => {
                let var = name.strip_prefix("env:").unwrap_or(name);
                if valid_name(var) {
                    segs.push(Seg::Env(var.to_string()));
                } else {
                    push_lit(&mut segs, &rest[start..start + 2 + end + 1]);
                }
            }
        }
        rest = &after[end + 1..];
    }
    push_lit(&mut segs, rest);
    Word(segs)
}

/// POSIX-ish shell-word splitter: double and single quotes, backslash escapes.
pub fn split_args(input: &str) -> Vec<String> {
    let chars: Vec<char> = input.chars().collect();
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if let Some(q) = quote {
            if c == '\\' && q == '"' && i + 1 < chars.len() {
                i += 1;
                cur.push(chars[i]);
            } else if c == q {
                quote = None;
            } else {
                cur.push(c);
            }
        } else if c == '"' || c == '\'' {
            quote = Some(c);
        } else if c == '\\' && i + 1 < chars.len() {
            i += 1;
            cur.push(chars[i]);
        } else if c.is_whitespace() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(c);
        }
        i += 1;
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

#[cfg(test)]
mod tests {
    //! Ported from `test/resolveVars.test.ts` and the split cases of the adapter tests.
    //! Mapping: TS expectations of a "resolved string" are expressed as the Word rendered
    //! for Mac. TS resolves `${FOO}` / `${env:FOO}` from process.env; here they become
    //! `Seg::Env("FOO")` (expanded by the shell at launch, rendered `"${FOO}"`), and there
    //! is no unresolved list.
    use super::*;

    fn ctx() -> VarCtx {
        VarCtx { workspace_folder: "/ws".into(), cwd: "/ws/api".into(), platform: Platform::Mac }
    }
    fn r(s: &str) -> String {
        resolve(s, &ctx()).render(Platform::Mac)
    }

    #[test]
    fn bare_var_is_env_ref() {
        assert_eq!(r("-D=${FOO}"), "'-D='\"${FOO}\"");
    }

    #[test]
    fn env_prefix_var() {
        assert_eq!(r("-D=${env:FOO}"), "'-D='\"${FOO}\"");
        assert_eq!(resolve("${env:FOO}", &ctx()), Word(vec![Seg::Env("FOO".into())]));
    }

    #[test]
    fn workspace_folder() {
        assert_eq!(r("-cp ${workspaceFolder}/lib"), "'-cp /ws/lib'");
    }

    #[test]
    fn project_path_and_cwd_identical() {
        assert_eq!(r("${projectPath}"), "'/ws/api'");
        assert_eq!(r("${cwd}"), "'/ws/api'");
    }

    #[test]
    fn user_home_is_platform_env() {
        assert_eq!(r("${userHome}/x"), "\"${HOME}\"'/x'");
        let w = VarCtx { platform: Platform::Windows, ..ctx() };
        assert_eq!(resolve("${userHome}", &w).render(Platform::Windows), "$env:USERPROFILE");
    }

    #[test]
    fn multiple_and_mixed() {
        assert_eq!(r("${X}/${X}"), "\"${X}\"'/'\"${X}\"");
        assert_eq!(r("${FOO}-${GONE}-${BAR}"), "\"${FOO}\"'-'\"${GONE}\"'-'\"${BAR}\"");
    }

    #[test]
    fn malformed_stays_literal() {
        assert_eq!(r("${WORKSPACE:-nope}"), "'${WORKSPACE:-nope}'");
        assert_eq!(r("a ${unclosed"), "'a ${unclosed'");
        assert_eq!(r("${}"), "'${}'");
        assert_eq!(r("$HOME"), "'$HOME'");
        assert_eq!(r("${ FOO }"), "\"${FOO}\"");
        assert_eq!(r("${}${FOO}"), "'${}'\"${FOO}\"");
    }

    #[test]
    fn windows_workspace_literal_and_env() {
        let w = VarCtx { workspace_folder: "C:\\work".into(), cwd: "C:\\work\\api".into(), platform: Platform::Windows };
        assert_eq!(resolve("${workspaceFolder}\\x", &w).render(Platform::Windows), "'C:\\work\\x'");
        assert_eq!(resolve("a${env:P}b", &w).render(Platform::Windows), "('a' + $env:P + 'b')");
    }

    #[test]
    fn split_basic_and_quotes() {
        assert_eq!(split_args("--port 5000 --ssl"), vec!["--port", "5000", "--ssl"]);
        assert_eq!(split_args("--title \"Hello World\" --x 1"), vec!["--title", "Hello World", "--x", "1"]);
        assert_eq!(split_args("a 'b c' d"), vec!["a", "b c", "d"]);
        assert_eq!(split_args("  a   b  "), vec!["a", "b"]);
        assert_eq!(split_args(""), Vec::<String>::new());
    }

    #[test]
    fn split_escapes() {
        assert_eq!(split_args("a\\ b c"), vec!["a b", "c"]);
        assert_eq!(split_args("\"a \\\" b\""), vec!["a \" b"]);
        assert_eq!(split_args("'a\\b'"), vec!["a\\b"]);
        assert_eq!(split_args("trail\\"), vec!["trail\\"]);
        assert_eq!(split_args("unterminated \"a b"), vec!["unterminated", "a b"]);
    }
}
