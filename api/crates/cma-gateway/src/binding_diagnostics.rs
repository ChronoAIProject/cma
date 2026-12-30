//! Bounded validation of retained runtime binding observations.
use crate::rules::{
    binding_diagnostic_rules::{hold_allowed, reserve_hold_bytes, sample_allowed},
    target_id,
    target_text::contains_control,
};
use layer2_core::{
    binding_diagnostics::{
        BindingDiagnosticsError, BindingHoldReport, BindingHoldSample, HoldPhase,
        MAX_HOLDS_PER_REPORTER,
    },
    seconds_from_rfc3339,
};
use std::collections::BTreeSet;

pub const MAX_REPORT_BYTES: usize = 256 * 1024;

// Proof open — Prove the ordered cutoff and per-report truncation around serde_json measurement.
pub fn bound_reports(reports: &mut [BindingHoldReport]) -> Result<(), BindingDiagnosticsError> {
    let overhead = 1024usize.saturating_add(256usize.saturating_mul(reports.len()));
    let mut remaining = MAX_REPORT_BYTES.checked_sub(overhead);
    for report in reports {
        let mut bounded = Vec::new();
        for hold in std::mem::take(&mut report.sample.holds) {
            let size = serde_json::to_vec(&hold)
                .map_err(|_| BindingDiagnosticsError::Unavailable)?
                .len();
            remaining = reserve_hold_bytes(remaining, size);
            if remaining.is_some() {
                bounded.push(hold);
            } else {
                report.sample.truncated = true;
            }
        }
        report.sample.holds = bounded;
    }
    Ok(())
}

// Proof open — Prove typed sample admissibility, ordered validation and refusal across RFC3339 parsing, clock custody and duplicate detection.
pub fn validate_sample(
    sample: &BindingHoldSample,
    clock_ms: impl FnOnce() -> Option<u64>,
) -> Result<(), BindingDiagnosticsError> {
    if sample.observed_at.len() > 64 {
        return Err(BindingDiagnosticsError::Unavailable);
    }
    let observed =
        seconds_from_rfc3339(&sample.observed_at).ok_or(BindingDiagnosticsError::Unavailable)?;
    let now_ms = clock_ms().ok_or(BindingDiagnosticsError::Unavailable)?;
    if !sample_allowed(observed, now_ms, sample.holds.len(), MAX_HOLDS_PER_REPORTER) {
        return Err(BindingDiagnosticsError::Unavailable);
    }
    let mut ids = BTreeSet::new();
    for hold in &sample.holds {
        if hold.first_held_at.len() > 64
            || hold
                .retry_not_before
                .as_ref()
                .is_some_and(|value| value.len() > 64)
        {
            return Err(BindingDiagnosticsError::Unavailable);
        }
        let first = seconds_from_rfc3339(&hold.first_held_at)
            .ok_or(BindingDiagnosticsError::Unavailable)?;
        let retry = hold
            .retry_not_before
            .as_ref()
            .map(|value| seconds_from_rfc3339(value).ok_or(BindingDiagnosticsError::Unavailable))
            .transpose()?;
        if !valid_id(hold.sandbox_id.as_str(), 256)
            || !valid_id(hold.owner.as_str(), 512)
            || !hold_allowed(
                ids.insert(&hold.sandbox_id),
                hold.attempts,
                first,
                observed,
                retry,
                hold.phase == HoldPhase::Deferred,
            )
        {
            return Err(BindingDiagnosticsError::Unavailable);
        }
    }
    Ok(())
}

// Proof open — Prove the non-empty input and exact UTF-8 byte limit passed from the diagnostic identifier.
fn valid_id(value: &str, max: usize) -> bool {
    target_id(value.len(), max, true, false, contains_control(value))
}
