//! Persisted identity for a reserved runtime generation.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxRuntimeProvisionReservation {
    pub operation_id: String,
    pub generation: u64,
}
