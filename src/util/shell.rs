//! Shell words: literal text and environment references, rendered as POSIX sh or PowerShell.

use super::platform::Platform;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Seg {
    Lit(String),
    Env(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Word(pub Vec<Seg>);

impl Word {
    pub fn lit(s: &str) -> Word {
        Word(vec![Seg::Lit(s.to_string())])
    }

    /// Renders for assignments / non-native contexts.
    pub fn render(&self, p: Platform) -> String {
        self.render_inner(p, false)
    }

    /// Renders as an argument of a native program (Windows: MSVCRT quote escaping).
    pub fn render_arg(&self, p: Platform) -> String {
        self.render_inner(p, true)
    }

    fn merged(&self) -> Vec<Seg> {
        let mut out: Vec<Seg> = Vec::new();
        for s in &self.0 {
            match (s, out.last_mut()) {
                (Seg::Lit(a), _) if a.is_empty() => {}
                (Seg::Lit(a), Some(Seg::Lit(b))) => b.push_str(a),
                _ => out.push(s.clone()),
            }
        }
        out
    }

    fn render_inner(&self, p: Platform, native_arg: bool) -> String {
        let segs = self.merged();
        if segs.is_empty() {
            return "''".to_string();
        }
        if !p.is_windows() {
            return segs
                .iter()
                .map(|s| match s {
                    Seg::Lit(l) => format!("'{}'", l.replace('\'', "'\\''")),
                    Seg::Env(n) => format!("\"${{{n}}}\""),
                })
                .collect();
        }
        let parts: Vec<String> = segs
            .iter()
            .map(|s| match s {
                Seg::Lit(l) => {
                    let l = if native_arg { msvcrt_escape(l) } else { l.clone() };
                    format!("'{}'", ps_double_quotes(&l))
                }
                Seg::Env(n) => ps_env(n),
            })
            .collect();
        if parts.len() == 1 {
            parts.into_iter().next().unwrap()
        } else {
            format!("({})", parts.join(" + "))
        }
    }
}

fn ps_env(name: &str) -> String {
    if name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        format!("$env:{name}")
    } else {
        format!("${{env:{name}}}")
    }
}

/// PowerShell treats the typographic single quotes as quote characters too; double each.
fn ps_double_quotes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        out.push(c);
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
            out.push(c);
        }
    }
    out
}

/// Each `"` becomes `\"`; backslashes directly before it are doubled.
fn msvcrt_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut bs = 0usize;
    for c in s.chars() {
        match c {
            '\\' => bs += 1,
            '"' => {
                out.extend(std::iter::repeat('\\').take(bs * 2 + 1));
                out.push('"');
                bs = 0;
            }
            _ => {
                out.extend(std::iter::repeat('\\').take(bs));
                bs = 0;
                out.push(c);
            }
        }
    }
    out.extend(std::iter::repeat('\\').take(bs));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    const INPUTS: &[&str] = &["a b", "it's", "$HOME", "`x`", "line1\nline2", "50%", "a;b", "\"\"", "\u{2019}q\u{2018}", "back\\slash"];

    #[test]
    fn sh_word_quoting_roundtrip() {
        for input in INPUTS {
            let w = Word::lit(input);
            let out = Command::new("sh")
                .args(["-c", &format!("printf %s {}", w.render_arg(Platform::Mac))])
                .output()
                .unwrap();
            assert_eq!(String::from_utf8(out.stdout).unwrap(), *input, "input {input:?}");
        }
        let w = Word(vec![Seg::Lit("<".into()), Seg::Env("RCM_T".into()), Seg::Lit(">".into())]);
        let out = Command::new("sh")
            .args(["-c", &format!("printf %s {}", w.render(Platform::Linux))])
            .env("RCM_T", "v")
            .output()
            .unwrap();
        assert_eq!(String::from_utf8(out.stdout).unwrap(), "<v>");
        let empty = Command::new("sh")
            .args(["-c", &format!("printf '[%s]' {}", Word(vec![]).render(Platform::Mac))])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8(empty.stdout).unwrap(), "[]");
    }

    #[test]
    fn ps_word_quoting_roundtrip() {
        if Command::new("pwsh").arg("-v").output().is_err() {
            eprintln!("SKIPPED ps_word_quoting_roundtrip: pwsh not on PATH (brew install powershell)");
            return;
        }
        let mut inputs: Vec<&str> = INPUTS.to_vec();
        inputs.push("say \"hi\"");
        for input in inputs {
            let w = Word::lit(input);
            let out = Command::new("pwsh")
                .args(["-NoProfile", "-Command", &format!("[Console]::Out.Write({})", w.render(Platform::Windows))])
                .output()
                .unwrap();
            assert_eq!(String::from_utf8(out.stdout).unwrap(), input, "input {input:?}");
        }
        let w = Word(vec![Seg::Lit("<".into()), Seg::Env("RCM_T".into()), Seg::Lit(">".into())]);
        let out = Command::new("pwsh")
            .args(["-NoProfile", "-Command", &format!("[Console]::Out.Write({})", w.render(Platform::Windows))])
            .env("RCM_T", "v")
            .output()
            .unwrap();
        assert_eq!(String::from_utf8(out.stdout).unwrap(), "<v>");
    }

    #[test]
    fn ps_native_arg_escaping() {
        let r = |s: &str| Word::lit(s).render_arg(Platform::Windows);
        assert_eq!(r("say \"hi\""), r#"'say \"hi\"'"#);
        assert_eq!(r("a\\\"b"), r#"'a\\\"b'"#);
        assert_eq!(r("C:\\dir\\"), r#"'C:\dir\'"#);
        // plain render (assignments) is not escaped
        assert_eq!(Word::lit("say \"hi\"").render(Platform::Windows), "'say \"hi\"'");
    }

    #[test]
    fn render_shapes() {
        let w = Word(vec![Seg::Lit("a'b".into()), Seg::Env("X".into()), Seg::Lit("c".into())]);
        assert_eq!(w.render(Platform::Mac), "'a'\\''b'\"${X}\"'c'");
        assert_eq!(w.render(Platform::Windows), "('a''b' + $env:X + 'c')");
        assert_eq!(Word(vec![Seg::Env("X".into())]).render(Platform::Windows), "$env:X");
        assert_eq!(Word::lit("").render(Platform::Windows), "''");
        assert_eq!(Word::lit("").render(Platform::Linux), "''");
        assert_eq!(Word::lit("\u{2019}").render(Platform::Windows), "'\u{2019}\u{2019}'");
    }
}
