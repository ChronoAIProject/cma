//! Numbered startup Ready publication.
use super::*;
use cma_core_store::agent_worker_transaction::{
    startup_publication::{
        require_ready_request,
        rules::{publication_end, PublicationEnd},
        ReadySteps, RereadSteps,
    },
    startup_readback::ReadbackSteps,
    startup_ready::FinishSteps,
    startup_write::write_startup_ready,
};
use layer2_core::sandbox::store::{
    AgentStartupClaim, AgentStartupPublication as StartupOutcome, AgentStartupReady,
};

use crate::store::agent_log_segments::{admission::first_message, startup_failure};

/// What this store adds to the publication of a started Agent.
const READY_STEPS: ReadySteps<MongoSandboxStore> = ReadySteps {
    read_source: |store, (claim, proof), session| {
        Box::pin(super::prepared_open_ready::verify_startup_source(
            store, claim, proof, session,
        ))
    },
    check_skills: |selected, resolved| {
        crate::sandbox::validate_skill_selection(selected, resolved)
            .map_err(|error| error.to_string())
    },
    write: |store, write, scope| {
        Box::pin(write_startup_ready(
            (store.logs(), store.core()),
            write,
            scope,
        ))
    },
    end_sign_in: |store, ended, scope| {
        Box::pin(startup_failure::record_sign_in_complete(
            store,
            scope,
            ended.sandbox,
            ended.current,
            ended.next,
            ended.lease,
        ))
    },
    finish: FinishSteps {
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
    },
};

/// How this store reads a started Agent after a commit without an answer.
const REREAD_STEPS: RereadSteps<MongoSandboxStore> = RereadSteps {
    read_agent,
    read_receipt: |store, (claim, proof), stored, session| {
        Box::pin(async move {
            let source = (store.logs(), &readback_steps());
            let core = store.core();
            core.read_startup_receipt(source, claim, proof, stored, session)
                .await
        })
    },
};

// formal: blocked — Run the checked publication until it settles, and read an unknown commit back. | MongoDB transaction runner of this application | Core Store proves agent_worker_transaction::startup_publication::rules::{ready_asked, publication_committed, publication_end, reread_answer}. Each end keeps its own error here. | store::agent_worker_transaction::prepared_open_ready_tests::c3b_shard_claim_and_ready_replay_preserve_lineage
pub(in crate::store) async fn publish_startup_ready(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
    appended_at: &str,
) -> Result<StartupOutcome, SandboxStoreError> {
    require_ready_request(claim, proof, appended_at)?;
    use super::startup_transaction;
    let deadline = startup_transaction::cutoff(Some(claim.lease.deadline_at_ms));
    let result = startup_transaction::run(
        store,
        &claim.lease.owner_member,
        "startup_ready",
        deadline,
        &(store, claim, proof, appended_at),
        |&(store, claim, proof, appended_at), mut scope| {
            Box::pin(async move {
                let source = (store, &READY_STEPS);
                let core = store.core();
                core.publish_ready(source, (claim, proof), appended_at, &mut scope)
                    .await
            })
        },
    )
    .await?;
    match publication_end(result) {
        PublicationEnd::Answer(outcome) => Ok(outcome),
        PublicationEnd::Deadline => Err(startup_transaction::deadline_error()),
        PublicationEnd::Exhausted(error) => Err(startup_transaction::driver_error(error)),
        PublicationEnd::Reread(error) => {
            tracing::warn!(agent_id = %claim.agent.id, fence = claim.lease.op_fence,
                error = %error, "Reconciling Agent startup publication");
            let source = (store, &REREAD_STEPS);
            Ok(store.core().reread_ready(source, (claim, proof)).await)
        }
    }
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
