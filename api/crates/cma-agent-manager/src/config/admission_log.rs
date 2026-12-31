//! Exact Agent cohort; an empty list keeps admission on full validation.

use crate::config_token_order::sorted_unique_config_tokens;
use crate::domain_config_decision::nonempty_setting;
use crate::process_admission_decision::{admission_cohort_entries_valid, split_admission_cohort};

// formal: core — Validate the original configured Agent cohort and normalize the accepted IDs. | process_admission_decision::admission_cohort_entries_valid
pub fn from_lookup(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
) -> Result<Vec<layer2_core::AgentId>, String> {
    let configured = lookup("CHRONO_AGENT_LOG_ADMISSION_AGENTS")?;
    let Some(value) = nonempty_setting(configured.as_deref()) else {
        return Ok(Vec::new());
    };
    const INVALID: &str =
        "CHRONO_AGENT_LOG_ADMISSION_AGENTS must contain at most 16 unique Agent ids";
    let entries = split_admission_cohort(value).ok_or(INVALID)?;
    if !admission_cohort_entries_valid(&entries) {
        return Err(INVALID.into());
    }
    Ok(sorted_unique_config_tokens(&entries)
        .into_iter()
        .map(|entry| layer2_core::AgentId(entry.into()))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cohort_defaults_off_and_rejects_ambiguous_input() {
        assert!(from_lookup(&mut |_| Ok(None)).unwrap().is_empty());
        assert_eq!(
            from_lookup(&mut |_| Ok(Some("agt_one,agt_two".into())))
                .unwrap()
                .len(),
            2
        );
        for value in [
            "all",
            "agt_one,agt_one",
            "agt_",
            "agt_one, agt_two",
            "agt_one,",
        ] {
            assert!(from_lookup(&mut |_| Ok(Some(value.into()))).is_err());
        }
    }
}
