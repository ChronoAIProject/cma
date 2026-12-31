use cma_sandbox_domain::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FailedAdmissionHistory<'a> {
    pub sandbox: &'a str,
    pub boundaries: [&'static str; 4],
    pub sequence_order: i32,
    pub limit: i64,
}

/// Retain the latest three lifecycle boundaries on the original Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(query => ensures failed_admission_history_rule(sandbox, query)))]
pub fn failed_admission_history(sandbox: &str) -> FailedAdmissionHistory<'_> {
    FailedAdmissionHistory {
        sandbox,
        boundaries: [
            "status_changed",
            "runtime_recovery_admitted",
            "revived",
            "rotated",
        ],
        sequence_order: -1,
        limit: 3,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AppliedAdmissionReceipt<'a> {
    pub sandbox: &'a str,
    pub command: &'static str,
    pub at: &'a str,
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
        command,
        at,
        limit: 2,
    })
}
