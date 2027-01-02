//! Joined decisions for validating retained Home and retirement archive records.

use crate::home_restore_custody::{restore_replacement_allowed, SandboxHomeRestoreEvidenceKind};
use crate::retained_checkpoint_validation::{
    retirement_archive_digests, retirement_archive_header, retirement_archive_phase,
};
use crate::retained_home_validation::{
    restore_coverage_disjoint, restore_record_valid, restore_roster_valid,
};
use crate::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_home_callers_spec.rs");

/// Original archive header and digest observations after parsing the UUID.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementArchiveHeader<'a> {
    pub format: u32,
    pub operation_is_nil: bool,
    pub operation: &'a str,
    pub canonical_operation: &'a str,
    pub digests: [&'a str; 3],
}

// Rule — Release the original optional receipt only after the archive header and every digest pass.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures checked_archive_receipt_rule(header, receipt, invalid, result)
))]
pub fn checked_archive_receipt<T, E>(
    header: RetirementArchiveHeader<'_>,
    receipt: Option<T>,
    invalid: E,
) -> Result<Option<T>, E> {
    if !retirement_archive_header(
        header.format,
        header.operation_is_nil,
        header.operation,
        header.canonical_operation,
    ) || !retirement_archive_digests(header.digests[0], header.digests[1], header.digests[2])
    {
        return Err(invalid);
    }
    Ok(receipt)
}

// Rule — Retain an absent historical requirement, otherwise preserve its refusal before checking phase.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures checked_archive_status_rule(status, observed, invalid, result)
))]
pub fn checked_archive_status<E>(
    status: SandboxStatus,
    observed: Option<(Result<(), E>, bool)>,
    invalid: E,
) -> Result<(), E> {
    let Some((checked, verified)) = observed else {
        return Ok(());
    };
    checked?;
    if !retirement_archive_phase(status, verified) {
        return Err(invalid);
    }
    Ok(())
}

/// Original restore record, parsed times and replacement observation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RestoredHomeRecord<'a> {
    pub restore: &'a str,
    pub backup: &'a str,
    pub operation: &'a str,
    pub requester: &'a str,
    pub key: &'a str,
    pub requested_at: Option<u64>,
    pub observed_at: Option<u64>,
    pub observed: Option<&'a str>,
    pub attested: Option<&'a str>,
    pub evidence: SandboxHomeRestoreEvidenceKind,
}

// Rule — Keep the original optional receipt only under valid retained fields and exact replacement evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures checked_restore_receipt_rule(record, receipt, invalid, result)
))]
pub fn checked_restore_receipt<T, E>(
    record: RestoredHomeRecord<'_>,
    receipt: Option<T>,
    invalid: E,
) -> Result<Option<T>, E> {
    if !restore_record_valid(
        record.restore,
        record.backup,
        record.operation,
        record.requester,
        record.key,
        record.requested_at,
        record.observed_at,
        record.observed,
        record.attested,
    ) || !restore_replacement_allowed(record.evidence, record.attested, record.observed)
    {
        return Err(invalid);
    }
    Ok(receipt)
}

/// Original restore receipt header after borrowing its fields and parsing its clocks.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RestoreReceiptHeader<'a> {
    pub inventory: &'a str,
    pub home: &'a str,
    pub generation: u64,
    pub restored_to: Option<u64>,
    pub completed_at: Option<u64>,
}

// Rule — Check the original header before the retained receipt's projected rosters.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures checked_restore_receipt_header_rule(header, rosters, invalid, result)
))]
pub fn checked_restore_receipt_header<T, E>(
    header: RestoreReceiptHeader<'_>,
    rosters: T,
    invalid: E,
) -> Result<T, E> {
    if !crate::retained_home_validation::restore_receipt_header(
        header.inventory,
        header.home,
        header.generation,
        header.restored_to,
        header.completed_at,
    ) {
        return Err(invalid);
    }
    Ok(rosters)
}

/// The six original identity lists from a retained restore receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RestoreReceiptRosters<'a> {
    pub covered_agents: &'a [&'a str],
    pub uncovered_agents: &'a [&'a str],
    pub missing_workspaces: &'a [&'a str],
    pub missing_worktrees: &'a [&'a str],
    pub removed_agent_homes: &'a [&'a str],
    pub removed_worktrees: &'a [&'a str],
}

// Rule — Reject intersecting coverage or an invalid member or duplicate in any original roster.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures valid == restore_receipt_rosters_rule(rosters)
))]
pub fn restore_receipt_rosters_valid(rosters: RestoreReceiptRosters<'_>) -> bool {
    restore_coverage_disjoint(rosters.covered_agents, rosters.uncovered_agents)
        && restore_roster_valid(rosters.covered_agents)
        && restore_roster_valid(rosters.uncovered_agents)
        && restore_roster_valid(rosters.missing_workspaces)
        && restore_roster_valid(rosters.missing_worktrees)
        && restore_roster_valid(rosters.removed_agent_homes)
        && restore_roster_valid(rosters.removed_worktrees)
}

// Rule — The original validation refusal wins over absence of the next recorded input.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures checked_retained_pair_rule(checked, next, missing, result)
))]
pub fn checked_retained_pair<V, T, E>(
    checked: Result<V, E>,
    next: Option<T>,
    missing: E,
) -> Result<(V, T), E> {
    let value = checked?;
    match next {
        Some(next) => Ok((value, next)),
        None => Err(missing),
    }
}
