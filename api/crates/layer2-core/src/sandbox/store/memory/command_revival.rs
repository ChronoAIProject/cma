use super::*;
use crate::sandbox::agent_io::{AdmissionReceipt, CommandRevivalAuthorization};

pub(super) fn validate(
    state: &mut State,
    proof: &CommandRevivalAuthorization,
    candidate: &Sandbox,
    at: &str,
    event: &SandboxEventKind,
) -> Result<AdmissionReceipt, SandboxStoreError> {
    super::bindings::require_conversation_authority(state, proof.binding_authority())?;
    let command = state
        .agent_commands
        .get(&proof.command().receipt.envelope.command_id)
        .ok_or(SandboxStoreError::Conflict)?;
    proof
        .require_command(command)
        .map_err(|_| SandboxStoreError::Conflict)?;
    let snapshot = super::resource_access::snapshot(state, &proof.target())
        .map_err(|_| SandboxStoreError::Conflict)?;
    proof
        .validate_snapshot(&snapshot)
        .map_err(|_| SandboxStoreError::Conflict)?;
    validate_command_revival_transition(&snapshot.lineage.sandbox, candidate, at, event, None)?;
    let resources = proof
        .authorization_audits()
        .map_err(|_| SandboxStoreError::Conflict)?;
    let audit = crate::sandbox::agent_io::CommandAuthorizationAudit::new(
        command,
        crate::sandbox::agent_io::CommandAuthorizationEffect::Revival {
            sandbox_revision: candidate.revision,
        },
        resources,
    )
    .map_err(|_| SandboxStoreError::Conflict)?;
    let receipt = command.receipt.clone();
    super::command_audit::append(state, audit).map_err(|_| SandboxStoreError::Conflict)?;
    Ok(receipt)
}

/// Park the authorized trigger under the native Revive candidate's lock.
// formal: open — Check the actual authorized command and ordered lane, clear matching expired custody and advance the ledger revision.
pub(super) fn park_native_trigger(
    state: &mut State,
    receipt: &AdmissionReceipt,
) -> Result<(), SandboxStoreError> {
    use super::super::lifecycle_command_origin::{
        trigger_parking, TriggerCommand, TriggerLane, TriggerLease, TriggerParking,
    };
    let id = &receipt.envelope.command_id;
    let command = state
        .agent_commands
        .get_mut(id)
        .ok_or(SandboxStoreError::Conflict)?;
    let now = crate::now_rfc3339();
    if command.receipt != *receipt
        || !command.awaiting_claim(&now)
        || command.queue_expired(&now)
        || command.work.failure.is_some()
        || command.work.observation.is_some()
    {
        return Err(SandboxStoreError::Conflict);
    }
    let lane = state
        .agent_command_orders
        .get_mut(&receipt.envelope.agent_id);
    match trigger_parking(
        TriggerCommand {
            id: id.as_str(),
            order: receipt.agent_order,
            revision: command.revision,
            lease: command.work.lease.as_ref().map(TriggerLease::from),
        },
        lane.as_ref().map(|lane| TriggerLane {
            last_order: lane.last_order,
            lease: lane.lease.as_ref().map(TriggerLease::from),
        }),
    ) {
        TriggerParking::Conflict => return Err(SandboxStoreError::Conflict),
        TriggerParking::RevisionOverflow => {
            return Err(SandboxStoreError::Corrupt(
                "Revive command revision overflow".into(),
            ));
        }
        TriggerParking::Park {
            revision,
            clear_lane,
        } => {
            if clear_lane {
                lane.ok_or(SandboxStoreError::Conflict)?.lease = None;
            }
            command.work.lease = None;
            command.revision = revision;
        }
    }
    command
        .validate()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

impl<'a> From<&'a crate::sandbox::agent_io::CommandLease>
    for super::super::lifecycle_command_origin::TriggerLease<'a>
{
    fn from(lease: &'a crate::sandbox::agent_io::CommandLease) -> Self {
        Self {
            agent: lease.claim.agent_id.as_str(),
            command: lease.claim.command_id.as_str(),
            holder: lease.claim.holder.as_str(),
            fence: lease.claim.fence,
            until: lease.expires_at.as_str(),
        }
    }
}
