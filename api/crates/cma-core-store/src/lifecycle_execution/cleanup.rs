//! Old cleanup journals never grant an ordinary restore authority to resurrect removed paths.

use super::cleanup_rules::{
    cleanup_aborts, cleanup_fences, cleanup_next, cleanup_parent_released, removal_evidence,
    removal_read, removal_refusal, start_refusal, BoxedRefusal, CleanupNext, CleanupResult,
    RemovalEvidence, RemovalRead, RemovalRefusal, StartRefusal,
};
use crate::sandbox_storage::retirement_receipt::TRANSACTION_ATTEMPTS;
use crate::sandbox_transactions::ApplyError as CleanupError;
use crate::transaction_terminal::publication::{
    commit_transaction, start_transaction, CommitOutcome,
};
use crate::transaction_terminal::GuardedTerminal as _;
use crate::worktrees::rules::cas_matched_one;
use crate::CoreStore;
use cma_kit_mongo::{retry::transient_retry_delay, transactions::is_transient};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    store::{sandbox_content_matches, RetiredRuntimeCleanupPlan, SandboxStoreError},
    Sandbox,
};
use mongodb::bson::{doc, Document};
use mongodb::ClientSession;

/// The other owners' part in this transaction.
pub trait CleanupRestoreRecords: Sync {
    /// Whether `start_transaction` already fences the claimed work of this task.
    fn publication_scoped(&self) -> bool;

    /// Compare and advance the claimed rows on the caller's transaction.
    fn fence<'a>(
        &'a self,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), CleanupError>>;

    fn decode_sandbox(&self, row: &Document) -> Result<Sandbox, SandboxStoreError>;

    /// Accept every readable envelope version in an exact Sandbox filter.
    fn versioned(&self, filter: Document) -> Document;
}

trait CleanupTransactionDriver {
    type Session;
    async fn start(&mut self) -> Result<Self::Session, mongodb::error::Error>;
    async fn apply(&mut self, session: &mut Self::Session) -> Result<(), CleanupError>;
    async fn abort(&mut self, session: &mut Self::Session);
    async fn commit(&mut self, session: &mut Self::Session) -> CommitOutcome;
}

struct MongoCleanupDriver<'a, Records> {
    store: &'a CoreStore,
    records: &'a Records,
    sandbox: &'a Sandbox,
}

impl<Records: CleanupRestoreRecords> CleanupTransactionDriver for MongoCleanupDriver<'_, Records> {
    type Session = ClientSession;

    // formal: no decision — Open a session and start the shared fenced transaction.
    async fn start(&mut self) -> Result<Self::Session, mongodb::error::Error> {
        let mut session = self.store.database().client().start_session().await?;
        start_transaction(&mut session).await?;
        Ok(session)
    }

    // formal: blocked — Compare the parent, refuse retained removal evidence, then advance the parent's restore fence. | MongoDB driver, BSON and Sandbox aggregates | Decided by lifecycle_execution::cleanup_rules::cleanup_fences, lifecycle_execution::cleanup_rules::cleanup_parent_released, lifecycle_execution::cleanup_rules::removal_read, lifecycle_execution::cleanup_rules::removal_evidence, lifecycle_execution::cleanup_rules::removal_refusal and worktrees::rules::cas_matched_one. | lifecycle_cleanup::only_the_expected_parent_without_a_reuse_cleanup_is_released
    async fn apply(&mut self, session: &mut Self::Session) -> Result<(), CleanupError> {
        let conflict = || CleanupError::Domain(SandboxStoreError::Conflict);
        // The start of a transaction already fences the claimed work inside a
        // publication scope. Fence here only outside it to avoid duplicate writes.
        if cleanup_fences(self.records.publication_scoped()) {
            self.records.fence(session).await?;
        }
        let sandboxes = self.store.sandboxes();
        let parent = sandboxes
            .find_one(doc! {"_id": self.sandbox.id.as_str()})
            .session(&mut *session)
            .await
            .map_err(CleanupError::Driver)?
            .ok_or(CleanupError::Domain(SandboxStoreError::NotFound))?;
        let current = self
            .records
            .decode_sandbox(&parent)
            .map_err(CleanupError::Domain)?;
        if !cleanup_parent_released(
            &current,
            self.sandbox,
            |current: &Sandbox, expected: &Sandbox| {
                sandbox_content_matches(Some(current), expected)
            },
            parent.contains_key("channel_reuse_cleanup_execution"),
        ) {
            return Err(conflict());
        }
        let sandbox = self.sandbox.id.as_str();
        let mut done = 0;
        while let Some(read) = removal_read(done) {
            let rows = match read {
                RemovalRead::ReuseTombstones => self
                    .store
                    .database()
                    .collection::<Document>("channel_reuse_cleanup_tombstones"),
                RemovalRead::WorkspaceTombstones => self
                    .store
                    .database()
                    .collection::<Document>("owned_workspace_cleanup_tombstones_v1"),
                RemovalRead::Agents => self.store.agents(),
                RemovalRead::Workspaces => self.store.workspaces(),
            };
            let found = rows
                .find_one(evidence_filter(removal_evidence(read), sandbox))
                .session(&mut *session)
                .await
                .map_err(CleanupError::Driver)?
                .is_some();
            match removal_refusal(read, found) {
                Some(RemovalRefusal::Unavailable) => {
                    return Err(CleanupError::Domain(SandboxStoreError::Unavailable(
                        "retained legacy removal evidence requires explicit migration before restore"
                            .into(),
                    )));
                }
                Some(RemovalRefusal::Conflict) => return Err(conflict()),
                None => {}
            }
            done += 1;
        }
        let changed = sandboxes
            .update_one(
                self.records.versioned(parent),
                doc! {"$inc": {"cleanup_restore_fence": 1_i64}},
            )
            .session(&mut *session)
            .await
            .map_err(CleanupError::Driver)?;
        if cas_matched_one(changed.matched_count) {
            Ok(())
        } else {
            Err(conflict())
        }
    }

    // formal: no decision — Abort through the guarded terminal and report a missing acknowledgment.
    async fn abort(&mut self, session: &mut Self::Session) {
        if let Err(error) = session.abort_guarded().await {
            tracing::warn!(error = %error, "cleanup restore abort was not acknowledged");
        }
    }

    // formal: no decision — Forward to the shared commit.
    async fn commit(&mut self, session: &mut Self::Session) -> CommitOutcome {
        commit_transaction(session).await
    }
}

/// The filter of a search for removals that still hold a path of this Sandbox.
#[doc(hidden)]
// formal: blocked — Write the evidence of one list as a filter. | MongoDB query filter | Every path and every mark comes from removal_evidence. A mark that is stored with null counts too. | lifecycle_cleanup::removal_evidence_is_found_at_every_path
pub fn evidence_filter(evidence: RemovalEvidence, sandbox: &str) -> Document {
    let (first, second, third) = evidence.parents;
    let parents: Vec<_> = [Some(first), Some(second), third]
        .into_iter()
        .flatten()
        .map(|path| doc! {path: sandbox})
        .collect();
    let parents = doc! {"$or": parents};
    match evidence.markers {
        None => parents,
        Some((one, other)) => doc! {"$and": [
            parents,
            {"$or": [{one: {"$exists": true}}, {other: {"$exists": true}}]}
        ]},
    }
}

impl CoreStore {
    /// Release the paths of a retired runtime after checking that no old
    /// removal still holds them.
    // formal: no decision — Run the cleanup transaction with the MongoDB driver.
    pub async fn retired_runtime_cleanup_plan(
        &self,
        records: &impl CleanupRestoreRecords,
        sandbox: &Sandbox,
    ) -> Result<RetiredRuntimeCleanupPlan, SandboxStoreError> {
        let mut driver = MongoCleanupDriver {
            store: self,
            records,
            sandbox,
        };
        run_paths(&mut driver).await
    }
}

// formal: core — Run the transaction again only after a known abort, within the shared attempts. | Tokio retry and MongoDB driver | cleanup_aborts selects the reply that ends the loop. | lifecycle_execution::cleanup_rules::cleanup_next
async fn run_paths<D: CleanupTransactionDriver>(
    driver: &mut D,
) -> Result<RetiredRuntimeCleanupPlan, SandboxStoreError> {
    for attempt in 0..TRANSACTION_ATTEMPTS {
        if attempt > 0 {
            tokio::time::sleep(transient_retry_delay(attempt)).await;
        }
        let (result, refusal) = attempt_paths(driver).await;
        match cleanup_next(result) {
            CleanupNext::Complete => {
                return Ok(RetiredRuntimeCleanupPlan {
                    agents: vec![],
                    workspaces: vec![],
                });
            }
            CleanupNext::Retry => {}
            CleanupNext::Commit | CleanupNext::Refuse => return Err(refusal),
        }
    }
    Err(SandboxStoreError::Conflict)
}

/// The last result of one attempt, and the error that a refusal of it reports.
// formal: core — Start, apply and commit once, and abort exactly a body that did not apply. | MongoDB driver | cleanup_aborts selects the body that must be aborted. | lifecycle_execution::cleanup_rules::cleanup_next
async fn attempt_paths<D: CleanupTransactionDriver>(
    driver: &mut D,
) -> (CleanupResult, SandboxStoreError) {
    let mut session = match driver.start().await {
        Ok(session) => session,
        Err(error) => {
            let transient = is_transient(&error);
            return (CleanupResult::StartFailed { transient }, start_error(error));
        }
    };
    let (body, refusal) = match driver.apply(&mut session).await {
        Ok(()) => (CleanupResult::BodyApplied, SandboxStoreError::Conflict),
        Err(CleanupError::Domain(error)) => (CleanupResult::BodyRefused, error),
        Err(CleanupError::Driver(error)) => {
            let transient = is_transient(&error);
            (CleanupResult::BodyFailed { transient }, unavailable(error))
        }
    };
    if cleanup_aborts(body) {
        driver.abort(&mut session).await;
    }
    if cleanup_next(body) != CleanupNext::Commit {
        return (body, refusal);
    }
    let committed = match driver.commit(&mut session).await {
        CommitOutcome::Committed => CleanupResult::Committed,
        CommitOutcome::Retry(_) => CleanupResult::CommitAborted,
        CommitOutcome::Unknown(_) | CommitOutcome::Failed(_) => CleanupResult::CommitUnresolved,
    };
    (committed, SandboxStoreError::Conflict)
}

// formal: blocked — Recover the conflict that the publication fence wrapped in the driver's custom error. | mongodb::error::ErrorKind and std::any::Any | Decided by lifecycle_execution::cleanup_rules::start_refusal. | unanswered_reads::an_unstarted_cleanup_restores_nothing
fn start_error(error: mongodb::error::Error) -> SandboxStoreError {
    let boxed = match error.kind.as_ref() {
        mongodb::error::ErrorKind::Custom(custom) => custom
            .downcast_ref::<SandboxStoreError>()
            .map(|refusal| match refusal {
                SandboxStoreError::Conflict => BoxedRefusal::Conflict,
                _ => BoxedRefusal::Other,
            }),
        _ => None,
    };
    match start_refusal(boxed) {
        StartRefusal::Conflict => SandboxStoreError::Conflict,
        StartRefusal::Unavailable => unavailable(error),
    }
}

// formal: no decision — Keep the driver's text in the store error.
fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::error::{
        Error, ErrorKind, WriteConcernError, WriteFailure, TRANSIENT_TRANSACTION_ERROR,
        UNKNOWN_TRANSACTION_COMMIT_RESULT,
    };
    use std::collections::VecDeque;

    fn driver_error(code: i32, labels: &[&str]) -> Error {
        let concern: WriteConcernError = mongodb::bson::deserialize_from_document(doc! {
            "code": code, "codeName": "WriteConflict", "errmsg": "synthetic",
            "errorLabels": labels,
        })
        .unwrap();
        Error::from(ErrorKind::Write(WriteFailure::WriteConcernError(concern)))
    }

    enum Step {
        StartErr(Error),
        ApplyErr(CleanupError),
        Commit(CommitOutcome),
    }

    struct FakeDriver {
        steps: VecDeque<Step>,
        starts: usize,
        aborts: usize,
    }

    impl FakeDriver {
        fn new(steps: Vec<Step>) -> Self {
            Self {
                steps: steps.into(),
                starts: 0,
                aborts: 0,
            }
        }
    }

    impl CleanupTransactionDriver for FakeDriver {
        type Session = ();

        async fn start(&mut self) -> Result<(), Error> {
            self.starts += 1;
            if matches!(self.steps.front(), Some(Step::StartErr(_))) {
                let Some(Step::StartErr(error)) = self.steps.pop_front() else {
                    unreachable!()
                };
                return Err(error);
            }
            Ok(())
        }

        async fn apply(&mut self, _: &mut ()) -> Result<(), CleanupError> {
            if matches!(self.steps.front(), Some(Step::ApplyErr(_))) {
                let Some(Step::ApplyErr(error)) = self.steps.pop_front() else {
                    unreachable!()
                };
                return Err(error);
            }
            Ok(())
        }

        async fn abort(&mut self, _: &mut ()) {
            self.aborts += 1;
        }

        async fn commit(&mut self, _: &mut ()) -> CommitOutcome {
            match self.steps.pop_front().expect("unexpected commit") {
                Step::Commit(outcome) => outcome,
                _ => panic!("expected commit outcome"),
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn retries_write_conflict_and_commit_retry_while_aborting_each_failed_body() {
        let mut driver = FakeDriver::new(vec![
            Step::StartErr(driver_error(112, &[TRANSIENT_TRANSACTION_ERROR])),
            Step::ApplyErr(CleanupError::Driver(driver_error(
                112,
                &[TRANSIENT_TRANSACTION_ERROR],
            ))),
            Step::Commit(CommitOutcome::Retry(driver_error(
                112,
                &[TRANSIENT_TRANSACTION_ERROR],
            ))),
            Step::Commit(CommitOutcome::Committed),
        ]);
        let plan = run_paths(&mut driver).await.unwrap();
        assert!(plan.agents.is_empty() && plan.workspaces.is_empty());
        assert_eq!(driver.starts, 4);
        assert_eq!(driver.aborts, 1);
    }

    #[tokio::test(start_paused = true)]
    async fn early_domain_and_nontransient_errors_abort_without_retrying() {
        for error in [
            CleanupError::Domain(SandboxStoreError::NotFound),
            CleanupError::Domain(SandboxStoreError::Conflict),
            CleanupError::Domain(SandboxStoreError::Unavailable("legacy".into())),
            CleanupError::Driver(driver_error(13, &[])),
        ] {
            let mut driver = FakeDriver::new(vec![Step::ApplyErr(error)]);
            assert!(run_paths(&mut driver).await.is_err());
            assert_eq!(driver.starts, 1);
            assert_eq!(driver.aborts, 1);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn unknown_commit_never_retries_and_exhaustion_returns_conflict() {
        let mut unknown = FakeDriver::new(vec![Step::Commit(CommitOutcome::Unknown(
            driver_error(112, &[UNKNOWN_TRANSACTION_COMMIT_RESULT]),
        ))]);
        assert_eq!(
            run_paths(&mut unknown).await,
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(unknown.starts, 1);
        assert_eq!(unknown.aborts, 0);

        let mut exhausted = FakeDriver::new(
            (0..TRANSACTION_ATTEMPTS)
                .map(|_| {
                    Step::ApplyErr(CleanupError::Driver(driver_error(
                        112,
                        &[TRANSIENT_TRANSACTION_ERROR],
                    )))
                })
                .collect(),
        );
        assert_eq!(
            run_paths(&mut exhausted).await,
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(exhausted.starts, TRANSACTION_ATTEMPTS);
        assert_eq!(exhausted.aborts, TRANSACTION_ATTEMPTS);
    }

    #[tokio::test(start_paused = true)]
    async fn a_wrapped_conflict_stays_a_conflict() {
        for (wrapped, expected) in [
            (SandboxStoreError::Conflict, SandboxStoreError::Conflict),
            (
                SandboxStoreError::NotFound,
                SandboxStoreError::Unavailable(
                    Error::custom(SandboxStoreError::NotFound).to_string(),
                ),
            ),
        ] {
            let mut driver = FakeDriver::new(vec![Step::StartErr(Error::custom(wrapped))]);
            assert_eq!(run_paths(&mut driver).await, Err(expected));
            assert_eq!((driver.starts, driver.aborts), (1, 0));
        }
    }

    #[test]
    fn removal_evidence_is_found_in_every_stored_form() {
        let filter = |read| evidence_filter(removal_evidence(read), "sbx");
        for read in [
            RemovalRead::ReuseTombstones,
            RemovalRead::WorkspaceTombstones,
        ] {
            assert_eq!(
                filter(read),
                doc! {"$or":[
                    {"sandbox_id": "sbx"},
                    {"record.seal.target.sandbox_id": "sbx"},
                    {"record.admission.sandbox_id": "sbx"}
                ]}
            );
        }
        for read in [RemovalRead::Agents, RemovalRead::Workspaces] {
            assert_eq!(
                filter(read),
                doc! {"$and":[
                    {"$or":[{"sandbox_id": "sbx"}, {"record.sandbox_id": "sbx"}]},
                    {"$or":[
                        {"channel_reuse_cleanup_execution": {"$exists": true}},
                        {"owned_workspace_cleanup_admission_v1": {"$exists": true}}
                    ]}
                ]}
            );
        }
    }
}
