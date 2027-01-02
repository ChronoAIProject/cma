use cma_core_store::credit_standing::{
    owner_pause::credit_pause_cause, CreditStopAction, CreditStopTarget,
};
use cma_operation_runner::fenced_timeout::turn_rules::{
    turn_retained_credit, RetainedCreditRead, RetainedCreditRefusal,
};
use layer2_core::resource_access::ResourcePolicyFence;
use layer2_core::sandbox::agent_io::{
    command_key_digest, AdmittedAgentCommand, AgentCommand, AgentSourceKind, CommandDispatch,
    CommandLedgerError,
};
use layer2_core::{SandboxId, SubjectId};
use mongodb::{
    bson::{doc, Document},
    options::{FindOneOptions, ReadConcern},
    ClientSession,
};
use serde::Deserialize;

use crate::store::credit_stop::{
    matches_active_interrupt, matches_active_target, sandbox_key, CreditInterruptAuthority,
};
use crate::store::MongoSandboxStore;

use super::super::read_turn_cancel;
use super::{attempt_key, control_key, read_control_resources, records, ApplyError, CREDIT_ACTOR};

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

// formal: open — Preserve the exact BSON marker, decode, binding, dispatch and command identity order. | cma_operation_runner::fenced_timeout::turn_rules::turn_retained_credit | credit_interrupt_authority_uses_the_committed_target_after_top_up
pub(in crate::store::agent_commands) fn retained_credit_stop(
    row: &Document,
    record: &AdmittedAgentCommand,
) -> Result<Option<CreditInterruptAuthority>, CommandLedgerError> {
    let cancel_row = row
        .get("turn_cancel")
        .map(|value| value.as_document().ok_or(()))
        .transpose();
    let dispatch = cancel_row
        .ok()
        .flatten()
        .and_then(|cancel| cancel.get("credit_stop_dispatch"));
    let value = match credit_interrupt_marker(
        cancel_row.map(|cancel| cancel.and_then(|doc| doc.get("credit_stop"))),
        dispatch.is_some(),
    ) {
        CreditInterruptMarker::Ordinary => return Ok(None),
        CreditInterruptMarker::Credit(value) => value,
        CreditInterruptMarker::Corrupt => return Err(CommandLedgerError::Corrupt),
    };
    let saved: CreditReservation = decode_retained_credit(mongodb::bson::deserialize_from_bson(value.clone()))?;
    let (binding, cancel) = turn_retained_credit(RetainedCreditRead::RequireBinding(
        read_turn_cancel(row, record),
    ))
    .map_err(retained_credit_binding_error)?;
    let dispatched: Option<CommandDispatch> = decode_retained_credit(
        dispatch
            .map(|value| mongodb::bson::deserialize_from_bson(value.clone()))
            .transpose(),
    )?;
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
    let prefix = decode_retained_credit(sandbox_key(episode, &target))?;
    let original = decode_retained_credit(control_key(&prefix, &target))?;
    let key = attempt_key(&original, saved.attempt);
    let policy = ResourcePolicyFence {
        sandbox_id: target.sandbox.clone(),
        sandbox_created_at: target.sandbox_created_at.clone(),
        policy_revision: saved.policy_revision,
    };
    let matches = credit_interrupt_identity_matches(
        CreditInterruptIdentity {
            source_reference: &format!("credit-stop:{prefix}"),
            command: &format!("cmd_credit_{prefix}_{key}"),
            authority: &format!("credit-stop:{key}"),
            correlation: &key,
            key_digest: &command_key_digest(&key)?,
            policy: policy.policy_revision,
        },
        CreditInterruptIdentity {
            source_reference: &envelope.source.reference,
            command: envelope.command_id.as_str(),
            authority: &envelope.authorization.authority_id,
            correlation: &envelope.correlation_id,
            key_digest: &record.key_sha256,
            policy: envelope.authorization.policy_revision,
        },
        CreditInterruptFacts {
            valid_episode: credit_pause_cause(episode.0, episode.1, episode.2, Some(episode.2))
                .is_some(),
            interrupt: envelope.command == AgentCommand::Interrupt,
            owner: &envelope.owner,
            payer: &payer,
            actor: &envelope.actor,
            internal_subject: CREDIT_ACTOR,
            api_source: envelope.source.kind == AgentSourceKind::Api,
            has_grant: envelope.authorization.grant_revision.is_some(),
            has_replay_principal: envelope.authorization.replay_principal.is_some(),
        },
        dispatched.as_ref(),
        record.work.dispatch.as_ref(),
        CommandDispatch::eq,
    );
    turn_retained_credit::<_, CommandLedgerError>(RetainedCreditRead::Identity { matches, value: () })
        .map_err(retained_credit_binding_error)?;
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

// formal: open — Convert only a private decode or derived coordinate failure to the stored Corrupt result.
fn decode_retained_credit<T, E>(decoded: Result<T, E>) -> Result<T, CommandLedgerError> {
    turn_retained_credit(RetainedCreditRead::Decode(decoded)).map_err(|_| CommandLedgerError::Corrupt)
}

// formal: open — Materialize the exact proved refusal from the retained binding.
fn retained_credit_binding_error(error: RetainedCreditRefusal<CommandLedgerError>) -> CommandLedgerError {
    match error {
        RetainedCreditRefusal::Corrupt => CommandLedgerError::Corrupt,
        RetainedCreditRefusal::Binding(original) => original,
    }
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
        read_in_session(self, candidate, &mut snapshot, true)
            .await
            .map_err(super::super::read_error)
    }

    // formal: blocked — Rebind a committed Interrupt to its original response and exact live custody. | MongoDB driver | Read durable reservation, source command and actual current Agent/Sandbox on the caller's session. | credit_pause_verifies_exact_settled_interrupt
    pub(crate) async fn read_credit_interrupt_authority_in_session(
        &self,
        candidate: &AdmittedAgentCommand,
        session: &mut ClientSession,
    ) -> Result<Option<CreditInterruptAuthority>, CommandLedgerError> {
        read_in_session(self, candidate, session, false)
            .await
            .map_err(super::super::read_error)
    }
}

// formal: blocked — Read the original command and resource custody on the supplied session. | MongoDB driver | Check credit_interrupt_candidate_matches, credit_interrupt_live_custody and credit_interrupt_live_source_matches on the original binding. | credit_interrupt_authority_uses_the_committed_target_after_top_up
async fn read_in_session(
    store: &MongoSandboxStore,
    candidate: &AdmittedAgentCommand,
    session: &mut ClientSession,
    standalone_snapshot: bool,
) -> Result<Option<CreditInterruptAuthority>, ApplyError> {
    let envelope = &candidate.receipt.envelope;
    let row = store
        .agent_commands
        .find_one(doc! { "_id": envelope.command_id.as_str() })
        .with_options(
            FindOneOptions::builder()
                .read_concern(standalone_snapshot.then(ReadConcern::snapshot))
                .build(),
        )
        .session(&mut *session)
        .await?
        .ok_or(CommandLedgerError::StaleClaim)?;
    let record = records::read(&row)?;
    let Some(authority) = retained_credit_stop(&row, &record)? else {
        return Ok(None);
    };
    if !credit_interrupt_candidate_matches(
        &record.receipt,
        &candidate.receipt,
        &record.queue_deadline,
        &candidate.queue_deadline,
        record.status.is_terminal(),
        PartialEq::eq,
    ) {
        return Err(CommandLedgerError::StaleClaim.into());
    }
    let (binding, cancel) = read_turn_cancel(&row, &record)?.ok_or(CommandLedgerError::Corrupt)?;
    let (_, agent, parent, policy, _) = read_control_resources(
        store,
        &envelope.agent_id,
        None,
        session,
        standalone_snapshot,
    )
    .await?;
    let policy = policy
        .as_ref()
        .map(crate::store::resource_access::read_inventory_policy)
        .transpose()
        .map_err(|_| CommandLedgerError::Corrupt)?;
    if !credit_interrupt_live_custody(
        matches_active_target(authority.payer.as_str(), &authority.target, &parent),
        matches_active_interrupt(authority.payer.as_str(), &authority.target, &agent),
        policy.as_ref().map_or(0, |policy| policy.revision),
        authority.policy.policy_revision,
        policy
            .as_ref()
            .map(|policy| policy.personal_owner_of(&parent) == Ok(true)),
    ) {
        return Err(CommandLedgerError::StaleClaim.into());
    }
    let source = store
        .agent_commands
        .find_one(doc! { "_id": binding.response_command_id.as_str() })
        .with_options(
            FindOneOptions::builder()
                .read_concern(standalone_snapshot.then(ReadConcern::snapshot))
                .build(),
        )
        .session(&mut *session)
        .await?
        .ok_or(CommandLedgerError::Corrupt)?;
    let source = records::read(&source)?;
    binding.validate_response(&record, &source)?;
    if !credit_interrupt_live_source_matches(
        source.status.is_terminal(),
        source
            .work
            .dispatch
            .as_ref()
            .map(|dispatch| dispatch.runtime_generation),
        cancel.runtime_generation,
    ) {
        return Err(CommandLedgerError::StaleClaim.into());
    }
    Ok(Some(authority))
}
use cma_core_store::credit_standing::owner_pause::interrupt_authority::{
    credit_interrupt_candidate_matches, credit_interrupt_identity_matches,
    credit_interrupt_live_custody, credit_interrupt_live_source_matches, credit_interrupt_marker,
    CreditInterruptFacts, CreditInterruptIdentity, CreditInterruptMarker,
};
