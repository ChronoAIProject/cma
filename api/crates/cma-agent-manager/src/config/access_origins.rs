//! A bounded, explicit allowlist for previously issued runtime tool authority.
use super::config_validation::parse_canonical_https_origin;
use crate::config_access_plan::retained_origins;
use crate::config_list_decision::{config_comma_fields, config_nonblank};
use crate::domain_config_decision::nonempty_setting;

// formal: core — Parse every comma field as a canonical HTTPS origin before enforcing first-seen uniqueness and capacity. | config_access_plan::retained_origins
pub fn retained(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
) -> Result<Vec<String>, String> {
    let key = "CHRONO_AGENT_ACCESS_RETAINED_ORIGINS";
    let configured = lookup(key)?;
    let Some(raw) = nonempty_setting(configured.as_deref()) else {
        return Ok(Vec::new());
    };
    let mut origins = Vec::new();
    for value in config_comma_fields(raw) {
        let field = config_nonblank(&value);
        origins.push(parse_canonical_https_origin(key, field.as_deref().unwrap_or_default())?);
    }
    let unique = retained_origins(&origins)
        .ok_or_else(|| format!("{key} supports at most four origins"))?;
    Ok(unique.into_iter().map(str::to_owned).collect())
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
