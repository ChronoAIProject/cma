//! Explicit admission cohort; no implicit process-start cutoff or historical backfill.
use serde::{Deserialize, Serialize};
use std::time::{Duration, UNIX_EPOCH};

use super::rules::{audit_bounds, audit_selection_input, audit_timestamp, AuditBounds};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub from: String,
    pub to: Option<String>,
    pub overdue_seconds: u64,
}
impl Selection {
    // formal: blocked — Parse and render both timestamps for the proved round trip and cohort rules. | Layer 2's RFC3339 codec | Decided by task_audit::rules::audit_timestamp and task_audit::rules::audit_bounds. | task_audit::a_selection_reads_only_canonical_bounds
    pub fn bounds(&self, observed: u64) -> Result<(u64, u64), &'static str> {
        let canonical = |value: &str| {
            let seconds = layer2_core::seconds_from_rfc3339(value).ok_or("invalid_selection")?;
            let rendered = layer2_core::rfc3339_at(UNIX_EPOCH + Duration::from_secs(seconds));
            audit_timestamp(seconds, value, &rendered).ok_or("invalid_selection")
        };
        let from = canonical(&self.from)?;
        let to = self.to.as_deref().map(canonical).transpose()?;
        match audit_bounds(from, to, self.overdue_seconds, observed) {
            AuditBounds::Invalid => Err("invalid_selection"),
            AuditBounds::NotStarted => Err("not_started"),
            AuditBounds::Read { from, through } => Ok((from, through)),
        }
    }

    // formal: blocked — Decode the configured selection within the verified byte cap before checking its bounds. | Configuration lookup and serde_json | Decided by task_audit::rules::audit_selection_input and task_audit::rules::audit_bounds. | task_audit::configuration_cap_counts_utf8_bytes
    pub fn from_lookup(
        lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    ) -> Result<Option<Self>, String> {
        let Some(value) = lookup("CHRONO_TASK_AUDIT_SELECTION")? else {
            return Ok(None);
        };
        let parse = || {
            if !audit_selection_input(value.len()) {
                return Err(());
            }
            let selection: Option<Self> = serde_json::from_str(&value).map_err(|_| ())?;
            // Future cutoffs are valid configuration; the sampler reports not_started.
            if let Some(selection) = &selection {
                selection.bounds(u64::MAX / 2).map_err(|_| ())?;
            }
            Ok(selection)
        };
        parse().map_err(|()| "CHRONO_TASK_AUDIT_SELECTION requires JSON null or canonical UTC from/to and overdue_seconds in 60..=604800".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unset_and_explicit_null_disable_the_audit() {
        assert!(Selection::from_lookup(&mut |_| Ok(None)).unwrap().is_none());
        assert!(Selection::from_lookup(&mut |_| Ok(Some("null".into())))
            .unwrap()
            .is_none());
        assert!(Selection::from_lookup(&mut |_| Ok(Some(" \nnull ".into())))
            .unwrap()
            .is_none());
        assert!(Selection::from_lookup(&mut |_| Err("lookup failed".into())).is_err());
    }

    #[test]
    fn explicit_open_ended_selection_uses_the_observation_time() {
        let value = r#"{"from":"2026-01-01T00:00:00Z","to":null,"overdue_seconds":3600}"#;
        let selection = Selection::from_lookup(&mut |_| Ok(Some(value.into())))
            .unwrap()
            .unwrap();
        let from = layer2_core::seconds_from_rfc3339(&selection.from).unwrap();
        assert_eq!(selection.bounds(from - 1), Err("not_started"));
        assert_eq!(selection.bounds(from + 10), Ok((from, from + 10)));
        assert_eq!(selection.bounds(from + 86_400), Ok((from, from + 86_400)));
    }

    #[test]
    fn fixed_cutoff_survives_restart_and_rejects_ambiguous_policy() {
        let value =
            r#"{"from":"2026-01-01T00:00:00Z","to":"2026-01-02T00:00:00Z","overdue_seconds":3600}"#;
        let selection = Selection::from_lookup(&mut |_| Ok(Some(value.into())))
            .unwrap()
            .unwrap();
        let from = layer2_core::seconds_from_rfc3339(&selection.from).unwrap();
        assert_eq!(selection.bounds(from - 1), Err("not_started"));
        assert_eq!(selection.bounds(from + 60).unwrap(), (from, from + 60));
        assert_eq!(
            selection.bounds(from + 200_000).unwrap(),
            (from, from + 86_400)
        );
        for bad in [
            String::new(),
            "{}".into(),
            "\"null\"".into(),
            "false".into(),
            " ".repeat(513),
            value.replace("00:00:00Z", "00:00:00+00:00"),
            value.replace("3600", "0"),
            value.replace("2026-01-02", "2025-01-02"),
            value.replace("3600}", "3600,\"apply\":true}"),
        ] {
            assert!(Selection::from_lookup(&mut |_| Ok(Some(bad.clone()))).is_err());
        }
    }
}
