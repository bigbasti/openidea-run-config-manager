//! `.env` parsing. Port of `parseDotEnv` in `src/services/EnvFileLoader.ts`.
//! No variable expansion. Result keeps first-seen order; a repeated key
//! overwrites the earlier value in place (JS object semantics).

fn valid_key(k: &str) -> bool {
    let mut cs = k.chars();
    matches!(cs.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && cs.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn find_closing_quote(s: &str, quote: char) -> Option<usize> {
    let mut it = s.char_indices().skip(1);
    while let Some((i, c)) = it.next() {
        if quote == '"' && c == '\\' {
            it.next();
            continue;
        }
        if c == quote {
            return Some(i);
        }
    }
    None
}

fn strip_export(s: &str) -> &str {
    let t = s.trim_start();
    if let Some(r) = t.strip_prefix("export") {
        if r.chars().next().is_some_and(|c| c.is_whitespace()) {
            return r.trim_start();
        }
    }
    t
}

pub fn parse_dotenv(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for raw in text.split('\n') {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        let line = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        let stripped = strip_export(line);
        if stripped.is_empty() || stripped.starts_with('#') {
            continue;
        }
        let Some(eq) = stripped.find('=') else { continue };
        if eq == 0 {
            continue;
        }
        let key = stripped[..eq].trim();
        if !valid_key(key) {
            continue;
        }
        let mut value = stripped[eq + 1..].trim_start().to_string();
        if value.starts_with('"') {
            value = match find_closing_quote(&value, '"') {
                None => value[1..].to_string(),
                Some(c) => value[1..c]
                    .replace("\\n", "\n")
                    .replace("\\r", "\r")
                    .replace("\\t", "\t")
                    .replace("\\\"", "\"")
                    .replace("\\\\", "\\"),
            };
        } else if value.starts_with('\'') {
            value = match find_closing_quote(&value, '\'') {
                None => value[1..].to_string(),
                Some(c) => value[1..c].to_string(),
            };
        } else {
            let mut prev_ws = false;
            let mut cut = None;
            for (i, c) in value.char_indices() {
                if c == '#' && prev_ws {
                    cut = Some(i);
                    break;
                }
                prev_ws = c.is_whitespace();
            }
            if let Some(i) = cut {
                value.truncate(i);
            }
            value = value.trim_end().to_string();
        }
        match out.iter_mut().find(|(k, _)| k == key) {
            Some(slot) => slot.1 = value,
            None => out.push((key.to_string(), value)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    //! Ported from the `parseDotEnv` cases of `test/EnvFileLoader.test.ts`.
    use super::*;

    fn kv(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn simple_pairs() {
        assert_eq!(parse_dotenv("FOO=bar\nBAZ=qux\n"), kv(&[("FOO", "bar"), ("BAZ", "qux")]));
    }

    #[test]
    fn inline_comments_need_whitespace() {
        assert_eq!(
            parse_dotenv("A=hello # trailing comment\nB=value#nocomment"),
            kv(&[("A", "hello"), ("B", "value#nocomment")])
        );
    }

    #[test]
    fn comments_and_blanks() {
        assert_eq!(parse_dotenv("# comment\n\nFOO=1\n  # also a comment"), kv(&[("FOO", "1")]));
    }

    #[test]
    fn leading_export() {
        assert_eq!(parse_dotenv("export FOO=bar"), kv(&[("FOO", "bar")]));
    }

    #[test]
    fn double_quote_escapes() {
        assert_eq!(
            parse_dotenv("A=\"hello\\nworld\"\nB=\"tab\\there\"\nC=\"say \\\"hi\\\"\""),
            kv(&[("A", "hello\nworld"), ("B", "tab\there"), ("C", "say \"hi\"")])
        );
    }

    #[test]
    fn single_quotes_literal() {
        assert_eq!(parse_dotenv("A='hello\\nworld'"), kv(&[("A", "hello\\nworld")]));
    }

    #[test]
    fn invalid_keys_rejected() {
        assert!(parse_dotenv("1FOO=x\nFOO BAR=y\n2=z").is_empty());
    }

    #[test]
    fn no_expansion() {
        assert_eq!(parse_dotenv("A=${HOME}/x"), kv(&[("A", "${HOME}/x")]));
    }

    #[test]
    fn lines_without_eq_ignored() {
        assert_eq!(parse_dotenv("garbage line\nFOO=ok"), kv(&[("FOO", "ok")]));
    }

    #[test]
    fn bom_stripped() {
        assert_eq!(parse_dotenv("\u{feff}FOO=bar"), kv(&[("FOO", "bar")]));
    }

    #[test]
    fn trailing_whitespace_in_quotes() {
        assert_eq!(parse_dotenv("A=\"trailing   \""), kv(&[("A", "trailing   ")]));
    }

    #[test]
    fn crlf_and_duplicates_and_unterminated() {
        assert_eq!(parse_dotenv("A=1\r\nB=2\r\nA=3\r\n"), kv(&[("A", "3"), ("B", "2")]));
        assert_eq!(parse_dotenv("A=\"open # x"), kv(&[("A", "open # x")]));
        assert_eq!(parse_dotenv("A=  spaced  "), kv(&[("A", "spaced")]));
        assert_eq!(parse_dotenv("A=\"q\" # c"), kv(&[("A", "q")]));
    }
}
