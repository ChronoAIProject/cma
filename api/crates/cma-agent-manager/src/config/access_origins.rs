//! A bounded, explicit allowlist for previously issued runtime tool authority.
use super::config_validation::parse_canonical_https_origin;
use crate::access_config_decision::{contains_access_value, retained_origin_count_allowed};

// formal: blocked — Normalize each origin and deduplicate in first-seen order before applying the bound. | access_boundary::retained_access_boundaries
pub fn retained(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
) -> Result<Vec<String>, String> {
    let key = "CHRONO_AGENT_ACCESS_RETAINED_ORIGINS";
    let raw = lookup("CHRONO_AGENT_ACCESS_RETAINED_ORIGINS")?.unwrap_or_default();
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    let mut origins = Vec::new();
    for value in raw.split(',') {
        let origin = parse_canonical_https_origin(key, value.trim())?;
        if !contains_access_value(&origins, &origin, false) {
            origins.push(origin);
        }
    }
    if !retained_origin_count_allowed(origins.len()) {
        return Err(format!("{key} supports at most four origins"));
    }
    Ok(origins)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_origins_are_bounded_after_first_seen_deduplication() {
        let read = |raw: &str| {
            retained(&mut |key| {
                assert_eq!(key, "CHRONO_AGENT_ACCESS_RETAINED_ORIGINS");
                Ok(Some(raw.to_owned()))
            })
        };
        let four = "https://b.example, https://a.example, https://b.example, https://c.example, https://d.example";
        assert_eq!(
            read(four).unwrap(),
            [
                "https://b.example",
                "https://a.example",
                "https://c.example",
                "https://d.example",
            ],
        );
        assert_eq!(
            read(&format!("{four},https://e.example")),
            Err("CHRONO_AGENT_ACCESS_RETAINED_ORIGINS supports at most four origins".into()),
        );
    }
}
