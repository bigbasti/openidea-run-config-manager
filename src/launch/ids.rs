//! IDE execution configuration ids (rule D6): `rcm-` + sanitized config id, unique, valid for the IDE.

use std::collections::HashSet;

use crate::model::RunConfig;

const PREFIX: &str = "rcm-";
const MAX_SANITIZED: usize = 50;
/// Longest ide id: its `.watch` run id (+6) must stay within the IDE's 64.
const MAX_ID: usize = 58;

/// Lowercase; every char outside `[a-z0-9-]` (underscore and dot included) becomes `-`, so an id never contains `.` or `_`; at most 50 chars.
fn sanitize(id: &str) -> String {
    id.chars()
        .flat_map(char::to_lowercase)
        .map(|c| if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' { c } else { '-' })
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
        assert_eq!(ide[2], format!("rcm-{}", "a".repeat(50)));
    }

    #[test]
    fn watch_id_of_longest_ide_id_is_valid() {
        let cfgs: Vec<RunConfig> = (0..1100).map(|_| cfg(&"a".repeat(70))).collect();
        let re = regex::Regex::new(r"^[a-z0-9][a-z0-9._-]*$").unwrap();
        let mut seen = std::collections::HashSet::new();
        for (_, ide) in ide_ids(&cfgs) {
            let watch = format!("{ide}.watch");
            assert!(watch.len() <= 64 && re.is_match(&watch), "{watch}");
            assert!(seen.insert(ide));
        }
    }

    #[test]
    fn odd_characters_stay_valid() {
        let ids = ide_ids(&[cfg("Ünï cödé/x"), cfg("x.watch"), cfg("x")]);
        for (_, i) in &ids {
            assert!(i.len() <= 64 && i.starts_with("rcm-"));
            assert!(i.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'), "{i}");
        }
    }

    #[test]
    fn dots_are_sanitized_and_watch_ids_cannot_collide() {
        let ids = ide_ids(&[cfg("a.b"), cfg("x.watch"), cfg("x")]);
        assert_eq!(ids[0].1, "rcm-a-b");
        assert_eq!(ids[1].1, "rcm-x-watch");
        assert_ne!(ids[1].1, ids[2].1);
        assert!(ids.iter().all(|(_, i)| i != "rcm-x.watch"));
    }
}
