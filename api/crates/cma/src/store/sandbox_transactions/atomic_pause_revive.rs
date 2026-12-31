//! Admission for numbered lifecycle operations on a retained Sandbox home.

use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::sandbox_transactions::ApplyError;
use cma_am_mongo_primitives::guarded::GuardedWriteError;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, Sandbox, SandboxReviveCause, Worktree};
use layer3_adapter::wire::v4::RetainedDirectoryTombstone;
use mongodb::bson::{self, doc, Bson, Document};
use serde::{Deserialize, Serialize};

#[path = "atomic_pause_revive/admission.rs"]
mod admission;
#[path = "atomic_pause_revive/agents.rs"]
mod agents;
#[path = "atomic_pause_revive/command.rs"]
mod command;
#[path = "atomic_pause_revive/credit.rs"]
mod credit;
#[cfg(test)]
#[path = "atomic_pause_revive/credit_tests.rs"]
mod credit_tests;
#[path = "atomic_pause_revive/dispatch.rs"]
mod dispatch;
#[path = "atomic_pause_revive/pause.rs"]
mod pause;
#[path = "atomic_pause_revive/permits.rs"]
mod permits;
#[path = "atomic_pause_revive/readback.rs"]
mod readback;
#[path = "atomic_pause_revive/revive.rs"]
mod revive;
#[path = "atomic_pause_revive/rollback.rs"]
mod rollback;
#[path = "atomic_pause_revive/roster.rs"]
mod roster;

pub(in crate::store) use command::retained_command_epoch;
pub(in crate::store) use revive::retained_revive_fields;

pub(in crate::store) const RETAINED_OPERATION_RESET_FIELDS: &[&str] = &[
    "op_retry_at_ms",
    "op_rollback_cause",
    "op_committed_phase",
    crate::store::agent_commands::binding::REVIVE_TRIGGER_COMMAND,
    "op_revive_dispatch",
    "op_revive_receipt_sha256",
    "op_revive_receiver_predecessor",
    "op_revive_rollback_sha256",
    "op_revive_rollback_suspend_permit",
    "op_runtime_transition_permit",
    "op_pause_receipt_sha256",
];

/// A caller that admits a Paused image update supplies its authorized target,
/// as well as the operation identity its request receipt will retain.
pub(in crate::store) struct SameImageRevive<'a> {
    pub operation_id: &'a str,
    pub owner_member: &'a str,
    pub owner_epoch: u64,
    pub cause: SandboxReviveCause,
    pub at: &'a str,
    pub pending_followup_update: Option<&'a str>,
}

pub(in crate::store) struct RetainedPause<'a> {
    pub operation_id: &'a str,
    pub owner_member: &'a str,
    pub owner_epoch: u64,
    pub at: &'a str,
    pub cause: RetainedPauseCause<'a>,
    pub notice: Option<String>,
}

pub(in crate::store) enum RetainedPauseCause<'a> {
    Manual,
    PrepaidFunding,
    Inactivity { eligible_at: &'a str },
    SpendStop,
    CreditStop(credit::GuardedCreditPause<'a>),
}

/// The boot and payload that are authorized to receive one retained reopen.
/// A renewed lease can repeat this dispatch. A replacement boot cannot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReviveBatchDispatch {
    pub runtime_id: String,
    pub boot_id: String,
    pub home_identity: String,
    pub payload_sha256: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tombstones: Vec<RetainedDirectoryTombstone>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReviveCredentialRenewal {
    generation: u64,
    scope_sha256: String,
}

impl ReviveCredentialRenewal {
    fn admitted(row: &Document, sandbox: &Sandbox) -> Result<Option<u64>, ApplyError> {
        let Some(value) = row
            .get("op_revive_credential_renewal")
            .filter(|value| *value != &Bson::Null)
        else {
            return Ok(None);
        };
        let renewal: Self = bson::deserialize_from_bson(value.clone())
            .map_err(|error| corrupt(error.to_string()))?;
        if sandbox.credential.next_generation() != Some(renewal.generation)
            || renewal.scope_sha256 != Self::scope_fingerprint(sandbox)?
        {
            return Err(conflict());
        }
        Ok(Some(renewal.generation))
    }

    fn capture(sandbox: &Sandbox, deadline_at_ms: i64) -> Result<Option<Self>, ApplyError> {
        let credential = &sandbox.credential;
        if !credential.source.is_managed() {
            return Ok(None);
        }
        let deadline = u64::try_from(deadline_at_ms.div_euclid(1_000)).map_err(|_| conflict())?;
        let current_is_usable = credential
            .current
            .as_ref()
            .and_then(|current| layer2_core::seconds_from_rfc3339(&current.expires_at))
            .is_some_and(|expires_at| expires_at > deadline);
        if current_is_usable && !sandbox.needs_service_access_credential() {
            return Ok(None);
        }
        Ok(Some(Self {
            generation: credential.next_generation().ok_or_else(conflict)?,
            scope_sha256: Self::scope_fingerprint(sandbox)?,
        }))
    }

    fn scope_fingerprint(sandbox: &Sandbox) -> Result<String, ApplyError> {
        let credential = &sandbox.credential;
        layer2_core::profiles::content_digest(&(
            &credential.source,
            credential.effective_reaches(),
            credential.selected_connection(),
            credential.service_access_generation_floor(),
        ))
        .map_err(|error| corrupt(error.to_string()))
    }
}

pub(crate) struct RetainedReviveInputs {
    pub(crate) lease: ActiveOpLease,
    pub(crate) sandbox: Sandbox,
    pub(crate) slots: Vec<(Agent, Worktree)>,
    pub(crate) tombstones: Vec<RetainedDirectoryTombstone>,
    pub(crate) credential_renewal: Option<u64>,
}

pub(crate) struct CurrentRevivePublication {
    pub(crate) lease: ActiveOpLease,
    pub(crate) sandbox: Sandbox,
    pub(crate) agents: Vec<layer2_core::sandbox::Agent>,
    pub(crate) runtime: layer3_adapter::RuntimeHandle,
    pub(crate) receiver: layer3_adapter::wire::v4::RuntimeIdentity,
    pub(crate) credential_renewal: Option<u64>,
}

enum RetainedPermit {
    Forward,
    ReviveRollback,
}

#[derive(Clone, Copy)]
pub(in crate::store) enum RetainedAgentPublication<'a> {
    PauseAdmission,
    PauseCancellation,
    UpdateAdmission,
    Revive(Option<&'a Document>, &'a str, Option<&'a ActiveOpLease>),
    UpdateTarget(Option<&'a Document>, &'a str),
    UpdateRollback(Option<&'a Document>, &'a str),
}

impl<'a> RetainedAgentPublication<'a> {
    fn effect(self) -> &'static str {
        match self {
            Self::PauseAdmission => "pause.park_agent",
            Self::PauseCancellation => "pause.restore_agent",
            Self::UpdateAdmission => "update.park_agent",
            Self::Revive(..) => "revive.publish_agent",
            Self::UpdateTarget(..) => "update.publish_target_agent",
            Self::UpdateRollback(..) => "update.publish_rollback_agent",
        }
    }

    fn attachment(self) -> Option<Option<&'a Document>> {
        match self {
            Self::PauseAdmission | Self::PauseCancellation | Self::UpdateAdmission => None,
            Self::Revive(attachment, ..)
            | Self::UpdateTarget(attachment, _)
            | Self::UpdateRollback(attachment, _) => Some(attachment),
        }
    }
}

// The previous Paused parent identifies the operation that parked its child.
// Capture this before replacing the parent's lease with Op 7. When retrying
// Revive after a rolled-back Revive, keep and revalidate the original parking
// operation (PauseSandbox / UpdateSandboxImage) so paused children and
// owner-stopped closure proofs still match on retry.
fn revive_predecessor(
    row: &Document,
    source: &Sandbox,
) -> Result<Option<ActiveOpLease>, ApplyError> {
    let predecessor = source.operation_lease().filter(|previous| {
        source.status == SandboxStatus::Paused
            && matches!(
                previous.op_kind,
                MajorOpKind::PauseSandbox
                    | MajorOpKind::ReviveSandbox
                    | MajorOpKind::UpdateSandboxImage
            )
    });
    match predecessor {
        Some(previous)
            if previous.op_kind == MajorOpKind::ReviveSandbox
                && previous.phase == OpExecPhase::FencingRollback =>
        {
            let value = match row.get("op_revive_predecessor_operation") {
                Some(Bson::Null) => return Ok(None),
                Some(value) => value,
                None => return Err(conflict()),
            };
            let prior: ActiveOpLease = bson::deserialize_from_bson(value.clone())
                .map_err(|error| corrupt(error.to_string()))?;
            if !matches!(
                prior.op_kind,
                MajorOpKind::PauseSandbox | MajorOpKind::UpdateSandboxImage
            ) || prior.op_fence >= previous.originating_fence()
            {
                return Err(conflict());
            }
            Ok(Some(prior))
        }
        other => Ok(other.cloned()),
    }
}

fn command_apply_error(error: crate::store::agent_commands::ApplyError) -> ApplyError {
    match error {
        crate::store::agent_commands::ApplyError::Domain(error) => {
            ApplyError::Domain(crate::store::agent_commands::binding::domain_error(error))
        }
        crate::store::agent_commands::ApplyError::Driver(error) => ApplyError::Driver(error),
    }
}

pub(super) fn numeric_matches(value: &Bson, expected: i64) -> bool {
    match value {
        Bson::Int32(value) => i64::from(*value) == expected,
        Bson::Int64(value) => *value == expected,
        _ => false,
    }
}

fn executing_before_deadline() -> Document {
    doc! { "$expr": { "$lt": [{ "$toLong": "$$NOW" }, "$op_lease.deadline_at_ms"] } }
}

fn retained_publication_filter(
    ctx: &OperationContext,
    status: SandboxStatus,
    receipt: Document,
) -> Result<Document, SandboxStoreError> {
    let mut filter = crate::store::work_schema::sandbox_phase_filter(
        status.as_str(),
        ctx,
        OpExecPhase::Executing,
        false,
    )?;
    filter.extend(receipt);
    Ok(filter)
}

fn db_unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

fn domain_error(error: ApplyError) -> SandboxStoreError {
    match error {
        ApplyError::Domain(error) => error,
        ApplyError::Driver(error) => db_unavailable(error),
    }
}

pub(super) fn guarded_error(error: GuardedWriteError) -> ApplyError {
    match error {
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
        GuardedWriteError::Invalid(message) => corrupt(message),
    }
}

pub(super) fn conflict() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Conflict)
}

pub(super) fn corrupt(message: String) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(message))
}
