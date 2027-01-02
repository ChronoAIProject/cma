//! Open the owner's transaction for each retained connection retry of the core store.
use std::time::{Duration, SystemTime};

pub(crate) use cma_core_store::agent_failure_pacing::retained_connection::{
    ConnectionRetryAdmission, ConnectionRetryObservation, ConnectionRetryRefusal,
};
use cma_core_store::agent_failure_pacing::retained_connection::{
    ConnectionRetryWrite, ConnectionRetryWriter, RetryReaders,
};
use layer2_core::agent_ownership::{execution_owner, OwnershipFailure, OwnershipToken};
use layer2_core::sandbox::agent_io::CommandLedgerError;
use layer2_core::sandbox::store::{AgentConnectionRecoveryCandidate, SandboxStoreError};
use layer2_core::AgentId;
use mongodb::bson::doc;

use super::{unavailable, MongoSandboxStore};
use crate::store::agent_ownership::admission::{store_deadline, AdmittedOpenError};
use crate::store::agent_ownership::FenceError;
use crate::store::sandbox_mongo::{
    commit_transaction, is_transient, start_transaction, CommitOutcome, TRANSACTION_ATTEMPTS,
};
use crate::store::transaction_terminal::{with_member_permit, GuardedTerminal as _};
use crate::store::{agents::read_agent, sandboxes::read_sandbox, workspaces::read_workspace};

const READERS: RetryReaders = RetryReaders {
    agent: read_agent,
    sandbox: read_sandbox,
    workspace: read_workspace,
};

impl MongoSandboxStore {
    // formal: blocked — MongoDB reads the exact Agent's live, queued Message for sandbox::live_agents::recovery::wake_rule::connection_retry_wake. | sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::waiting_message_retries_when_retained_connection_hold_ends
    pub(crate) async fn waiting_message_for_connection_retry(
        &self,
        agent_id: &AgentId,
    ) -> Result<bool, CommandLedgerError> {
        // A claim can still be live while the command waits for a receiver.
        // Dispatch evidence, rather than the claim lease, excludes a send.
        let result = self
            .agent_commands
            .find_one(doc! {
                "agent_id": agent_id.as_str(),
                "status": "queued",
                "record.receipt.envelope.command.type": "message",
                "queue_deadline": {"$gt": layer2_core::now_rfc3339(), "$not": {"$type": "array"}},
                "record.work.dispatch": null,
            })
            .projection(doc! {"_id": 1})
            .max_time(crate::worker_supervision::DISCOVERY_DEADLINE)
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        Ok(result.is_some())
    }

    /// Qualify unnumbered recovery before attempting a retained receiver read.
    pub(crate) async fn admit_connection_retry(
        &self,
        candidate: &AgentConnectionRecoveryCandidate,
        now: SystemTime,
    ) -> Result<ConnectionRetryAdmission, SandboxStoreError> {
        self.core()
            .admit_connection_retry(
                READERS,
                candidate,
                execution_owner(),
                now,
                self.agent_inspection_parking,
            )
            .await
    }

    #[cfg(test)]
    // formal: no decision — Test-only projection of the original fenced write result.
    pub(crate) async fn record_connection_retry(
        &self,
        observed: &ConnectionRetryObservation,
        class: ConnectionRetryRefusal,
        now: SystemTime,
        base: Duration,
    ) -> Result<bool, SandboxStoreError> {
        self.record_connection_retry_deadline(observed, class, now, base)
            .await
            .map(|deadline| deadline.is_some())
    }

    /// Record a read-only refusal once and return the exact persisted hold end.
    // formal: blocked — MongoDB commits the fenced marker before the checked scheduler in sandbox::live_agents::recovery::wake_rule::connection_retry_wake receives its deadline. | sandbox::agent_worker_tests::sdk_conformance_tests::receiver_handoff_tests::waiting_message_retries_when_retained_connection_hold_ends
    pub(crate) async fn record_connection_retry_deadline(
        &self,
        observed: &ConnectionRetryObservation,
        class: ConnectionRetryRefusal,
        now: SystemTime,
        base: Duration,
    ) -> Result<Option<String>, SandboxStoreError> {
        let (write, until) = observed.refusal(class, now, base)?;
        let written = self.write_connection_retry(&write).await?;
        Ok(written.then_some(until))
    }

    /// Clear the captured retry marker after verifying the retained attachment.
    pub(crate) async fn clear_connection_retry(
        &self,
        observed: &ConnectionRetryObservation,
    ) -> Result<bool, SandboxStoreError> {
        match observed.cleared() {
            Some(write) => self.write_connection_retry(&write).await,
            None => Ok(false),
        }
    }

    /// Consume an operator retry or a due probe under this owner before any receiver I/O.
    pub(crate) async fn claim_retained_inspection(
        &self,
        observed: ConnectionRetryObservation,
    ) -> Result<ConnectionRetryAdmission, SandboxStoreError> {
        self.core().claim_retained_inspection(self, observed).await
    }

    /// Record that the receiver accepted the consumed park's custody, then remove it.
    pub(crate) async fn complete_retained_inspection(
        &self,
        observed: &ConnectionRetryObservation,
    ) -> Result<bool, SandboxStoreError> {
        self.core()
            .complete_retained_inspection(self, observed)
            .await
    }

    /// Record a receiver refusal of this retained recovery under the epoch that admitted it.
    pub(crate) async fn park_retained_inspection(
        &self,
        observed: &ConnectionRetryObservation,
        refused: &OwnershipToken,
        failure: OwnershipFailure,
    ) -> Result<bool, SandboxStoreError> {
        self.core()
            .park_retained_inspection(self, observed, refused, failure)
            .await
    }
}

impl ConnectionRetryWriter for MongoSandboxStore {
    async fn write_connection_retry(
        &self,
        write: &ConnectionRetryWrite,
    ) -> Result<bool, SandboxStoreError> {
        let (Some(ownership), Some(owner)) = (&self.agent_ownership, write.owner()) else {
            return Ok(false);
        };
        for attempt in 0..TRANSACTION_ATTEMPTS {
            crate::store::contention::backoff(attempt).await;
            let (mut session, admission) = self
                .open_admitted_session(
                    Some(owner.instance_id.as_str()),
                    store_deadline(),
                    "connection_retry_marker",
                )
                .await
                .map_err(AdmittedOpenError::into_store)?;
            let step = with_member_permit(admission, async {
                start_transaction(&mut session).await.map_err(unavailable)?;
                let applied = async {
                    ownership
                        .fence_transaction_typed(owner, &mut session)
                        .await?;
                    self.core()
                        .apply_connection_retry(READERS, write, &mut session)
                        .await
                        .map_err(FenceError::Driver)
                }
                .await;
                match applied {
                    Ok(true) => match commit_transaction(&mut session).await {
                        CommitOutcome::Committed => Ok(Some(Ok(true))),
                        CommitOutcome::Retry(_) => Ok(None),
                        CommitOutcome::Unknown(error) => Ok(Some(Err(error))),
                        CommitOutcome::Failed(error) => Err(unavailable(error)),
                    },
                    outcome => {
                        session.abort_guarded().await.map_err(unavailable)?;
                        match outcome {
                            Ok(false) | Err(FenceError::Domain(SandboxStoreError::Conflict)) => {
                                Ok(Some(Ok(false)))
                            }
                            Err(FenceError::Driver(ref error)) if is_transient(error) => Ok(None),
                            Err(error) => Err(error.into_store()),
                            Ok(true) => unreachable!(),
                        }
                    }
                }
            })
            .await?;
            match step {
                None => continue,
                Some(Ok(applied)) => return Ok(applied),
                Some(Err(error)) => {
                    return self.core().unknown_connection_retry(write, error).await;
                }
            }
        }
        Err(SandboxStoreError::Unavailable(
            "retained connection retry transaction did not settle".into(),
        ))
    }
}
