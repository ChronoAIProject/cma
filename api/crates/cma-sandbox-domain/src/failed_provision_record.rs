//! Exact custody of a failed unpublished provisioning attempt.

use serde::{Deserialize, Serialize};

use super::lifecycle::ActiveOpLease;
use super::{RuntimeBinding, SandboxHomeRecovery, SandboxRuntimeProvisionReservation};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxFailedRuntimeProvision {
    pub owner: crate::SubjectId,
    pub reservation: SandboxRuntimeProvisionReservation,
    pub operation: ActiveOpLease,
    pub source: RuntimeBinding,
    pub home: SandboxHomeRecovery,
}
