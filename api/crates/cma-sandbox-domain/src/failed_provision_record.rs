//! Exact custody of a failed unpublished provisioning attempt.

use serde::{Deserialize, Serialize};

use cma_types::SubjectId;

use crate::home_recovery_records::SandboxHomeRecovery;
use crate::lease::ActiveOpLease;
use crate::runtime_binding::RuntimeBinding;
use crate::runtime_reservation::SandboxRuntimeProvisionReservation;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxFailedRuntimeProvision {
    pub owner: SubjectId,
    pub reservation: SandboxRuntimeProvisionReservation,
    pub operation: ActiveOpLease,
    pub source: RuntimeBinding,
    pub home: SandboxHomeRecovery,
}
