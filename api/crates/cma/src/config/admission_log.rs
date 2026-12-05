//! Exact Agent cohort; an empty list keeps admission on full validation.
pub(super) fn from_lookup(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
) -> Result<Vec<layer2_core::AgentId>, String> {
    let value = lookup("CHRONO_AGENT_LOG_ADMISSION_AGENTS")?.unwrap_or_default();
    if value.is_empty() {
        return Ok(Vec::new());
    }
    let mut ids = std::collections::BTreeSet::new();
    for id in value.split(',') {
        if !id.starts_with("agt_")
            || id.len() > 128
            || id.len() <= 4
            || !id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            || !ids.insert(layer2_core::AgentId(id.into()))
            || ids.len() > 16
        {
            return Err(
                "CHRONO_AGENT_LOG_ADMISSION_AGENTS must contain at most 16 unique Agent ids".into(),
            );
        }
    }
    Ok(ids.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::test_fixture::configured;

    const FLEET: &str = "CHRONO_AGENT_LOG_FLEET_PERCENT";

    #[test]
    fn startup_keeps_fleet_off_and_preserves_the_explicit_cohort() {
        let defaults = configured(&[]).unwrap();
        assert_eq!(defaults.agent_log_fleet_percent, 0);
        assert!(defaults.bounded_admission_agents.is_empty());

        for value in ["0", "100", "invalid"] {
            let fleet_only = configured(&[(FLEET, value)]).unwrap();
            assert_eq!(fleet_only.agent_log_fleet_percent, 0);
            assert!(fleet_only.bounded_admission_agents.is_empty());

            let explicit = configured(&[
                (FLEET, value),
                ("CHRONO_AGENT_LOG_ADMISSION_AGENTS", "agt_one"),
            ])
            .unwrap();
            assert_eq!(explicit.agent_log_fleet_percent, 0);
            assert_eq!(
                explicit.bounded_admission_agents,
                [layer2_core::AgentId("agt_one".into())]
            );
        }
    }

    #[test]
    fn fleet_percentage_remains_unsupported_in_feature_bundles() {
        for source in ["CHRONO_FEATURE_SWITCHES", "CHRONO_FEATURE_SWITCHES_1"] {
            let result = configured(&[(source, &format!("{FLEET}=100"))]);
            assert_eq!(
                result.unwrap_err(),
                format!("{source} entry 1 has an unsupported switch")
            );
        }
    }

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
