//! Bounded diagnostics for one atomic Workspace initialization.
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("workspace_prepare_observation_spec.rs");

mod scope;
pub use scope::{initialize_rpc, inspection, invalid_receipt, native_transport, observe};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum Stage {
    RuntimeInspection,
    PrepareRpc,
    ReceiptValidation,
    RecoveryRpc,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum Code {
    RepositoryConnectionRequired,
    RepositoryUnavailable,
    RepositoryRefNotFound,
    RepositoryArchiveUnavailable,
    RepositorySourceInvalid,
    RepositorySourceUnavailable,
    RepositorySourceIo,
    WorkspacePrepareIndeterminate,
    WorkspacePrepareOutcomeUnknown,
    WorkspaceRecoveryIneligible,
    WorkspaceRecoveryIoFailed,
    WorkspaceRecoveryPublicationPending,
    WorkspaceRecoveryAttemptFailed,
    Transport,
    Local,
    InvalidReceipt,
    Unknown,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct Observation {
    pub stage: Stage,
    pub code: Code,
    /// Present only when received in a correlated wire failure.
    pub wire_retryable: Option<bool>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InitializationPlan {
    Direct,
    MarkTransport,
}

// Rule — Only a scoped observer attaches its transport marker to initialization.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures workspace_initialization_rule(observing, plan),
))]
pub fn initialization_plan(observing: bool) -> InitializationPlan {
    if observing {
        InitializationPlan::MarkTransport
    } else {
        InitializationPlan::Direct
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub enum ObservationEvent {
    NativeTransport { initializing: bool },
    Inspection,
    InvalidReceipt,
}

// Rule — Record precisely the local diagnostics for this event, without a wire retryability claim.
#[cfg_attr(verus_keep_ghost, verus_spec(observation =>
    ensures workspace_observation_rule(event, observation),
))]
pub fn observation_for(event: ObservationEvent) -> Option<Observation> {
    let (stage, code) = match event {
        ObservationEvent::NativeTransport { initializing: true } => {
            (Stage::PrepareRpc, Code::Transport)
        }
        ObservationEvent::NativeTransport {
            initializing: false,
        } => return None,
        ObservationEvent::Inspection => (Stage::RuntimeInspection, Code::Local),
        ObservationEvent::InvalidReceipt => (Stage::ReceiptValidation, Code::InvalidReceipt),
    };
    Some(Observation {
        stage,
        code,
        wire_retryable: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn records_transport_failures_only_during_workspace_initialization() {
        let (_, observed) = observe(initialize_rpc(async {
            native_transport();
        }))
        .await;
        assert_eq!(
            observed,
            Some(Observation {
                stage: Stage::PrepareRpc,
                code: Code::Transport,
                wire_retryable: None,
            })
        );
        let (_, observed) = observe(async { native_transport() }).await;
        assert_eq!(observed, None);
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for Stage { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for Stage { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for Code { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for Code { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for Observation { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for Observation { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
