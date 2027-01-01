//! The transaction that publishes a checkpoint together with its Sandbox.

use std::{collections::BTreeSet, future::Future, time::Duration};

use cma_kit_mongo::{signed, transactions::is_duplicate_key, transactions::is_transient};
use cma_operation_runner::agent_ownership::member_admission::{
    admit_session_members, AdmittedOpenError, MemberAdmission,
};
use layer2_core::{
    agent_ownership::STORE_DEADLINE_MS,
    sandbox::{
        store::{SandboxCheckpointMutation, SandboxStoreError},
        Agent, Sandbox, SandboxCheckpointHistory, SandboxCheckpointRef,
    },
    SandboxId,
};
use mongodb::{
    bson::{doc, Document, Timestamp},
    error::Error,
    ClientSession, Collection,
};
use tokio::time::Instant;

use super::{
    checkpoint_document,
    rules::{
        checkpoint_archives_evicted, checkpoint_attempt_next, checkpoint_refusal_answer,
        checkpoint_refusal_compared, CheckpointAttemptEnd, CheckpointAttemptNext, HeldArchive,
    },
    unavailable, PublicationReceipt, PublicationRows,
};
use crate::{
    agent_log_segments::{
        capture::CapturedLog,
        log_store::AgentLogs,
        read_observation::ReadPort,
        transaction_scope::{TransactionIdentity, TransactionScope},
        TransactionLogError,
    },
    agent_output_telemetry::inherit_commands,
    checkpoint_objects::retention::{prune_evicted, RetentionError},
    lifecycle_execution::agents::LifecycleLoadError,
    reconciliation_wait::wait_for_reconciliation,
    sandbox_storage::{event_append::EventAppendError, retirement_receipt::TRANSACTION_ATTEMPTS},
    segment_response::ReadObservation,
    transaction_terminal::{
        publication::{commit_transaction, start_transaction},
        with_member_permit, GuardedSession, GuardedTerminal as _,
    },
    work_publication::{self, FenceError},
    work_schema::envelope,
    worktrees::rules::cas_matched_one,
    CoreStore, DOCUMENT_SCHEMA_VERSION,
};

/// Why an attempt published nothing.
#[derive(Debug)]
pub enum PublishError {
    Domain(SandboxStoreError),
    Driver(Error),
    /// These members must admit the write first.
    NeedMembers(Vec<String>),
}

/// What the publication of a checkpoint takes from the application.
pub trait CheckpointPublicationPort: Sync {
    type Application: Sync;
    type Reads: ReadPort;
    type Observation: ReadObservation;

    fn logs(&self) -> AgentLogs<'_, Self::Application, Self::Reads>;
    /// Count one read of a collection.
    fn observe_read(collection: &str) -> Self::Observation;
    fn read_agent(row: &Document) -> Result<Agent, SandboxStoreError>;
    /// The update that replaces a Sandbox row and keeps the runtime versions of this process.
    fn replacement(sandbox: &Sandbox) -> Result<Vec<Document>, SandboxStoreError>;

    /// The members that hold a conversation of this checkpoint.
    fn members(&self, mutation: &SandboxCheckpointMutation) -> Vec<String>;
    /// The local permits for writes to member rows.
    fn member_admission(&self) -> Option<&MemberAdmission>;
    /// Whether an Agent of this Sandbox keeps its log in segments. The transaction checks again.
    fn uses_segments(
        &self,
        sandbox: &SandboxId,
    ) -> impl Future<Output = Result<bool, PublishError>> + Send;
    /// Write the authority row of the current work.
    fn fence_work(
        &self,
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<(), PublishError>> + Send;
    /// Write the owner rows of the conversations in this checkpoint.
    fn fence_owners(
        &self,
        mutation: &SandboxCheckpointMutation,
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<(), PublishError>> + Send;
    /// Meter the Sandbox after its write.
    fn record_saved(
        &self,
        sandbox: &Sandbox,
        previous_revision: u64,
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<(), PublishError>> + Send;

    /// Read every Agent of a Sandbox in the exclusive transaction.
    fn scoped_agents(
        &self,
        sandbox: &SandboxId,
        scope: &mut TransactionScope<'_>,
    ) -> impl Future<Output = Result<Vec<Agent>, PublishError>> + Send;
    /// Bind the exact row of an Agent that was read in this transaction.
    fn scoped_agent_fence(
        &self,
        agent: &Agent,
        scope: &mut TransactionScope<'_>,
    ) -> impl Future<Output = Result<Document, PublishError>> + Send;
    /// Check the Agent envelope on the raw session before a legacy scan.
    fn capture_unscoped(
        &self,
        agent: &Agent,
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<Option<CapturedLog<TransactionIdentity>>, PublishError>> + Send;
    /// Advance one fence field of the exact Agent row.
    fn fence_agent(
        &self,
        agent: &Agent,
        field: &str,
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<(), PublishError>> + Send;
}

type AttemptEnd = CheckpointAttemptEnd<Vec<String>, SandboxStoreError, Error, Timestamp, ()>;

/// The rows of a publication and the application that it runs in.
pub struct CheckpointPublication<'a, P> {
    pub core: &'a CoreStore,
    pub rows: PublicationRows<'a>,
    pub manifests: &'a Collection<Document>,
    pub port: &'a P,
}

impl<P: CheckpointPublicationPort> CheckpointPublication<'_, P> {
    /// Publish a checkpoint once, or prove that it was already published.
    // formal: core — Repeat only an attempt that wrote nothing, and read a lost commit at its own time. | MongoDB driver and Tokio | Attempts and added members have the same bound. Members are added without a new attempt. | checkpoint_publication::rules::checkpoint_attempt_next
    pub async fn publish(
        &self,
        mutation: &SandboxCheckpointMutation,
    ) -> Result<(), SandboxStoreError> {
        let deadline = Instant::now() + Duration::from_millis(STORE_DEADLINE_MS);
        let mut members: BTreeSet<String> = self.port.members(mutation).into_iter().collect();
        let mut additions = 0;
        let mut last = None;
        for attempt in 0..TRANSACTION_ATTEMPTS {
            if attempt > 0 {
                tokio::task::yield_now().await;
            }
            loop {
                let end = self.attempt(mutation, &members, deadline).await;
                match checkpoint_attempt_next(end) {
                    CheckpointAttemptNext::Published(()) => return Ok(()),
                    CheckpointAttemptNext::Again(error) => {
                        last = Some(error.to_string());
                        break;
                    }
                    CheckpointAttemptNext::Admit(missing) => {
                        if additions == TRANSACTION_ATTEMPTS {
                            return Err(SandboxStoreError::Conflict);
                        }
                        additions += 1;
                        members.extend(missing);
                    }
                    CheckpointAttemptNext::Refused(error) => {
                        return self.refused(mutation, error).await;
                    }
                    CheckpointAttemptNext::Read {
                        error,
                        at,
                        written: (),
                    } => {
                        return self.read_back(mutation, error, at).await;
                    }
                    CheckpointAttemptNext::Unreadable(error) => {
                        return Err(SandboxStoreError::Unavailable(format!(
                            "checkpoint publication commit remained unknown without an operation time: {error}"
                        )));
                    }
                    CheckpointAttemptNext::Unpublished(error)
                    | CheckpointAttemptNext::Unavailable(error) => return Err(unavailable(error)),
                }
            }
        }
        Err(SandboxStoreError::Unavailable(format!(
            "checkpoint publication exhausted its retry budget: {}",
            last.unwrap_or_else(|| "no driver result".into())
        )))
    }

    /// Run one transaction and name its end.
    // formal: blocked — Open an admitted session, write all rows and send one commit. | Awaited MongoDB driver | rules::checkpoint_attempt_next decides what follows each end; a failed write is aborted before its end is named. | store::sandbox_mongo_integration_tests::transaction_reconciliation_tests::work_authority::cases::checkpoint_publication_retries_only_aborted_authority_fence
    async fn attempt(
        &self,
        mutation: &SandboxCheckpointMutation,
        members: &BTreeSet<String>,
        deadline: Instant,
    ) -> AttemptEnd {
        let members: Vec<&str> = members.iter().map(String::as_str).collect();
        let (client, gate) = (self.rows.client, self.port.member_admission());
        let opened = admit_session_members::<GuardedSession>(
            client,
            gate,
            &members,
            deadline,
            "sandbox_checkpoint",
        );
        let (mut session, admission) = match opened.await {
            Ok(opened) => opened,
            Err(error @ AdmittedOpenError::Timeout) => {
                return CheckpointAttemptEnd::Refused(error.into_store());
            }
            Err(AdmittedOpenError::Driver(error)) => {
                return failed_before_commit(PublishError::Driver(error));
            }
        };
        with_member_permit(admission, async {
            if let Err(error) = self.write(mutation, &mut session).await {
                let _ = session.abort_guarded().await;
                return failed_before_commit(error);
            }
            let outcome = commit_transaction(&mut session).await;
            CheckpointAttemptEnd::Sent {
                outcome,
                at: session.operation_time(),
                written: (),
            }
        })
        .await
    }

    /// Stage all rows of the publication in a new transaction.
    // formal: blocked — Fence the work, read the current Sandbox, prove its Agents and write the rows. | Awaited MongoDB driver | The application names the log format and the transaction checks it again; every step keeps its first error. | store::sandbox_mongo_integration_tests::transaction_reconciliation_tests::work_authority::cases::checkpoint_publication_retries_only_aborted_authority_fence_variant_2
    async fn write(
        &self,
        mutation: &SandboxCheckpointMutation,
        session: &mut ClientSession,
    ) -> Result<(), PublishError> {
        let id = &mutation.guard.sandbox_id;
        let filter = doc! { "_id": id.as_str() };
        if !self.port.uses_segments(id).await? {
            start_transaction(session)
                .await
                .map_err(PublishError::Driver)?;
            self.port.fence_work(session).await?;
            let row = self
                .rows
                .sandboxes
                .find_one(filter)
                .session(&mut *session)
                .await
                .map_err(PublishError::Driver)?
                .ok_or(SandboxStoreError::NotFound)?;
            let current = (self.rows.read_sandbox)(&row)?;
            self.prove_scanned_agents(&current, mutation, session)
                .await?;
            return self.publish_rows(mutation, &current, session).await;
        }
        let mut scope = TransactionScope::start(session)
            .await
            .map_err(PublishError::Driver)?;
        self.port.fence_work(scope.session()).await?;
        let row = scope
            .find_one(self.rows.sandboxes, filter)
            .await
            .map_err(PublishError::Driver)?
            .ok_or(SandboxStoreError::NotFound)?;
        let current = (self.rows.read_sandbox)(&row)?;
        self.prove_scoped_agents(&current, mutation, &mut scope)
            .await?;
        // All captured evidence has been consumed. Remaining checkpoint, event and
        // Sandbox writes retain this transaction; no captured proof escapes release.
        self.publish_rows(mutation, &current, scope.release()).await
    }

    /// Write the checkpoint and its Sandbox, and retire what they replace.
    // formal: core — Replace exactly the Sandbox revision that was read. | MongoDB driver | The checkpoint, the Sandbox, its usage and the retired archives share one transaction. | worktrees::rules::cas_matched_one
    async fn publish_rows(
        &self,
        mutation: &SandboxCheckpointMutation,
        current: &Sandbox,
        session: &mut ClientSession,
    ) -> Result<(), PublishError> {
        let next = &mutation.sandbox;
        self.port.fence_owners(mutation, session).await?;
        let row = checkpoint_document(&next.id, next.revision, &mutation.checkpoint)?;
        self.rows
            .checkpoints
            .insert_one(row)
            .session(&mut *session)
            .await
            .map_err(write_failed)?;
        self.prune_checkpoint_rows(next, session).await?;
        let filter = doc! {
            "_id": current.id.as_str(),
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "channel_reuse_cleanup_execution": { "$exists": false },
            "revision": signed(current.revision, "checkpoint sandbox revision")
                .map_err(|_| SandboxStoreError::Conflict)?,
        };
        let filter = envelope::query(work_publication::sandbox(filter, current.id.as_str())?);
        let advanced = self
            .rows
            .sandboxes
            .update_one(filter, P::replacement(next)?)
            .session(&mut *session)
            .await
            .map_err(write_failed)?;
        if !cas_matched_one(advanced.matched_count) {
            return Err(SandboxStoreError::Conflict.into());
        }
        self.port
            .record_saved(next, current.revision, session)
            .await?;
        // Archive reclamation shares this transaction so metadata and object
        // authority cannot disagree after a retry or ambiguous commit.
        let (held, kept) = (&current.lifecycle.checkpoints, &next.lifecycle.checkpoints);
        for evicted in evicted_archives(held, kept) {
            prune_evicted(self.manifests, current.id.as_str(), evicted, session).await?;
        }
        Ok(())
    }

    // formal: blocked — Delete the checkpoint rows whose epoch the Sandbox no longer names. | Awaited MongoDB driver | No choice here: the filter names both epochs that the next Sandbox keeps. An epoch beyond the signed range is refused. | store::checkpoint_objects::mongo_integration_tests::ambiguous_publication_reconciles_without_losing_the_new_archive
    async fn prune_checkpoint_rows(
        &self,
        sandbox: &Sandbox,
        session: &mut ClientSession,
    ) -> Result<(), PublishError> {
        let kept = &sandbox.lifecycle.checkpoints;
        let epochs = kept
            .latest
            .iter()
            .chain(kept.previous.iter())
            .map(|checkpoint| signed(checkpoint.epoch, "retained checkpoint epoch"))
            .collect::<Result<Vec<_>, _>>()
            .map_err(SandboxStoreError::Corrupt)?;
        self.rows
            .checkpoints
            .delete_many(checkpoint_prune_filter(&sandbox.id, epochs))
            .session(session)
            .await
            .map(|_| ())
            .map_err(PublishError::Driver)
    }

    /// Accept a refusal of work that an earlier attempt has already published.
    // formal: core — Skip the read unless checkpoint_refusal_compared allows it and keep the exact readback answer. | MongoDB driver | The proved comparison gate returns the original error early. | checkpoint_publication::rules::checkpoint_refusal_answer
    async fn refused(
        &self,
        mutation: &SandboxCheckpointMutation,
        error: SandboxStoreError,
    ) -> Result<(), SandboxStoreError> {
        let compared = checkpoint_refusal_compared(
            error == SandboxStoreError::Duplicate,
            error == SandboxStoreError::Conflict,
            mutation.nonblocking,
        );
        if !compared {
            return Err(error);
        }
        checkpoint_refusal_answer(error, self.rows.reconcile_publication(mutation).await)
    }

    /// Read a publication whose commit had no answer, at the time of that commit.
    // formal: blocked — Read the publication in a task of its own, so that a cancelled caller ends no driver call. | Awaited MongoDB driver and Tokio | reconcile_after_unknown compares the rows by rules::checkpoint_publication_confirmed; every other end is unavailable with the text of the commit. | store::checkpoint_objects::mongo_integration_tests::ambiguous_publication_reconciles_without_losing_the_new_archive
    async fn read_back(
        &self,
        mutation: &SandboxCheckpointMutation,
        error: Error,
        at: Timestamp,
    ) -> Result<(), SandboxStoreError> {
        let receipt = PublicationReceipt {
            sandbox: mutation.sandbox.clone(),
            checkpoint: mutation.checkpoint.clone(),
        };
        let client = self.rows.client.clone();
        let sandboxes = self.rows.sandboxes.clone();
        let checkpoints = self.rows.checkpoints.clone();
        let read_sandbox = self.rows.read_sandbox;
        let published = wait_for_reconciliation(
            "checkpoint publication",
            inherit_commands(async move {
                let rows = PublicationRows {
                    client: &client,
                    sandboxes: &sandboxes,
                    checkpoints: &checkpoints,
                    read_sandbox,
                };
                rows.reconcile_after_unknown(&receipt, at).await
            }),
        )
        .await
        .map_err(|deadline| {
            SandboxStoreError::Unavailable(format!("{deadline}; ambiguous commit: {error}"))
        })??;
        if published {
            Ok(())
        } else {
            Err(SandboxStoreError::Unavailable(format!(
                "checkpoint publication commit remained unknown: {error}"
            )))
        }
    }
}

/// Select checkpoint rows with the original owner and a retired checkpoint epoch.
#[doc(hidden)]
// formal: blocked — Select whole Sandbox and checkpoint coordinates before pruning a non-retained epoch. | MongoDB expression and BSON array semantics | The database fixture runs the actual filter on scalar, missing and array-valued fields. | checkpoint_publication::pruning_requires_the_owned_checkpoint_key_and_epoch
pub fn checkpoint_prune_filter(sandbox_id: &SandboxId, retained_epochs: Vec<i64>) -> Document {
    let prefix = format!("{sandbox_id}:");
    doc! {
        "sandbox_id": sandbox_id.as_str(),
        "$expr": { "$and": [
            { "$eq": ["$sandbox_id", { "$literal": sandbox_id.as_str() }] },
            { "$eq": ["$document_schema_version", { "$literal": DOCUMENT_SCHEMA_VERSION }] },
            { "$eq": [{ "$type": "$record" }, "object"] },
            { "$in": [{ "$type": "$record.epoch" }, ["int", "long"]] },
            { "$gt": ["$record.epoch", 0_i64] },
            { "$not": [{ "$in": ["$record.epoch", { "$literal": retained_epochs }] }] },
            { "$in": [{ "$type": "$sandbox_revision" }, ["int", "long"]] },
            { "$gte": ["$sandbox_revision", 0_i64] },
            { "$eq": ["$_id", { "$let": {
                "vars": { "revision": {
                    "$cond": [
                        { "$in": [{ "$type": "$sandbox_revision" }, ["int", "long"]] },
                        { "$toString": "$sandbox_revision" },
                        "",
                    ]
                } },
                "in": { "$concat": [
                    { "$literal": prefix },
                    { "$substrBytes": [
                        { "$concat": ["00000000000000000000", "$$revision"] },
                        { "$strLenBytes": "$$revision" },
                        20,
                    ] },
                ] },
            } }] },
        ] },
    }
}

/// Name the end of an attempt that sent no commit.
// formal: blocked — Keep the members and the refusal, and ask the Kit whether the driver may try again. | MongoDB driver error | The verifier does not see the labels of the error; the test passes each kind. | checkpoint_publication::a_failure_before_the_commit_keeps_its_kind
pub fn failed_before_commit(error: PublishError) -> AttemptEnd {
    match error {
        PublishError::NeedMembers(members) => CheckpointAttemptEnd::NeedMembers(members),
        PublishError::Domain(error) => CheckpointAttemptEnd::Refused(error),
        PublishError::Driver(error) => CheckpointAttemptEnd::Driver {
            transient: is_transient(&error),
            error,
        },
    }
}

/// The archives that the next history no longer names.
///
/// Other unreferenced manifests may still be awaiting publication. Only the
/// completed generation displaced by this validated transition is deletable.
// formal: core — Return the archives that the rule names, in its order. | checkpoint_publication::rules::checkpoint_archives_evicted
pub fn evicted_archives<'a>(
    current: &'a SandboxCheckpointHistory,
    next: &SandboxCheckpointHistory,
) -> Vec<&'a SandboxCheckpointRef> {
    let (older, newer) = (current.previous.as_ref(), current.latest.as_ref());
    let evicted = checkpoint_archives_evicted(
        older.map(|archive| archive.object_reference.as_str()),
        newer.map(|archive| archive.object_reference.as_str()),
        next.latest
            .as_ref()
            .map(|archive| archive.object_reference.as_str()),
        next.previous
            .as_ref()
            .map(|archive| archive.object_reference.as_str()),
    );
    let held = evicted.into_iter().filter_map(|held| match held {
        HeldArchive::Previous => older,
        HeldArchive::Latest => newer,
    });
    held.collect()
}

// formal: blocked — Name a repeated key as a duplicate. | MongoDB driver error | Decided by cma_kit_mongo::transactions::is_duplicate_key; the verifier does not see the codes of the error. | store::sandbox_mongo_integration_tests::background_checkpoint_tests::background_checkpoint_mongo_exclusive_claim_and_stale_pause_publication
fn write_failed(error: Error) -> PublishError {
    if is_duplicate_key(&error) {
        PublishError::Domain(SandboxStoreError::Duplicate)
    } else {
        PublishError::Driver(error)
    }
}

impl From<SandboxStoreError> for PublishError {
    // formal: no decision — Keep the error.
    fn from(error: SandboxStoreError) -> Self {
        Self::Domain(error)
    }
}

impl From<FenceError> for PublishError {
    // formal: blocked — Keep each error in its variant. | MongoDB driver error | The verifier does not see the driver error; the test passes both variants. | checkpoint_publication::every_step_keeps_its_error
    fn from(error: FenceError) -> Self {
        match error {
            FenceError::Domain(error) => Self::Domain(error),
            FenceError::Driver(error) => Self::Driver(error),
        }
    }
}

impl From<TransactionLogError> for PublishError {
    // formal: blocked — Keep each error in its variant. | MongoDB driver error | The verifier does not see the driver error; the test passes both variants. | checkpoint_publication::every_step_keeps_its_error
    fn from(error: TransactionLogError) -> Self {
        match error {
            TransactionLogError::Domain(error) => Self::Domain(error),
            TransactionLogError::Driver(error) => Self::Driver(error),
        }
    }
}

impl From<LifecycleLoadError> for PublishError {
    // formal: blocked — Keep each error in its variant. | MongoDB driver error | The verifier does not see the driver error; the test passes both variants. | checkpoint_publication::every_step_keeps_its_error
    fn from(error: LifecycleLoadError) -> Self {
        match error {
            LifecycleLoadError::Domain(error) => Self::Domain(error),
            LifecycleLoadError::Driver(error) => Self::Driver(error),
        }
    }
}

impl From<EventAppendError> for PublishError {
    // formal: blocked — Keep each error in its variant. | MongoDB driver error | The verifier does not see the driver error; the test passes both variants. | checkpoint_publication::every_step_keeps_its_error
    fn from(error: EventAppendError) -> Self {
        match error {
            EventAppendError::Domain(error) => Self::Domain(error),
            EventAppendError::Driver(error) => Self::Driver(error),
        }
    }
}

impl From<RetentionError> for PublishError {
    // formal: blocked — Report a corrupt archive row as corrupt and keep a driver error. | MongoDB driver error | The verifier does not see the driver error; the test passes both variants. | checkpoint_publication::every_step_keeps_its_error
    fn from(error: RetentionError) -> Self {
        match error {
            RetentionError::Corrupt(detail) => {
                Self::Domain(SandboxStoreError::Corrupt(detail.into()))
            }
            RetentionError::Driver(error) => Self::Driver(error),
        }
    }
}
