#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("cohort_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const INDEX: &str = "agent_command_admission_cohort";

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_ROWS: u64 = 10_000;

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_BYTES: usize = 16 * 1024 * 1024;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct CohortPage<'a> {
    pub index: &'static str,
    pub lower: &'a str,
    pub upper: &'a str,
    pub admitted_field: &'static str,
    pub command_field: &'static str,
    pub command_type: &'static str,
    pub lower_op: &'static str,
    pub upper_op: &'static str,
    pub tie_breaker: &'static str,
    pub sort_order: i32,
    pub limit: u64,
    pub batch_size: u32,
    pub max_ms: u64,
}

// Rule — Read one row past the maximum so an oversized admission cohort is observable.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures audit_cohort_page_rule(lower, upper, plan)))]
pub fn audit_cohort_page<'a>(lower: &'a str, upper: &'a str) -> CohortPage<'a> {
    CohortPage {
        index: INDEX,
        lower,
        upper,
        admitted_field: "record.receipt.admitted_at",
        command_field: "record.receipt.envelope.command.type",
        command_type: "message",
        lower_op: "$gte",
        upper_op: "$lt",
        tie_breaker: "_id",
        sort_order: 1,
        limit: MAX_ROWS + 1,
        batch_size: 50,
        max_ms: 1000,
    }
}

// Rule — A counted cohort permits an admission scan only when its row count fits.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures audit_cohort_count_rule(count, allowed)))]
pub fn audit_cohort_count(count: u64) -> bool {
    count <= MAX_ROWS
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CohortBudget {
    pub rows: u64,
    pub bytes: usize,
}

// Rule — Charge each encoded row exactly once within both inclusive budgets.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_cohort_charge_rule(current, row_bytes, result)))]
pub fn audit_cohort_charge(current: CohortBudget, row_bytes: usize) -> Option<CohortBudget> {
    let rows = current.rows.checked_add(1)?;
    let bytes = current.bytes.checked_add(row_bytes)?;
    if rows <= MAX_ROWS && bytes <= MAX_BYTES {
        Some(CohortBudget { rows, bytes })
    } else {
        None
    }
}

// Rule — Exhaustion proves the page only when the read count equals the snapshot count.
#[cfg_attr(verus_keep_ghost, verus_spec(exact => ensures audit_cohort_exhausted_rule(expected, observed, exact)))]
pub fn audit_cohort_exhausted(expected: u64, observed: u64) -> bool {
    expected == observed
}

// Rule — A decoded receipt is in the same inclusive/exclusive admission window as the query.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures audit_cohort_timestamp_rule(lower, upper, admitted, valid)))]
pub fn audit_cohort_timestamp(lower: u64, upper: u64, admitted: Option<u64>) -> bool {
    match admitted {
        Some(at) => at >= lower && at < upper,
        None => false,
    }
}

// Rule — Only a nonempty observed Agent Command record key can enter the row set.
#[cfg_attr(verus_keep_ghost, verus_spec(id => ensures audit_cohort_row_id_rule(observed, id)))]
pub fn audit_cohort_row_id(observed: Option<&str>) -> Option<&str> {
    match observed {
        Some(id) if !id.is_empty() => Some(id),
        _ => None,
    }
}

// Rule — A repeated database row invalidates the snapshot before any command is decoded.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures audit_cohort_row_unique_rule(inserted, outcome)))]
pub fn audit_cohort_row_unique(inserted: bool) -> Result<(), &'static str> {
    if inserted {
        Ok(())
    } else {
        Err("invalid_snapshot")
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CohortCommand {
    Report(&'static str),
    Undispatched,
    Observe,
}

// Rule — A duplicate admission has priority over both undispatched and dispatched command paths.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures audit_cohort_command_rule(inserted, dispatched, action)))]
pub fn audit_cohort_command(inserted: bool, dispatched: bool) -> CohortCommand {
    match (inserted, dispatched) {
        (false, _) => CohortCommand::Report("duplicate_admission"),
        (true, false) => CohortCommand::Undispatched,
        (true, true) => CohortCommand::Observe,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CollectionIdentity<'a> {
    pub subtype: u8,
    pub bytes: &'a [u8],
}

// Rule — Keep the report only when both observations identify the same collection incarnation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_snapshot_recheck_rule(report, expected, observed, result)))]
pub fn audit_snapshot_recheck<T>(
    report: T,
    expected: CollectionIdentity<'_>,
    observed: CollectionIdentity<'_>,
) -> Result<T, &'static str> {
    if expected.bytes.len() != observed.bytes.len() {
        return Err("invalid_snapshot");
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= expected.bytes.len(),
            expected.bytes.len() == observed.bytes.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] expected.bytes@[i] == observed.bytes@[i],
        decreases expected.bytes.len() - index
    ))]
    while index < expected.bytes.len() && expected.bytes[index] == observed.bytes[index] {
        index += 1;
    }
    if expected.subtype == observed.subtype && index == expected.bytes.len() {
        Ok(report)
    } else {
        Err("invalid_snapshot")
    }
}

// Rule — A failed abort takes precedence over the sampled report or its error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_snapshot_abort_rule(sample, aborted, result)))]
pub fn audit_snapshot_abort<T, E>(
    sample: Result<T, &'static str>,
    aborted: Result<(), E>,
) -> Result<T, &'static str> {
    match aborted {
        Ok(()) => sample,
        Err(_) => Err("database"),
    }
}

/// How one stored command row enters the report.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CohortRow<C> {
    /// Keep the invalid entry of a row that does not decode.
    Invalid,
    Process(C),
}

// Rule — A decoded command is processed with its own record. A row that does not decode stays in the report as invalid.
#[cfg_attr(verus_keep_ghost, verus_spec(row => ensures audit_cohort_row_rule(decoded, row)))]
pub fn audit_cohort_row<C, E>(decoded: Result<C, E>) -> CohortRow<C> {
    match decoded {
        Ok(command) => CohortRow::Process(command),
        Err(_) => CohortRow::Invalid,
    }
}
