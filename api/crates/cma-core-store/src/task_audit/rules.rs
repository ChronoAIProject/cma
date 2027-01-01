#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — A configured audit selection may occupy at most 512 UTF-8 bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures audit_selection_input_rule(bytes, allowed)))]
pub fn audit_selection_input(bytes: usize) -> bool {
    bytes <= 512
}

// Rule — A parsed timestamp is usable only if UTC formatting reproduces the supplied text.
#[cfg_attr(verus_keep_ghost, verus_spec(selection => ensures audit_timestamp_rule(seconds, supplied, rendered, selection)))]
pub fn audit_timestamp(seconds: u64, supplied: &str, rendered: &str) -> Option<u64> {
    if supplied == rendered {
        Some(seconds)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AuditBounds {
    Invalid,
    NotStarted,
    Read { from: u64, through: u64 },
}

// Rule — Reject invalid configured ranges before selecting the inclusive admitted-at window.
#[cfg_attr(verus_keep_ghost, verus_spec(bounds => ensures audit_bounds_rule(from, to, overdue_seconds, observed, bounds)))]
pub fn audit_bounds(
    from: u64,
    to: Option<u64>,
    overdue_seconds: u64,
    observed: u64,
) -> AuditBounds {
    let through = match to {
        Some(to) if to <= from => return AuditBounds::Invalid,
        Some(to) => to.min(observed),
        None => observed,
    };
    if overdue_seconds < 60 || overdue_seconds > 604_800 {
        return AuditBounds::Invalid;
    }
    if through < from {
        AuditBounds::NotStarted
    } else {
        AuditBounds::Read { from, through }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuditReportClass {
    Unfinished,
    Terminal,
    Exception,
}

// Rule — The retained result tag distinguishes the two terminal results from unfinished and exceptional entries.
#[cfg_attr(verus_keep_ghost, verus_spec(class => ensures audit_report_class_rule(result, class)))]
pub fn audit_report_class(result: &str) -> AuditReportClass {
    if result == "unfinished" {
        AuditReportClass::Unfinished
    } else if result == "verified_terminal" || result == "receipt_terminal" {
        AuditReportClass::Terminal
    } else {
        AuditReportClass::Exception
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct AuditReportEntry {
    pub oldest_unfinished_age: u64,
    pub exception: bool,
}

// Rule — Preserve terminal entries outside the unfinished age, and expose only overdue or exceptional entries.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures audit_report_entry_rule(class, overdue, age, oldest, plan)))]
pub fn audit_report_entry(
    class: AuditReportClass,
    overdue: bool,
    age: Option<u64>,
    oldest: u64,
) -> AuditReportEntry {
    let oldest_unfinished_age = match (class, age) {
        (AuditReportClass::Terminal, _) | (_, None) => oldest,
        (_, Some(age)) => oldest.max(age),
    };
    AuditReportEntry {
        oldest_unfinished_age,
        exception: overdue || matches!(class, AuditReportClass::Exception),
    }
}

// Rule — Report an increment only when the exact count still fits in the stored field.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures audit_counter_next_rule(current, increment, next)))]
pub fn audit_counter_next(current: u64, increment: bool) -> Option<u64> {
    current.checked_add(if increment { 1 } else { 0 })
}

// Rule — An admission after the observation contributes zero elapsed seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(age => ensures audit_observed_age_rule(admitted, observed, age)))]
pub fn audit_observed_age(admitted: u64, observed: u64) -> u64 {
    observed.saturating_sub(admitted)
}

// Rule — A nonterminal entry with a known age at or above the configured threshold is overdue.
#[cfg_attr(verus_keep_ghost, verus_spec(overdue => ensures audit_overdue_rule(result, age, threshold, overdue)))]
pub fn audit_overdue(result: &str, age: Option<u64>, threshold: u64) -> bool {
    match (audit_report_class(result), age) {
        (AuditReportClass::Terminal, _) | (_, None) => false,
        (_, Some(age)) => age >= threshold,
    }
}

// Rule — A classification only makes the metric incomplete if it is exceptional and has a nonzero count.
#[cfg_attr(verus_keep_ghost, verus_spec(incomplete => ensures audit_metrics_incomplete_rule(result, count, incomplete)))]
pub fn audit_metrics_incomplete(result: &str, count: u64) -> bool {
    count > 0 && matches!(audit_report_class(result), AuditReportClass::Exception)
}

// Rule — The sample deadline is ten seconds from the existing scoped start.
#[cfg_attr(verus_keep_ghost, verus_spec(seconds => ensures audit_sample_deadline_rule(seconds)))]
pub fn audit_sample_deadline() -> u64 {
    10
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AuditSample<T> {
    pub outcome: &'static str,
    pub result: Result<T, &'static str>,
}

// Rule — Keep the operation's exact result and log its outcome; a deadline emits the timeout error.
#[cfg_attr(verus_keep_ghost, verus_spec(sample => ensures audit_sample_outcome_rule(observed, sample)))]
pub fn audit_sample_outcome<T>(observed: Option<Result<T, &'static str>>) -> AuditSample<T> {
    match observed {
        Some(Ok(value)) => AuditSample {
            outcome: "success",
            result: Ok(value),
        },
        Some(Err(reason)) => AuditSample {
            outcome: reason,
            result: Err(reason),
        },
        None => AuditSample {
            outcome: "timeout",
            result: Err("timeout"),
        },
    }
}

/// One serial database read of the sampled task evidence.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum EvidenceRead {
    Agent,
    SegmentedPoint,
    LegacyIntegrityPoint,
    LegacyScan,
}

// Rule — Each evidence read is reported under its existing label.
#[cfg_attr(verus_keep_ghost, verus_spec(name => ensures evidence_read_name_rule(kind, name)))]
pub fn evidence_read_name(kind: EvidenceRead) -> &'static str {
    match kind {
        EvidenceRead::Agent => "agent_lookup",
        EvidenceRead::SegmentedPoint => "segmented_point_lookup",
        EvidenceRead::LegacyIntegrityPoint => "legacy_integrity_point_lookup",
        EvidenceRead::LegacyScan => "legacy_scan",
    }
}

// Rule — A read cut off by the deadline reports its label and elapsed time together. No active read reports neither.
#[cfg_attr(verus_keep_ghost, verus_spec(partial => ensures partial_evidence_read_rule(active, partial)))]
pub fn partial_evidence_read(
    active: Option<(EvidenceRead, u64)>,
) -> (Option<&'static str>, Option<u64>) {
    match active {
        Some((kind, elapsed)) => (Some(evidence_read_name(kind)), Some(elapsed)),
        None => (None, None),
    }
}
