//! Read everything that an admission wrote back at the time of its unknown commit.
use layer2_core::sandbox::{store::SandboxStoreError, SandboxEvent};
use mongodb::bson::{doc, Document, Timestamp};
use mongodb::{ClientSession, Collection};

use super::{
    initial_log, load_error, rules::created_receipt_stands, rules::CreatedAgreement, unavailable,
    CreatedEvidence, CreatedReceipt,
};
use crate::{
    agent_admission::{exact_artifact_matches, find_at_snapshot},
    agent_admission_replay_source::{ReplayRead, ReplaySourcePort},
    agent_log_segments::{log_store::AgentLogs, read_observation::ReadPort},
    sandbox_storage::event_records::{event_id, read_event},
    workspaces::read_workspace,
    worktrees::read_worktree,
};

// formal: core — Accept an unknown admission only when every record that it wrote is stored exactly. | MongoDB snapshot session and typed equality | Read the parents, the Agent, its command, provenance, first entry and events in this order in one snapshot, then hand over each comparison. | agent_admission::records::rules::created_receipt_stands
pub async fn reconcile_created<A: ReplaySourcePort, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    evidence: &CreatedEvidence<A>,
    receipt: &CreatedReceipt,
    snapshot_time: impl Into<Option<Timestamp>>,
) -> Result<bool, SandboxStoreError> {
    let start = store.client.start_session().snapshot(true);
    let mut session = match snapshot_time.into() {
        Some(time) => start.snapshot_time(time).await,
        None => start.await,
    }
    .map_err(unavailable)?;
    let replay = &evidence.replay;
    let core = (replay.core)(store.application);
    let (workspace_id, sandbox_id) = (receipt.workspace.id.as_str(), receipt.sandbox.id.as_str());
    let agent_id = receipt.creation.agent.id.as_str();
    let workspace = by_id(&core.workspace_rows(), workspace_id, &mut session)
        .await?
        .as_ref()
        .map(read_workspace)
        .transpose()?;
    let sandbox = by_id(&core.sandboxes(), sandbox_id, &mut session)
        .await?
        .as_ref()
        .map(evidence.read_sandbox)
        .transpose()?;
    let worktree_id = receipt.creation.worktree.id.as_str();
    let worktree = by_id(&core.worktree_rows(), worktree_id, &mut session)
        .await?
        .as_ref()
        .map(read_worktree)
        .transpose()?;
    let agent_row = by_id(store.agents, agent_id, &mut session).await?;
    let agent = agent_row.as_ref().map(P::read_agent).transpose()?;
    let startup = match (&agent_row, &agent) {
        (Some(row), Some(agent)) => {
            (replay.require_command_receipt)(store.application, agent, &mut session, true).await?;
            let startup = (replay.startup_witness)(store.application, row, agent, &mut session)
                .await
                .map_err(|error| load_error(error.into()))?;
            Some((
                startup.receipt == receipt.startup_command,
                startup.hold == receipt.startup_hold,
            ))
        }
        _ => None,
    };
    let provenance =
        (evidence.creation_provenance)(store.application, agent_id, &mut session).await?;
    let provenance = exact_artifact_matches(provenance.as_ref(), &receipt.provenance)?;
    let first = match &agent {
        Some(agent) => initial_log(store, agent, &mut session, ReplayRead::UncertainSnapshot)
            .await
            .map_err(load_error)?,
        None => None,
    };
    let events = core.sandbox_events();
    let worktree_event = stored_event(&events, &receipt.worktree_event, &mut session).await?;
    let agent_event = stored_event(&events, &receipt.agent_event, &mut session).await?;
    let initial_log = exact_artifact_matches(first.as_ref(), &receipt.creation.initial_log)?;
    let worktree_event = exact_artifact_matches(worktree_event.as_ref(), &receipt.worktree_event)?;
    let agent_event = exact_artifact_matches(agent_event.as_ref(), &receipt.agent_event)?;
    let revival = match receipt.revival_event.as_ref() {
        Some(expected) => {
            let actual = stored_event(&events, expected, &mut session).await?;
            Some(exact_artifact_matches(actual.as_ref(), expected)?)
        }
        None => None,
    };
    Ok(created_receipt_stands(CreatedAgreement {
        workspace: workspace.as_ref() == Some(&receipt.workspace),
        sandbox: sandbox.as_ref() == Some(&receipt.sandbox),
        worktree: worktree.as_ref() == Some(&receipt.creation.worktree),
        agent: agent.as_ref() == Some(&receipt.creation.agent),
        startup,
        provenance,
        initial_log,
        worktree_event,
        agent_event,
        revival,
    }))
}

// formal: blocked — Read one record of the admission by its identity. | MongoDB driver | The identity is the complete filter, in the snapshot of the session. | admission_records::an_unknown_admission_reads_every_record_that_it_wrote
async fn by_id(
    rows: &Collection<Document>,
    id: &str,
    session: &mut ClientSession,
) -> Result<Option<Document>, SandboxStoreError> {
    find_at_snapshot(rows, doc! { "_id": id }, session).await
}

// formal: blocked — Read the event at the position of the expected one. | MongoDB driver | The identity of the event is the complete filter, in the snapshot of the session. | admission_records::an_unknown_admission_reads_every_record_that_it_wrote
async fn stored_event(
    events: &Collection<Document>,
    expected: &SandboxEvent,
    session: &mut ClientSession,
) -> Result<Option<SandboxEvent>, SandboxStoreError> {
    by_id(
        events,
        &event_id(&expected.sandbox_id, expected.seq),
        session,
    )
    .await?
    .as_ref()
    .map(read_event)
    .transpose()
}
