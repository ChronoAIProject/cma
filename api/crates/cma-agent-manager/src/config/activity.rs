//! Request telemetry rollout is independent of durable audit recording.

use crate::feature_validation::strict_switch;

const KEY: &str = "CHRONO_ACTIVITY_ASYNC_ENABLED";

// formal: core — Read the activity toggle through the exact false-default switch. | feature_validation::strict_switch
pub fn enabled(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
) -> Result<bool, String> {
    boolean(KEY, lookup)
}

// formal: core — Read the sampling toggle through the exact false-default switch. | feature_validation::strict_switch
pub fn sampling_enabled(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
) -> Result<bool, String> {
    boolean("CHRONO_ACTIVITY_OPERATIONAL_READ_SAMPLING_ENABLED", lookup)
}

// formal: core — Read the ingress toggle through the exact false-default switch. | feature_validation::strict_switch
pub fn ingress_audit_enabled(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
) -> Result<bool, String> {
    boolean("CHRONO_ACTIVITY_INGRESS_AUDIT_ENABLED", lookup)
}

// formal: blocked — Read a provider subject and project Unicode trimming and control classification before applying the exact byte bound. | process_config_boundary::audit_subject_keeps_exact_unicode_input
pub fn gateway_audit_subject(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
) -> Result<Option<layer2_core::SubjectId>, String> {
    let Some(subject) = lookup("CHRONO_ACTIVITY_GATEWAY_AUDIT_SUBJECT")? else {
        return Ok(None);
    };
    if !crate::process_selector_decision::audit_subject_valid(
        &subject,
        subject.trim(),
        subject.chars().any(char::is_control),
    ) {
        return Err(
            "CHRONO_ACTIVITY_GATEWAY_AUDIT_SUBJECT requires one exact service subject".into(),
        );
    }
    Ok(Some(layer2_core::SubjectId::new(subject)))
}

// formal: core — Perform the lookup and map the exact switch result to the per-setting error. | feature_validation::strict_switch
fn boolean(
    key: &str,
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
) -> Result<bool, String> {
    strict_switch(lookup(key)?.as_deref(), false)
        .ok_or_else(|| format!("{key} must be true or false"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activity_async_defaults_off_and_accepts_only_exact_booleans() {
        for (raw, expected) in [(None, false), (Some("false"), false), (Some("true"), true)] {
            assert_eq!(enabled(&mut |_| Ok(raw.map(str::to_owned))), Ok(expected));
            assert_eq!(
                sampling_enabled(&mut |_| Ok(raw.map(str::to_owned))),
                Ok(expected)
            );
        }
        for raw in ["", "1", "TRUE", "False", " true", "false "] {
            assert!(enabled(&mut |_| Ok(Some(raw.to_owned()))).is_err());
            assert!(sampling_enabled(&mut |_| Ok(Some(raw.to_owned()))).is_err());
        }
        assert_eq!(
            enabled(&mut |_| Err("lookup failed".into())),
            Err("lookup failed".into())
        );
    }
}
