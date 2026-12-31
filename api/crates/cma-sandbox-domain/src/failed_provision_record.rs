//! Exact custody of a failed unpublished provisioning attempt.

use serde::{Deserialize, Serialize};

use cma_types::SubjectId;

use crate::home_recovery_records::SandboxHomeRecovery;
use crate::lease::ActiveOpLease;
use crate::runtime_binding::{same_runtime_binding, RuntimeBinding};
use crate::runtime_reservation::SandboxRuntimeProvisionReservation;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("failed_provision_record_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct SandboxFailedRuntimeProvision {
    pub owner: SubjectId,
    pub reservation: SandboxRuntimeProvisionReservation,
    pub operation: ActiveOpLease,
    pub source: RuntimeBinding,
    pub home: SandboxHomeRecovery,
}

/// Compare the exact failed provision authority retained by a generic save.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures failed_provision_preservation_rule(current, next, equal)))]
pub fn failed_provision_preserved(
    current: Option<&SandboxFailedRuntimeProvision>,
    next: Option<&SandboxFailedRuntimeProvision>,
) -> bool {
    match (current, next) {
        (None, None) => true,
        (Some(current), Some(next)) => {
            let same_pause = match (&current.home.resume_pause, &next.home.resume_pause) {
                (None, None) => true,
                (Some(current), Some(next)) => match (&current.notice, &next.notice) {
                    (None, None) => true,
                    (Some(current), Some(next)) => current.as_str() == next.as_str(),
                    _ => false,
                },
                _ => false,
            };
            current.owner.as_str() == next.owner.as_str()
                && current.reservation.operation_id.as_str()
                    == next.reservation.operation_id.as_str()
                && current.reservation.generation == next.reservation.generation
                && current.operation.renews(&next.operation)
                && next.operation.renews(&current.operation)
                && same_runtime_binding(&current.source, &next.source)
                && current.home.home_identity.as_str() == next.home.home_identity.as_str()
                && current.home.source_generation == next.home.source_generation
                && same_pause
        }
        _ => false,
    }
}
