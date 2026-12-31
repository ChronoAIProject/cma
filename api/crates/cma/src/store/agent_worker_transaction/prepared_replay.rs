//! Numbered startup Ready publication.
use super::*;
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_core_store::agent_worker_transaction::{
    startup_readback::ReadbackSteps,
    startup_ready::{
        ready_state, rules::write_refusal, valid_ready_proof, FinishSteps, ReadyState,
    },
    startup_write::{write_startup_ready, StartupReadyWrite},
};
use cma_core_store::guarded::GuardedWriteError;
use layer2_core::sandbox::store::{
    AgentStartupClaim, AgentStartupPublication as StartupOutcome, AgentStartupReady,
};

use super::prepared_open_ready::StartupSource;
use crate::store::agent_log_segments::admission::{self, first_message};

pub(in crate::store) async fn publish_startup_ready(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
    appended_at: &str,
) -> Result<StartupOutcome, SandboxStoreError> {
    if !valid_ready_proof(claim, proof) || layer2_core::seconds_from_rfc3339(appended_at).is_none()
    {
        return Err(SandboxStoreError::InvalidTransaction(
            "invalid Agent startup proof",
        ));
    }
    use super::startup_transaction::{self, Outcome};
    let deadline = startup_transaction::cutoff(Some(claim.lease.deadline_at_ms));
    let result = startup_transaction::run(
        store,
        &claim.lease.owner_member,
        "startup_ready",
        deadline,
        &(store, claim, proof, appended_at),
        |&(store, claim, proof, appended_at), mut scope| {
            Box::pin(async move {
                let outcome = crate::store::transaction_terminal::box_future(|| {
                    apply_startup(store, claim, proof, appended_at, &mut scope)
                })
                .await?;
                let commit = outcome == StartupOutcome::Committed;
                Ok((outcome, commit))
            })
        },
    )
    .await?;
    match result {
        Outcome::Settled(outcome) => Ok(outcome),
        Outcome::Deadline => Err(startup_transaction::deadline_error()),
        Outcome::Exhausted(error) => Err(startup_transaction::driver_error(error)),
        Outcome::Unknown(_, error) => {
            tracing::warn!(agent_id = %claim.agent.id, fence = claim.lease.op_fence,
                error = %error, "Reconciling Agent startup publication");
            Ok(reconcile_startup(store, claim, proof).await)
        }
    }
}

async fn apply_startup(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
    at: &str,
    scope: &mut TransactionScope<'_>,
) -> Result<StartupOutcome, GuardedWriteError> {
    let (row, current, hierarchy) = match crate::store::transaction_terminal::box_future(|| {
        admission::startup_source(store, claim, proof, scope)
    })
    .await?
    {
        StartupSource::Fresh(snapshot) => (snapshot.row, snapshot.current, snapshot.hierarchy),
        StartupSource::Refused(outcome) => return Ok(outcome),
    };
    let worktree = &hierarchy.worktree;
    let ready = ready_state(
        (&row, &current, worktree),
        claim,
        proof,
        at,
        crate::sandbox::validate_skill_selection,
    )?;
    let Some(ready) = ready else {
        return Ok(StartupOutcome::Superseded);
    };
    let ReadyState {
        next,
        tree,
        logs,
        receipt,
        attachment,
        at,
    } = ready;
    let written = write_startup_ready(
        (store.logs(), store.core()),
        StartupReadyWrite {
            row: &row,
            current: &current,
            next: &next,
            logs: &logs,
            receipt,
            attachment,
            claim,
        },
        scope,
    )
    .await?;
    if let Some(refused) = write_refusal(written) {
        return Ok(refused.into());
    }
    crate::store::agent_log_segments::startup_failure::record_sign_in_complete(
        store,
        scope,
        &hierarchy.sandbox,
        &current,
        &next,
        &claim.lease,
    )
    .await?;
    admission::finish_startup(store, claim, worktree, &tree, &next, &at, scope).await
}

pub(in crate::store) async fn finish_startup(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    worktree: &Worktree,
    tree: &Worktree,
    next: &Agent,
    at: &str,
    session: &mut mongodb::ClientSession,
) -> Result<StartupOutcome, GuardedWriteError> {
    let steps: FinishSteps<MongoSandboxStore> = FinishSteps {
        append_event: |store, (sandbox, at), kind, session| {
            Box::pin(append_in_transaction(
                store,
                session,
                sandbox,
                at.to_owned(),
                kind,
            ))
        },
        release: |store, (agent, command), fence, session| {
            Box::pin(async move {
                store
                    .release_startup(session, agent, command, fence)
                    .await
                    .map_err(first_message::command_guard_error)
            })
        },
    };
    store
        .core()
        .finish_startup((store, &steps), claim, worktree, (next, tree, at), session)
        .await
}

/// How this store reads the first command of a startup and its release.
pub(super) fn readback_steps() -> ReadbackSteps<MongoSandboxStore> {
    ReadbackSteps {
        read_sandbox: super::super::sandboxes::read_sandbox,
        first_command: |store, row, agent, session| {
            Box::pin(first_message::command_witness(store, row, agent, session))
        },
        released: |store, (agent, lease), command, operation, session| {
            Box::pin(first_message::release_matches(
                store, agent, lease, command, operation, session,
            ))
        },
    }
}

async fn reconcile_startup(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
) -> StartupOutcome {
    let result = async {
        let mut session = store.client.start_session().await?;
        session
            .start_transaction()
            .read_concern(mongodb::options::ReadConcern::snapshot())
            .await?;
        let proof = async {
            let core = store.core();
            if let Some(outcome) = core.startup_fenced_out(claim, &mut session).await? {
                return Ok(outcome);
            }
            let Some(row) = store
                .agents
                .find_one(doc! {"_id": claim.agent.id.as_str()})
                .session(&mut session)
                .await?
            else {
                return Ok(StartupOutcome::Unresolved);
            };
            let current = read_agent(&row).map_err(invalid)?;
            let source = (store.logs(), &readback_steps());
            core.read_startup_receipt(source, claim, proof, (&row, &current), &mut session)
                .await
        }
        .await;
        session.abort_guarded().await?;
        proof
    }
    .await;
    match result {
        Ok(outcome) => outcome,
        Err(error) => {
            tracing::warn!(agent_id = %claim.agent.id, fence = claim.lease.op_fence,
                error = %error, "Agent startup publication readback was unresolved");
            StartupOutcome::Unresolved
        }
    }
}

fn invalid(error: impl std::fmt::Display) -> GuardedWriteError {
    GuardedWriteError::Invalid(error.to_string())
}
