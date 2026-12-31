use cma_sandbox_domain::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FailedAdmissionHistory<'a> {
    pub sandbox: &'a str,
    pub sandbox_field: &'static str,
    pub kind_field: &'static str,
    pub membership: &'static str,
    pub boundaries: [&'static str; 4],
    pub sequence_field: &'static str,
    pub sequence_order: i32,
    pub limit: i64,
}

/// Retain the latest three lifecycle boundaries on the original Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(query => ensures failed_admission_history_rule(sandbox, query)))]
pub fn failed_admission_history(sandbox: &str) -> FailedAdmissionHistory<'_> {
    FailedAdmissionHistory {
        sandbox,
        sandbox_field: "sandbox_id",
        kind_field: "record.kind.type",
        membership: "$in",
        boundaries: [
            "status_changed",
            "runtime_recovery_admitted",
            "revived",
            "rotated",
        ],
        sequence_field: "seq",
        sequence_order: -1,
        limit: 3,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AppliedAdmissionReceipt<'a> {
    pub sandbox: &'a str,
    pub sandbox_field: &'static str,
    pub command_field: &'static str,
    pub time_field: &'static str,
    pub queued_field: &'static str,
    pub status_field: &'static str,
    pub disposition_field: &'static str,
    pub command: &'static str,
    pub at: &'a str,
    pub queued: bool,
    pub status: &'static str,
    pub disposition: &'static str,
    pub limit: i64,
}

/// Only Pause, Revive and Retire have a command receipt at the selected boundary time.
#[cfg_attr(verus_keep_ghost, verus_spec(query =>
    ensures applied_admission_receipt_rule(sandbox, status, at, query)
))]
pub fn applied_admission_receipt<'a>(
    sandbox: &'a str,
    status: SandboxStatus,
    at: &'a str,
) -> Option<AppliedAdmissionReceipt<'a>> {
    let command = match status {
        SandboxStatus::Pausing => "pause",
        SandboxStatus::Reviving => "revive",
        SandboxStatus::Retiring => "retire",
        _ => return None,
    };
    Some(AppliedAdmissionReceipt {
        sandbox,
        sandbox_field: "sandbox_id",
        command_field: "record.envelope.command",
        time_field: "record.status.at",
        queued_field: "queued",
        status_field: "record.status.status",
        disposition_field: "record.status.disposition",
        command,
        at,
        queued: false,
        status: "applied",
        disposition: "scheduled",
        limit: 2,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ExecutingReceiptLookup<'a> {
    pub ids: Vec<&'a str>,
    pub field: &'static str,
    pub set_operator: &'static str,
    pub batch_size: u32,
}

/// Fetch exactly the available command IDs, keeping room for the exhausted cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(query => ensures executing_receipt_lookup_rule(ids@, max_page, query)))]
pub fn executing_receipt_lookup(
    ids: Vec<&str>,
    max_page: u16,
) -> Option<ExecutingReceiptLookup<'_>> {
    if ids.is_empty() {
        return None;
    }
    Some(ExecutingReceiptLookup {
        ids,
        field: "_id",
        set_operator: "$in",
        batch_size: max_page as u32 + 1,
    })
}

/// Only the exact current snapshot permits historical reads. Keep its decoder error.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires
        row matches Some(value) ==> decode.requires((value,)) && one_snapshot_reading(decode, value),
        forall |value: T, decoded: S| row == Some(value) && #[trigger] decode.ensures((value,), Ok(decoded))
            ==> same.requires((&decoded, requested)) && one_snapshot_answer(same, decoded, requested),
    ensures failed_admission_snapshot_rule(row, requested, decode, same, result)
))]
pub fn matches_failed_admission_snapshot<T, S, E>(
    row: Option<T>,
    requested: &S,
    decode: impl FnOnce(T) -> Result<S, E>,
    same: impl FnOnce(&S, &S) -> bool,
) -> Result<bool, E> {
    let Some(row) = row else {
        return Ok(false);
    };
    let decoded = decode(row)?;
    Ok(same(&decoded, requested))
}
