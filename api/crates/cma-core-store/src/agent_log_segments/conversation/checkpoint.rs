//! Scoped checkpoint domain validation; the root alone commits or aborts.
use crate::agent_log_segments::read_observation::ReadPort;
use crate::agent_log_segments::transaction_scope::TransactionIdentity;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    agent_io::{AdmittedAgentCommand, CommandLane},
    store::{
        AgentConversationCapacitySettlement, AgentConversationMutation, AgentMessageCheckpoint,
        AgentReopenGuard, SandboxStoreError, StaleTurnSettlement,
    },
    turn_timeout::TurnTimeoutSettlement,
    Agent, AgentLogEntry, AgentUpdateOutcome,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use super::{
    adoption, read_and_fence_checkpoint, require_replay, Applied, ConversationReceipt,
    ConversationWork, ReplayAuthority,
};
use crate::{
    agent_commands::lane_records,
    agent_log_segments::{
        capture::CaptureScope, log_store::agent_database, writer_commit::rules::stored_exactly,
        TransactionLogError,
    },
    checkpoint_replay_authority::replay_at_anchor,
    compared::rules::Compared,
    conversation_capacity_prefix::PrefixPersistenceError,
    conversation_publication::{checkpoint_refusal, TurnPublicationPort},
    CoreStore,
};

#[doc(hidden)]
pub mod rules;
use rules::{
    authority_plan, authority_source, checkpoint_open, checkpoint_unchanged, checkpoint_write,
    describes_work, reanchors, settles_once, settles_turn, updates_own_agent, CheckpointWrite,
    CheckpointedWork, CurrentAgent,
};

/// On whose authority a checkpoint is stored, with the proof of the last two.
pub type Authority =
    rules::Authority<Box<AgentReopenGuard>, Box<AgentConversationCapacitySettlement>>;

// formal: no decision — Return the conflict of a settlement that no longer fits.
fn conflict() -> TransactionLogError {
    SandboxStoreError::Conflict.into()
}

/// Fence the Agent that is reopened.
pub type FenceReopened<S> = for<'a> fn(
    &'a S,
    &'a Agent,
    &'a AgentReopenGuard,
    &'a mut ClientSession,
) -> BoxFuture<'a, Applied<()>>;

/// Settle the interrupt of a closed turn, then the response that completed it.
pub type SettleClosedTurn<S> = for<'a> fn(
    &'a S,
    &'a Agent,
    Option<u64>,
    &'a ConversationReceipt,
    &'a mut ClientSession,
) -> BoxFuture<'a, Applied<()>>;

/// What one stored checkpoint borrows from the application.
pub struct CheckpointWork<'c, S, P> {
    pub publication: ConversationWork<'c, S, P>,
    pub fence_reopened: FenceReopened<S>,
    pub settle_closed_turn: SettleClosedTurn<S>,
}

/// Write a settled command with its lane.
pub type WriteSettledCommand<S> = for<'a> fn(
    &'a S,
    &'a AdmittedAgentCommand,
    u64,
    &'a CommandLane,
    &'a mut ClientSession,
) -> BoxFuture<'a, Applied<()>>;

/// Where the command of a turn that passed its time limit is settled.
pub struct TurnCommandWork<'c, S> {
    pub orders: &'c Collection<Document>,
    pub write: WriteSettledCommand<S>,
}

/// Close a turn that passed its time limit, with the command that opened it.
// formal: core — Settle the command on its present lane, publish the closed turn once and write both. | MongoDB transaction and domain validation | The domain proof settles the command, and any refusal is a conflict. | agent_log_segments::conversation::checkpoint::rules::settles_once
pub async fn apply_turn_policy<A: TurnPublicationPort, P: ReadPort>(
    work: &CheckpointWork<'_, A, P>,
    command: TurnCommandWork<'_, A>,
    proof: &TurnTimeoutSettlement,
    scope: &mut impl CaptureScope<Identity = TransactionIdentity>,
) -> Applied<AdmittedAgentCommand> {
    let snapshot = proof.snapshot();
    let id = snapshot.agent.id.as_str();
    let lane = scope
        .find_agent(command.orders, doc! {"_id": id})
        .await
        .map_err(TransactionLogError::Driver)?
        .ok_or_else(conflict)?;
    let mut lane = lane_records::read(&lane, id).map_err(|_| conflict())?;
    let settled = proof.settle_command(&mut lane).map_err(|_| conflict())?;
    let (_, publication) = Box::pin(apply(
        work,
        (&snapshot.agent, None),
        snapshot.checkpoint.as_ref(),
        proof.checkpoint(),
        Some(proof.mutation()),
        &Authority::TurnPolicy,
        scope,
    ))
    .await?;
    if !settles_once(&Authority::TurnPolicy, publication.is_some()) {
        return Err(conflict());
    }
    (command.write)(
        work.publication.store.application,
        &settled,
        proof.command().revision,
        &lane,
        scope.session(),
    )
    .await?;
    Ok(settled)
}

/// Close a turn whose Runtime is gone.
// formal: core — Publish the closed turn once. | MongoDB transaction | The proof of the application names the turn and its owner. | agent_log_segments::conversation::checkpoint::rules::settles_once
pub async fn apply_stale_turn<A: TurnPublicationPort, P: ReadPort>(
    work: &CheckpointWork<'_, A, P>,
    proof: &StaleTurnSettlement,
    scope: &mut impl CaptureScope<Identity = TransactionIdentity>,
) -> Applied<()> {
    let snapshot = proof.snapshot();
    // The ordinary publication hook writes the current Mongo membership
    // and owner fences before appending. The root requires that they exist.
    let (_, publication) = Box::pin(apply(
        work,
        (&snapshot.agent, None),
        snapshot.checkpoint.as_ref(),
        proof.checkpoint(),
        Some(proof.mutation()),
        &Authority::StaleTurn,
        scope,
    ))
    .await?;
    if !settles_once(&Authority::StaleTurn, publication.is_some()) {
        return Err(conflict());
    }
    Ok(())
}

// formal: core — Acknowledge a repeated update, or store the next checkpoint with the work that it describes. | MongoDB transaction and domain validation | The domain functions compare updates and project a reopened Agent. Also decided by agent_log_segments::conversation::checkpoint::rules::authority_plan, agent_log_segments::conversation::checkpoint::rules::authority_source, agent_log_segments::conversation::checkpoint::rules::reanchors, agent_log_segments::conversation::checkpoint::rules::checkpoint_unchanged, agent_log_segments::conversation::checkpoint::rules::updates_own_agent, agent_log_segments::conversation::checkpoint::rules::describes_work, agent_log_segments::conversation::checkpoint::rules::settles_turn, agent_log_segments::conversation::checkpoint::rules::checkpoint_write, agent_log_segments::writer_commit::rules::stored_exactly. | agent_log_segments::conversation::checkpoint::rules::checkpoint_open
pub async fn apply<A: TurnPublicationPort, P: ReadPort>(
    work: &CheckpointWork<'_, A, P>,
    source: (&Agent, Option<&adoption::Prepared>),
    previous: Option<&AgentMessageCheckpoint>,
    next: &AgentMessageCheckpoint,
    mutation: Option<&AgentConversationMutation>,
    authority: &Authority,
    scope: &mut impl CaptureScope<Identity = TransactionIdentity>,
) -> Applied<(AgentUpdateOutcome, Option<ConversationReceipt>)> {
    let (current, adoption) = source;
    let store = work.publication.store;
    let core = CoreStore::new(agent_database(store));
    let plan = authority_plan(authority);
    let (guard, capacity) = match authority {
        Authority::Reopen(guard) => (Some(guard.as_ref()), None),
        Authority::Capacity(proof) => (None, Some(proof.as_ref())),
        _ => (None, None),
    };
    let moved = previous
        .filter(|_| mutation.is_none())
        .and_then(|value| value.reanchored(current));
    let reanchor = reanchors(
        mutation.is_some(),
        moved.as_ref(),
        next,
        <AgentMessageCheckpoint as PartialEq>::eq,
    );
    let replay_authority = plan.replays.then(|| ReplayAuthority {
        expected: mutation.map_or(current, |mutation| &mutation.agent),
        capacity: capacity.is_some(),
        repair_anchor: reanchor,
    });
    let (mut row, actual_agent, actual) =
        read_and_fence_checkpoint(store, &current.id, replay_authority, next, scope).await?;
    let found = CurrentAgent {
        agent: Compared {
            actual: &actual_agent,
            expected: current,
            equal: <Agent as PartialEq>::eq,
        },
        status: actual_agent.status,
        stored_generation: actual.as_ref().map(|saved| saved.runtime_generation),
        generation: current.conversation.runtime_generation,
    };
    if !checkpoint_open(guard.is_some(), found) {
        return Err(conflict());
    }
    if let Some(guard) = guard {
        (work.fence_reopened)(store.application, &actual_agent, guard, scope.session()).await?;
    }
    let project = |agent: &Agent| match guard {
        Some(guard) => guard.project(agent),
        None => Ok(agent.clone()),
    };
    // A repair is answered only by a stored checkpoint that has reached the position it asks for.
    if let Some(outcome) = replay_at_anchor(actual.as_ref(), next, reanchor)? {
        Box::pin(require_replay(
            store,
            mutation,
            next,
            capacity.is_some(),
            scope,
        ))
        .await?;
        return Ok((outcome, None));
    }
    if !checkpoint_unchanged(
        Compared {
            actual: &actual_agent,
            expected: current,
            equal: <Agent as PartialEq>::eq,
        },
        Compared {
            actual: &actual.as_ref(),
            expected: &previous,
            equal: PartialEq::eq,
        },
        current.status,
    ) {
        return Err(conflict());
    }
    if reanchor {
        core.write_message_checkpoint_from_row(
            current,
            &row,
            Some(next),
            scope.session(),
            store.application,
        )
        .await
        .map_err(checkpoint_refusal)?;
        return Ok((next.outcome.clone(), None));
    }
    let updated = mutation.map_or(current, |mutation| &mutation.agent);
    // Another Agent is refused before it is projected.
    if !updates_own_agent(updated.id.as_str(), current.id.as_str()) {
        return Err(conflict());
    }
    let facts = CheckpointedWork {
        mutation: mutation.is_some(),
        checkpoint: Compared {
            actual: next,
            expected: &project(updated)?,
            equal: AgentMessageCheckpoint::matches,
        },
        appended: next.outcome.appended.len(),
        closes_turn: next.outcome.turn_closed,
    };
    if !describes_work(facts) {
        return Err(conflict());
    }
    let mut publication = None;
    if let Some(mutation) = mutation {
        if let Some(proof) = capacity {
            proof.validate_snapshot(&actual_agent, actual.as_ref())?;
        }
        let receipt = Box::pin(super::apply(
            authority_source(authority, &mut row),
            &work.publication,
            mutation,
            capacity,
            Some(next),
            adoption,
            scope,
        ))
        .await?;
        if !stored_exactly(
            Some(&receipt.logs),
            &next.outcome.appended,
            <Vec<AgentLogEntry> as PartialEq>::eq,
        ) {
            return Err(conflict());
        }
        if settles_turn(authority, next.outcome.turn_closed) {
            let completed = next.outcome.completed_turn(current);
            (work.settle_closed_turn)(
                store.application,
                current,
                completed,
                &receipt,
                scope.session(),
            )
            .await?;
        }
        publication = Some(receipt);
    }
    // The authorities that write afterwards require the envelope of the
    // publication. The others install the exact checkpoint with it.
    let (stored, application) = (Some(next), store.application);
    match checkpoint_write(mutation.is_some(), plan.writes_after) {
        CheckpointWrite::OnReadRow => {
            core.write_message_checkpoint_from_row(
                updated,
                &row,
                stored,
                scope.session(),
                application,
            )
            .await
        }
        CheckpointWrite::AfterPublication => {
            core.write_message_checkpoint(updated, stored, scope.session(), application)
                .await
        }
        CheckpointWrite::Installed => Ok(()),
    }
    .map_err(checkpoint_refusal)?;
    if let Some(proof) = capacity {
        // Replace the active checkpoint with the compact receipt before adding
        // the retained prefix, avoiding two large checkpoints in one document.
        // Both writes remain part of this same transaction.
        core.preserve_conversation_capacity_prefix(&row, proof, scope.session())
            .await
            .map_err(prefix_refusal)?;
    }
    Ok((next.outcome.clone(), publication))
}

// formal: blocked — Keep the refusal of the store and the driver error apart. | MongoDB driver error | The driver error has no verified form. Each variant keeps its kind, nothing is chosen. | agent_log_checkpoint::a_refused_prefix_keeps_its_kind
pub fn prefix_refusal(error: PrefixPersistenceError) -> TransactionLogError {
    match error {
        PrefixPersistenceError::Domain(error) => TransactionLogError::Domain(error),
        PrefixPersistenceError::Driver(error) => TransactionLogError::Driver(error),
    }
}
