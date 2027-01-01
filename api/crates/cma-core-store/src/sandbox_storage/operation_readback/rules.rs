use cma_kit_mongo::integer::unsigned_value;
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Rule — Retain held binding fields for Create and executing Revive.
#[cfg_attr(verus_keep_ghost, verus_spec(full => ensures held_observation_projection_rule(kind, phase, full)))]
pub fn held_observation_includes_binding(kind: MajorOpKind, phase: OpExecPhase) -> bool {
    matches!(
        kind,
        MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox
    ) || matches!(
        (kind, phase),
        (MajorOpKind::ReviveSandbox, OpExecPhase::Executing)
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AdmittedNumericField {
    Missing,
    Integer(i64),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AdmittedNumber {
    Attempt,
    Required,
}

/// Rule — Accept nonnegative integers and default only a missing attempt to zero.
#[cfg_attr(verus_keep_ghost, verus_spec(value => ensures admitted_numeric_value_rule(field, kind, value)))]
pub fn admitted_numeric_value(field: AdmittedNumericField, kind: AdmittedNumber) -> Option<u64> {
    let attempt = matches!(kind, AdmittedNumber::Attempt);
    match field {
        AdmittedNumericField::Missing if attempt => Some(0),
        AdmittedNumericField::Integer(value) => {
            let value = unsigned_value(value)?;
            if attempt && value > u32::MAX as u64 {
                None
            } else {
                Some(value)
            }
        }
        AdmittedNumericField::Missing | AdmittedNumericField::Other => None,
    }
}

/// Rule — Compare the observed and expected statuses, preserving the first refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires observed.is_ok() ==> expected.requires(()) && single_status_text_answer(expected),
    ensures admitted_status_read_rule(observed, expected, result)
))]
pub fn read_admitted_status<E>(
    observed: Result<&str, E>,
    expected: impl FnOnce() -> Result<&'static str, E>,
) -> Result<bool, E> {
    let observed = observed?;
    Ok(observed == expected()?)
}

/// Rule — Only Revive and image update use the retained-epoch decoder and its historical absence.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires
        (kind is ReviveSandbox || kind is UpdateSandboxImage) ==> retained.requires(()) && single_retained_epoch_answer(retained),
        !(kind is ReviveSandbox || kind is UpdateSandboxImage) ==> required.requires(()) && single_required_epoch_answer(required),
    ensures admitted_owner_epoch_rule(kind, retained, required, result)
))]
pub fn admitted_owner_epoch<E>(
    kind: MajorOpKind,
    retained: impl FnOnce() -> Result<Option<i64>, E>,
    required: impl FnOnce() -> Result<u64, E>,
) -> Result<u64, E> {
    if matches!(
        kind,
        MajorOpKind::ReviveSandbox | MajorOpKind::UpdateSandboxImage
    ) {
        Ok(match retained()? {
            None => 0,
            Some(epoch) if epoch >= 0 => epoch as u64,
            // Preserve the original representation for signed adapter inputs.
            Some(epoch) => (epoch - i64::MIN) as u64 + (i64::MAX as u64 + 1),
        })
    } else {
        required()
    }
}

/// Rule — Admit a lookup only for the stored Sandbox's shard.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures admitted_shard_match_rule(requested, sandbox, matches)))]
pub fn admitted_shard_matches(requested: u16, sandbox: u16) -> bool {
    requested == sandbox
}

/// Rule — Read the sampled clock only after a valid operation and retain both exact values.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires operation.is_ok() ==> clock.requires(()) && single_clock_sample_answer(clock),
    ensures admitted_clock_read_rule(operation, clock, result)
))]
pub fn read_admitted_with_clock<O, E>(
    operation: Result<O, E>,
    clock: impl FnOnce() -> Result<i64, E>,
) -> Result<(O, i64), E> {
    let operation = operation?;
    let clock = clock()?;
    Ok((operation, clock))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AdmittedQuery<'a> {
    pub id: (&'static str, &'a str),
    pub shard: (&'static str, i32),
    pub status: (&'static str, [&'static str; 4]),
    pub phase: (&'static str, [&'static str; 2]),
    pub retry: (&'static str, &'static str, &'static str),
}

/// Query the exact Sandbox and shard in a recoverable phase, at its server-side retry time.
#[cfg_attr(verus_keep_ghost, verus_spec(query => ensures admitted_query_rule(id, shard, query)))]
pub fn admitted_query(id: &str, shard: u16) -> AdmittedQuery<'_> {
    AdmittedQuery {
        id: ("_id", id),
        shard: ("shard_id", shard as i32),
        status: ("status", ["provisioning", "pausing", "reviving", "rotating"]),
        phase: ("op_lease.phase", ["executing", "fencing_rollback"]),
        retry: ("op_retry_at_ms", "$op_retry_at_ms", "$lte"),
    }
}
