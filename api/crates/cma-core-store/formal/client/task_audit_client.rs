use cma_core_store::task_audit::rules::*;
use vstd::prelude::*;

verus! {
    fn selection_input(bytes: usize) {
        let final_byte = audit_selection_input(512);
        assert(final_byte);
        let excess = audit_selection_input(513);
        assert(!excess); // checks audit_selection_input_rule with task_audit_client::selection_input in task_audit::configuration_cap_counts_utf8_bytes
        let actual = audit_selection_input(bytes);
        assert(actual == (bytes <= 512));
    }

    fn timestamp(seconds: u64, supplied: &str, rendered: &str) {
        proof! { reveal_strlit("same-local"); reveal_strlit("same-utc"); }
        let mismatch = audit_timestamp(17, "same-local", "same-utc");
        assert(mismatch.is_none()); // checks audit_timestamp_rule with task_audit_client::timestamp in task_audit::parsed_timestamp_requires_an_exact_utc_round_trip
        let exact = audit_timestamp(17, "same-utc", "same-utc");
        assert(exact == Some(17u64));
        let actual = audit_timestamp(seconds, supplied, rendered);
        assert(actual.is_some() ==> actual.unwrap() == seconds && supplied@ == rendered@);
        assert(actual.is_none() ==> supplied@ != rendered@);
    }

    fn bounds(from: u64, to: Option<u64>, overdue: u64, observed: u64) {
        let invalid = audit_bounds(10, Some(10u64), 60, 9);
        assert(invalid == AuditBounds::Invalid); // checks audit_bounds_rule with task_audit_client::bounds in task_audit::cohort_rejects_invalid_ranges_before_observation
        let future = audit_bounds(10, None, 60, 9);
        assert(future == AuditBounds::NotStarted);
        let inclusive = audit_bounds(10, None, 604_800, 10);
        assert(inclusive == (AuditBounds::Read { from: 10, through: 10 }));
        let capped = audit_bounds(10, Some(20u64), 60, 30);
        assert(capped == (AuditBounds::Read { from: 10, through: 20 }));
        let actual = audit_bounds(from, to, overdue, observed);
        assert(match actual {
            AuditBounds::Invalid => (to.is_some() && to.unwrap() <= from) || overdue < 60 || overdue > 604_800,
            AuditBounds::NotStarted => observed < from,
            AuditBounds::Read { from: lower, through } => lower == from && from <= through && through <= observed,
        });
    }
}
