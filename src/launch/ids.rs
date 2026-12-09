//! IDE execution configuration ids (rule D6): `rcm-` + sanitized config id, unique, valid for the IDE.

use std::collections::HashSet;

use crate::model::RunConfig;

const PREFIX: &str = "rcm-";
const MAX_SANITIZED: usize = 56;
const MAX_ID: usize = 64;

/// Underscores become `-` too (the brief's test expects `ABC_1` and `abc-1` to collide).
fn sanitize(id: &str) -> String {
    id.chars()
        .flat_map(char::to_lowercase)
        .map(|c| if c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '-') { c } else { '-' })
        .take(MAX_SANITIZED)
        .collect()
}

/// `(config id, ide id)` per configuration, in order. Collisions get `-2`, `-3`, ...
/// A candidate also never equals another's `<id>.watch` run id.
pub fn ide_ids(configs: &[RunConfig]) -> Vec<(String, String)> {
    let mut used: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for cfg in configs {
        let base = format!("{PREFIX}{}", sanitize(cfg.id()));
        let mut n = 1u32;
        let ide = loop {
            let cand = if n == 1 {
                base.clone()
            } else {
                let suffix = format!("-{n}");
                let keep = base.len().min(MAX_ID - suffix.len());
                format!("{}{suffix}", &base[..keep])
            };
            if !used.contains(&cand) && !used.contains(&format!("{cand}.watch")) {
                let watch_taken = used.iter().any(|u| cand.strip_suffix(".watch") == Some(u.as_str()));
                if !watch_taken {
                    break cand;
                }
            }
            n += 1;
        };
        used.insert(ide.clone());
        out.push((cfg.id().to_string(), ide));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cfg(id: &str) -> RunConfig {
        RunConfig::from_value(json!({"id":id,"name":"n","type":"custom-command","typeOptions":{"command":"x"}})).unwrap()
    }

    #[test]
    fn ids_sanitized_and_unique() {
        let long = "a".repeat(70);
        let ids = ide_ids(&[cfg("ABC_1"), cfg("abc-1"), cfg(&long)]);
        let ide: Vec<&str> = ids.iter().map(|(_, i)| i.as_str()).collect();
        assert_eq!(ide[0], "rcm-abc-1");
        assert_eq!(ide[1], "rcm-abc-1-2");
        assert_eq!(ide[2], format!("rcm-{}", "a".repeat(56)));
    }

    #[test]
    fn odd_characters_stay_valid() {
        let ids = ide_ids(&[cfg("Ünï cödé/x"), cfg("x.watch"), cfg("x")]);
        for (_, i) in &ids {
            assert!(i.len() <= 64 && i.starts_with("rcm-"));
            assert!(i.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-')), "{i}");
        }
        assert_eq!(ids[1].1, "rcm-x.watch");
        assert_ne!(ids[2].1, "rcm-x");
    }
}
