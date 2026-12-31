//! Scoped checkpoint domain validation; the root alone commits or aborts.
use layer2_core::sandbox::{
    agent_io::AdmittedAgentCommand,
    store::{
        AgentConversationCapacitySettlement, AgentConversationMutation, AgentMessageCheckpoint,
        AgentReopenGuard, SandboxStoreError, StaleTurnSettlement,
    },
    turn_timeout::TurnTimeoutSettlement,
    Agent, AgentLogEntry, AgentStatus, AgentUpdateOutcome,
};
use mongodb::bson::doc;

use super::{
    adoption, read_and_fence_checkpoint, require_replay, Applied, ConversationReceipt,
    ConversationStore, ReplayAuthority,
};
use crate::{
    agent_commands::lane_records,
    agent_log_segments::{
        capture::CaptureScope, writer_commit::rules::stored_exactly, TransactionLogError,
    },
};

#[doc(hidden)]
pub mod rules;
use rules::{
    authority_plan, authority_source, checkpoint_open, checkpoint_unchanged, checkpoint_write,
    describes_work, reanchors, settles_once, CheckpointWrite, CheckpointedWork, CurrentAgent,
};

/// On whose authority a checkpoint is stored, with the proof of the last two.
pub type Authority =
    rules::Authority<Box<AgentReopenGuard>, Box<AgentConversationCapacitySettlement>>;

// formal: no decision — Return the conflict of a settlement that no longer fits.
fn conflict() -> TransactionLogError {
    SandboxStoreError::Conflict.into()
}

/// Close a turn that passed its time limit, with the command that opened it.
// formal: core — Settle the command on its present lane, publish the closed turn once and write both. | MongoDB transaction and domain validation | The domain proof settles the command, and any refusal is a conflict. | agent_log_segments::conversation::checkpoint::rules::settles_once
pub async fn apply_turn_policy<S: ConversationStore>(
    store: &S,
    proof: &TurnTimeoutSettlement,
    scope: &mut impl CaptureScope<Identity = S::Identity>,
) -> Applied<AdmittedAgentCommand> {
    let snapshot = proof.snapshot();
    let id = snapshot.agent.id.as_str();
    let lane = scope
        .find_agent(store.command_orders(), doc! {"_id": id})
        .await
        .map_err(TransactionLogError::Driver)?
        .ok_or_else(conflict)?;
    let mut lane = lane_records::read(&lane, id).map_err(|_| conflict())?;
    let settled = proof.settle_command(&mut lane).map_err(|_| conflict())?;
    let (_, publication) = Box::pin(apply(
        store,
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
    store
        .write_settled_command(&settled, proof.command().revision, &lane, scope.session())
        .await?;
    Ok(settled)
}

/// Close a turn whose Runtime is gone.
// formal: core — Publish the closed turn once. | MongoDB transaction | The proof of the application names the turn and its owner. | agent_log_segments::conversation::checkpoint::rules::settles_once
pub async fn apply_stale_turn<S: ConversationStore>(
    store: &S,
    proof: &StaleTurnSettlement,
    scope: &mut impl CaptureScope<Identity = S::Identity>,
) -> Applied<()> {
    let snapshot = proof.snapshot();
    // The ordinary publication hook writes the current Mongo membership
    // and owner fences before appending. The root requires that they exist.
    let (_, publication) = Box::pin(apply(
        store,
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

// formal: core — Acknowledge a repeated update, or store the next checkpoint with the work that it describes. | MongoDB transaction and domain validation | The domain functions compare updates and project a reopened Agent. Also decided by agent_log_segments::conversation::checkpoint::rules::authority_plan, agent_log_segments::conversation::checkpoint::rules::authority_source, agent_log_segments::conversation::checkpoint::rules::reanchors, agent_log_segments::conversation::checkpoint::rules::checkpoint_unchanged, agent_log_segments::conversation::checkpoint::rules::describes_work, agent_log_segments::conversation::checkpoint::rules::checkpoint_write, agent_log_segments::writer_commit::rules::stored_exactly. | agent_log_segments::conversation::checkpoint::rules::checkpoint_open
pub async fn apply<S: ConversationStore>(
    store: &S,
    source: (&Agent, Option<&adoption::Prepared>),
    previous: Option<&AgentMessageCheckpoint>,
    next: &AgentMessageCheckpoint,
    mutation: Option<&AgentConversationMutation>,
    authority: &Authority,
    scope: &mut impl CaptureScope<Identity = S::Identity>,
) -> Applied<(AgentUpdateOutcome, Option<ConversationReceipt>)> {
    let (current, adoption) = source;
    let plan = authority_plan(authority);
    let (guard, capacity) = match authority {
        Authority::Reopen(guard) => (Some(guard.as_ref()), None),
        Authority::Capacity(proof) => (None, Some(proof.as_ref())),
        _ => (None, None),
    };
    let moved = previous
        .filter(|_| mutation.is_none())
        .and_then(|value| value.reanchored(current));
    let reanchor = reanchors(mutation.is_some(), moved.as_ref() == Some(next));
    let replay_authority = plan.replays.then(|| ReplayAuthority {
        expected: mutation.map_or(current, |mutation| &mutation.agent),
        capacity: capacity.is_some(),
        repair_anchor: reanchor,
    });
    let (mut row, actual_agent, actual) =
        read_and_fence_checkpoint(store, &current.id, replay_authority, next, scope).await?;
    let found = CurrentAgent {
        same: actual_agent == *current,
        restarting: actual_agent.status == AgentStatus::Restarting,
        superseded: actual.as_ref().is_some_and(|checkpoint| {
            Some(checkpoint.runtime_generation) > current.conversation.runtime_generation
        }),
    };
    if !checkpoint_open(guard.is_some(), found) {
        return Err(conflict());
    }
    if let Some(guard) = guard {
        store
            .fence_reopened(&actual_agent, guard, scope.session())
            .await?;
    }
    let project = |agent: &Agent| match guard {
        Some(guard) => guard.project(agent),
        None => Ok(agent.clone()),
    };
    let stored = if reanchor {
        S::replay_at_anchor(actual.as_ref(), next)?
    } else {
        S::replay(actual.as_ref(), next)?
    };
    if let Some(outcome) = stored {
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
        found.same,
        actual.as_ref() == previous,
        current.status.is_live(),
    ) {
        return Err(conflict());
    }
    if reanchor {
        store
            .write_checkpoint(current, Some(&row), next, scope.session())
            .await?;
        return Ok((next.outcome.clone(), None));
    }
    let updated = mutation.map_or(current, |mutation| &mutation.agent);
    let own = updated.id == current.id;
    let work = CheckpointedWork {
        mutation: mutation.map(|_| own),
        // Another Agent is refused before it is projected.
        matches: own && next.matches(&project(updated)?),
        appends: !next.outcome.appended.is_empty(),
        closes_turn: next.outcome.turn_closed,
    };
    if !describes_work(work) {
        return Err(conflict());
    }
    let mut publication = None;
    if let Some(mutation) = mutation {
        if let Some(proof) = capacity {
            proof.validate_snapshot(&actual_agent, actual.as_ref())?;
        }
        let receipt = Box::pin(super::apply(
            authority_source(authority, &mut row),
            store,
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
        if plan.settles_commands && next.outcome.turn_closed {
            let completed = next.outcome.completed_turn(current);
            store
                .settle_closed_turn(current, completed, &receipt, scope.session())
                .await?;
        }
        publication = Some(receipt);
    }
    // The authorities that write afterwards require the envelope of the
    // publication. The others install the exact checkpoint with it.
    let against = match checkpoint_write(mutation.is_some(), plan.writes_after) {
        CheckpointWrite::OnReadRow => Some(Some(&row)),
        CheckpointWrite::AfterPublication => Some(None),
        CheckpointWrite::Installed => None,
    };
    if let Some(against) = against {
        store
            .write_checkpoint(updated, against, next, scope.session())
            .await?;
    }
    if let Some(proof) = capacity {
        // Replace the active checkpoint with the compact receipt before adding
        // the retained prefix, avoiding two large checkpoints in one document.
        // Both writes remain part of this same transaction.
        store
            .preserve_capacity_prefix(&row, proof, scope.session())
            .await?;
    }
    Ok((next.outcome.clone(), publication))
}
