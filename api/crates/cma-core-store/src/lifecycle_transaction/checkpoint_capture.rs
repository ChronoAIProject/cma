//! Prove the complete checkpoint roster and fence it in the lifecycle transaction.

use cma_kit_mongo::signed;
use futures_util::{future::BoxFuture, TryStreamExt};
use layer2_core::sandbox::store::checkpoint_capture::{
    validate_checkpoint_capture_quiet, validate_checkpoint_capture_work,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, AgentLogEntry, Sandbox, SandboxAgentActivity, Workspace};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use super::checkpoint_receipt_rules::begins_checkpoint_capture;
use crate::agent_log_segments::{
    capture::CapturedLog, log_store::AgentLogs, read_observation::ReadPort,
    transaction_scope::TransactionIdentity, TransactionLogError,
};
use crate::agent_log_storage::{
    complete_scan::{complete, CompleteScanOptions, IntegrityFailurePolicy},
    scan_telemetry::ScanCaller,
    summary::LogSummary,
};
use crate::lifecycle_execution::agents::LifecycleLoadError;
use crate::workspaces::read_workspace;
use crate::worktrees::rules::cas_matched_one;
use crate::DOCUMENT_SCHEMA_VERSION;

mod scoped;
pub use scoped::{validate_and_fence_begin_scoped, ScopedCaptureReaders};

type Source = CapturedLog<TransactionIdentity>;

/// The checkpoint's original row handles and log settings.
pub struct CheckpointCapture<'a, A, P> {
    pub logs: AgentLogs<'a, A, P>,
    pub workspaces: &'a Collection<Document>,
}

/// Readers and Agent fence used by the raw-session path of the lifecycle commit.
pub struct LegacyCaptureReaders<A> {
    pub segmented: for<'a> fn(
        &'a A,
        &'a Agent,
        &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<Option<Source>, TransactionLogError>>,
    pub fence_agent: for<'a> fn(
        &'a A,
        &'a Agent,
        &'static str,
        &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), TransactionLogError>>,
}

impl<A: Sync, P: ReadPort> CheckpointCapture<'_, A, P> {
    /// Run the existing raw-session admission and fences inside the caller's transaction.
    // formal: blocked — Validate the complete Workspace and Agent roster, then fence Agents before Workspaces. | MongoDB driver, BSON and Layer 2 | begins_checkpoint_capture gates the work. The complete scan and the Layer 2 validators decide eligibility. | checkpoint_capture::only_checkpoint_begin_reads_and_fences_the_workspaces
    pub async fn validate_and_fence_begin(
        &self,
        readers: LegacyCaptureReaders<A>,
        current: &Sandbox,
        next: &Sandbox,
        agents: &[Agent],
        session: &mut ClientSession,
    ) -> Result<(), LifecycleLoadError> {
        if !begins_checkpoint_capture(
            current.lifecycle.checkpoint_capture.is_some(),
            next.lifecycle.checkpoint_capture.is_some(),
        ) {
            return Ok(());
        }
        let mut cursor = self
            .workspaces
            .find(doc! { "sandbox_id": current.id.as_str() })
            .sort(doc! { "_id": 1 })
            .session(&mut *session)
            .await
            .map_err(LifecycleLoadError::Driver)?;
        let documents = cursor
            .stream(&mut *session)
            .try_collect::<Vec<_>>()
            .await
            .map_err(LifecycleLoadError::Driver)?;
        let workspaces = documents
            .iter()
            .map(read_workspace)
            .collect::<Result<Vec<_>, _>>()
            .map_err(LifecycleLoadError::Domain)?;
        validate_checkpoint_capture_work(current, agents, &workspaces)
            .map_err(LifecycleLoadError::Domain)?;

        let mut activities = Vec::new();
        for agent in agents {
            let captured = (readers.segmented)(self.logs.application, agent, session)
                .await
                .map_err(log_error)?;
            let mut newest = captured.as_ref().and_then(Source::latest_entry).cloned();
            if captured.is_none() {
                scan_checkpoint_log(self.logs, agent, session, |entry| {
                    newest = Some(entry);
                    Ok(())
                })
                .await
                .map_err(log_error)?;
            }
            if agent.status.is_live() {
                activities.push(capture_activity(agent, newest.as_ref())?);
            }
        }
        validate_checkpoint_capture_quiet(current, &activities, &next.updated_at)
            .map_err(LifecycleLoadError::Domain)?;

        // Rows fence callbacks and schedulers; the Sandbox write fences all new writer claims.
        for agent in agents {
            (readers.fence_agent)(self.logs.application, agent, CAPTURE_FENCE, session)
                .await
                .map_err(log_error)?;
        }
        for workspace in &workspaces {
            fence_row(self.workspaces, workspace, session).await?;
        }
        Ok(())
    }
}

const CAPTURE_FENCE: &str = "checkpoint_capture_fence";

// formal: no decision — Use the checkpoint caller, active transaction and original quarantine policy for a complete log scan.
pub(crate) async fn scan_checkpoint_log<A: Sync, P: ReadPort>(
    logs: AgentLogs<'_, A, P>,
    agent: &Agent,
    session: &mut ClientSession,
    visit: impl FnMut(AgentLogEntry) -> Result<(), SandboxStoreError>,
) -> Result<LogSummary, TransactionLogError> {
    complete(
        logs,
        ScanCaller::Checkpoint,
        &agent.id,
        agent.conversation.last_seq,
        session,
        CompleteScanOptions {
            snapshot: false,
            failure_policy: IntegrityFailurePolicy::Quarantine,
        },
        visit,
    )
    .await
}

// formal: no decision — Pass the original live Agent and newest entry to the Layer 2 projection.
fn capture_activity(
    agent: &Agent,
    newest: Option<&AgentLogEntry>,
) -> Result<SandboxAgentActivity, LifecycleLoadError> {
    SandboxAgentActivity::from_live_agent(agent, newest)
        .map_err(|error| LifecycleLoadError::Domain(SandboxStoreError::Corrupt(error.to_string())))
}

// formal: blocked — Keep the domain and driver variants of a log error. | MongoDB error | Pass each value unchanged. | checkpoint_capture::only_checkpoint_begin_reads_and_fences_the_workspaces
fn log_error(error: TransactionLogError) -> LifecycleLoadError {
    match error {
        TransactionLogError::Domain(error) => LifecycleLoadError::Domain(error),
        TransactionLogError::Driver(error) => LifecycleLoadError::Driver(error),
    }
}

// formal: core — Advance the original Workspace fence only at its stored revision, and require one match. | BSON and MongoDB driver | The raw-session filter uses the existing collection, ID, schema and revision. | worktrees::rules::cas_matched_one
async fn fence_row(
    collection: &Collection<Document>,
    workspace: &Workspace,
    session: &mut ClientSession,
) -> Result<(), LifecycleLoadError> {
    let filter = doc! {
        "_id": workspace.id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "revision": signed(workspace.revision, "checkpoint capture row revision")
            .map_err(|error| LifecycleLoadError::Domain(SandboxStoreError::Corrupt(error)))?,
    };
    let fenced = collection
        .update_one(filter, doc! { "$inc": { CAPTURE_FENCE: 1_i64 } })
        .session(session)
        .await
        .map_err(LifecycleLoadError::Driver)?;
    if cas_matched_one(fenced.matched_count) {
        Ok(())
    } else {
        Err(LifecycleLoadError::Domain(SandboxStoreError::Conflict))
    }
}
