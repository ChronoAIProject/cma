use cma_core_store::credit_standing::{
    owner_pause::credit_pause_cause, CreditStopAction, CreditStopTarget,
};
use layer2_core::resource_access::{ResourceActor, ResourceOwner, ResourcePolicyFence};
use layer2_core::sandbox::agent_io::{
    command_key_digest, AdmittedAgentCommand, AgentCommand, AgentSourceKind, CommandDispatch,
    CommandLedgerError,
};
use layer2_core::{SandboxId, SubjectId};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};
use serde::Deserialize;

use crate::store::credit_stop::{
    matches_active_interrupt, matches_active_target, sandbox_key, CreditInterruptAuthority,
};
use crate::store::MongoSandboxStore;

use super::super::read_turn_cancel;
use super::{attempt_key, control_key, control_resources, records, ApplyError, CREDIT_ACTOR};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreditReservation {
    payer: String,
    service: String,
    episode: u64,
    sandbox: SandboxId,
    sandbox_created_at: String,
    sandbox_runtime_generation: u64,
    policy_revision: u64,
    #[serde(default)]
    attempt: u64,
}

// formal: blocked — Decode the private credit reservation and verify the original command identity. | BSON codec | Bind the existing targeted-control receipt and typed episode to the same deterministic identifiers. | credit_pause_verifies_exact_settled_interrupt
pub(in crate::store::agent_commands) fn retained_credit_stop(
    row: &Document,
    record: &AdmittedAgentCommand,
) -> Result<Option<CreditInterruptAuthority>, CommandLedgerError> {
    let Ok(cancel_row) = row.get_document("turn_cancel") else {
        return Ok(None);
    };
    let Some(value) = cancel_row.get("credit_stop") else {
        if cancel_row.contains_key("credit_stop_dispatch") {
            return Err(CommandLedgerError::Corrupt);
        }
        return Ok(None);
    };
    let saved: CreditReservation = mongodb::bson::deserialize_from_bson(value.clone())
        .map_err(|_| CommandLedgerError::Corrupt)?;
    let Some((binding, cancel)) = read_turn_cancel(row, record)? else {
        return Err(CommandLedgerError::Corrupt);
    };
    let dispatched: Option<CommandDispatch> = cancel_row
        .get("credit_stop_dispatch")
        .map(|value| mongodb::bson::deserialize_from_bson(value.clone()))
        .transpose()
        .map_err(|_| CommandLedgerError::Corrupt)?;
    if dispatched != record.work.dispatch {
        return Err(CommandLedgerError::Corrupt);
    }
    let envelope = &record.receipt.envelope;
    let payer = SubjectId::new(saved.payer.as_str());
    let target = CreditStopTarget {
        sandbox: saved.sandbox,
        sandbox_created_at: saved.sandbox_created_at,
        runtime_generation: saved.sandbox_runtime_generation,
        action: CreditStopAction::Interrupt {
            agent: envelope.agent_id.clone(),
            agent_created_at: binding.agent_created_at.clone(),
            agent_runtime_generation: cancel.runtime_generation,
            turn: binding.turn_sequence,
        },
    };
    let episode = (&*saved.payer, &*saved.service, saved.episode);
    let prefix = sandbox_key(episode, &target).map_err(|_| CommandLedgerError::Corrupt)?;
    let original = control_key(&prefix, &target).map_err(|_| CommandLedgerError::Corrupt)?;
    let key = attempt_key(&original, saved.attempt);
    let policy = ResourcePolicyFence {
        sandbox_id: target.sandbox.clone(),
        sandbox_created_at: target.sandbox_created_at.clone(),
        policy_revision: saved.policy_revision,
    };
    if credit_pause_cause(episode.0, episode.1, episode.2, Some(episode.2)).is_none()
        || envelope.command != AgentCommand::Interrupt
        || envelope.owner
            != (ResourceOwner::Person {
                subject: payer.clone(),
            })
        || envelope.actor
            != (ResourceActor::Api {
                subject: SubjectId::new(CREDIT_ACTOR),
                delegation_id: None,
            })
        || envelope.source.kind != AgentSourceKind::Api
        || envelope.source.reference != format!("credit-stop:{prefix}")
        || envelope.command_id.as_str() != format!("cmd_credit_{prefix}_{key}")
        || envelope.authorization.authority_id != format!("credit-stop:{key}")
        || envelope.authorization.policy_revision != policy.policy_revision.max(1)
        || envelope.authorization.grant_revision.is_some()
        || envelope.authorization.replay_principal.is_some()
        || envelope.correlation_id != key
        || record.key_sha256 != command_key_digest(&key)?
    {
        return Err(CommandLedgerError::Corrupt);
    }
    Ok(Some(CreditInterruptAuthority {
        payer,
        service: saved.service,
        episode: saved.episode,
        target,
        response: binding.target(),
        command: binding.command_id,
        policy,
        attempt: saved.attempt,
    }))
}

impl MongoSandboxStore {
    // formal: blocked — Read admission and custody from one MongoDB snapshot. | MongoDB driver | Use the same durable credit authority reader as the write transaction. | credit_pause_verifies_exact_settled_interrupt
    pub(crate) async fn read_credit_interrupt_authority(
        &self,
        candidate: &AdmittedAgentCommand,
    ) -> Result<Option<CreditInterruptAuthority>, CommandLedgerError> {
        let mut snapshot = self
            .client
            .start_session()
            .snapshot(true)
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        self.read_credit_interrupt_authority_in_session(candidate, &mut snapshot)
            .await
    }

    // formal: blocked — Rebind a committed Interrupt to its original response and exact live custody. | MongoDB driver | Read durable reservation, source command and actual current Agent/Sandbox on the caller's session. | credit_pause_verifies_exact_settled_interrupt
    pub(crate) async fn read_credit_interrupt_authority_in_session(
        &self,
        candidate: &AdmittedAgentCommand,
        session: &mut ClientSession,
    ) -> Result<Option<CreditInterruptAuthority>, CommandLedgerError> {
        read_in_session(self, candidate, session)
            .await
            .map_err(super::super::read_error)
    }
}

// formal: blocked — Read the original command and resource custody on the supplied session. | MongoDB driver | Reuse the validated targeted binding and the exact Agent and Sandbox coordinate rules. | credit_interrupt_authority_uses_the_committed_target_after_top_up
async fn read_in_session(
    store: &MongoSandboxStore,
    candidate: &AdmittedAgentCommand,
    session: &mut ClientSession,
) -> Result<Option<CreditInterruptAuthority>, ApplyError> {
    let envelope = &candidate.receipt.envelope;
    let row = store
        .agent_commands
        .find_one(doc! { "_id": envelope.command_id.as_str() })
        .session(&mut *session)
        .await?
        .ok_or(CommandLedgerError::StaleClaim)?;
    let record = records::read(&row)?;
    let Some(authority) = retained_credit_stop(&row, &record)? else {
        return Ok(None);
    };
    if record.receipt != candidate.receipt
        || record.queue_deadline != candidate.queue_deadline
        || record.status.is_terminal()
    {
        return Err(CommandLedgerError::StaleClaim.into());
    }
    let (binding, cancel) = read_turn_cancel(&row, &record)?.ok_or(CommandLedgerError::Corrupt)?;
    let (_, agent, parent, policy, _) =
        control_resources::read(store, &envelope.agent_id, None, session).await?;
    let policy = policy
        .as_ref()
        .map(crate::store::resource_access::read_inventory_policy)
        .transpose()
        .map_err(|_| CommandLedgerError::Corrupt)?;
    if !matches_active_target(authority.payer.as_str(), &authority.target, &parent)
        || !matches_active_interrupt(authority.payer.as_str(), &authority.target, &agent)
        || policy.as_ref().map_or(0, |policy| policy.revision) != authority.policy.policy_revision
        || policy
            .as_ref()
            .is_some_and(|policy| policy.personal_owner_of(&parent) != Ok(true))
    {
        return Err(CommandLedgerError::StaleClaim.into());
    }
    let source = store
        .agent_commands
        .find_one(doc! { "_id": binding.response_command_id.as_str() })
        .session(&mut *session)
        .await?
        .ok_or(CommandLedgerError::Corrupt)?;
    let source = records::read(&source)?;
    binding.validate_response(&record, &source)?;
    if source.status.is_terminal()
        || source
            .work
            .dispatch
            .as_ref()
            .map(|dispatch| dispatch.runtime_generation)
            != Some(cancel.runtime_generation)
    {
        return Err(CommandLedgerError::StaleClaim.into());
    }
    Ok(Some(authority))
}
