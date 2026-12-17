//! Old cleanup journals never grant an ordinary restore authority to resurrect removed paths.
use crate::store::sandbox_mongo::{
    commit_transaction, is_transient, start_transaction, transient_retry_delay, CommitOutcome,
    MongoSandboxStore, TRANSACTION_ATTEMPTS,
};
use crate::store::sandboxes::read_sandbox;
use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::sandbox::{
    store::{RetiredRuntimeCleanupPlan, SandboxStoreError},
    Sandbox,
};
use mongodb::bson::{doc, Document};
use mongodb::ClientSession;

enum CleanupError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

impl From<SandboxStoreError> for CleanupError {
    fn from(error: SandboxStoreError) -> Self {
        Self::Domain(error)
    }
}

impl From<crate::store::work_publication::FenceError> for CleanupError {
    fn from(error: crate::store::work_publication::FenceError) -> Self {
        match error {
            crate::store::work_publication::FenceError::Domain(error) => Self::Domain(error),
            crate::store::work_publication::FenceError::Driver(error) => Self::Driver(error),
        }
    }
}

trait CleanupTransactionDriver {
    type Session;
    async fn start(&mut self) -> Result<Self::Session, mongodb::error::Error>;
    async fn apply(&mut self, session: &mut Self::Session) -> Result<(), CleanupError>;
    async fn abort(&mut self, session: &mut Self::Session);
    async fn commit(&mut self, session: &mut Self::Session) -> CommitOutcome;
}

struct MongoCleanupDriver<'a> {
    store: &'a MongoSandboxStore,
    sandbox: &'a Sandbox,
}

impl CleanupTransactionDriver for MongoCleanupDriver<'_> {
    type Session = ClientSession;

    async fn start(&mut self) -> Result<Self::Session, mongodb::error::Error> {
        let mut session = self.store.client.start_session().await?;
        start_transaction(&mut session).await?;
        Ok(session)
    }

    async fn apply(&mut self, session: &mut Self::Session) -> Result<(), CleanupError> {
        // `start_transaction` already runs `work_publication::fence_current` when
        // executing inside `work_publication::scope`. Fence explicitly only when
        // invoked outside that task-local scope to avoid duplicate writes.
        if !crate::store::work_publication::is_scoped() {
            crate::store::work_publication::fence_transaction(self.store, session).await?;
        }
        let parent = self
            .store
            .sandboxes
            .find_one(doc! {"_id": self.sandbox.id.as_str()})
            .session(&mut *session)
            .await
            .map_err(CleanupError::Driver)?
            .ok_or(CleanupError::Domain(SandboxStoreError::NotFound))?;
        if !crate::store::work_lease_update::sandbox_matches(
            Some(&read_sandbox(&parent)?),
            self.sandbox,
        ) || parent.contains_key("channel_reuse_cleanup_execution")
        {
            return Err(CleanupError::Domain(SandboxStoreError::Conflict));
        }
        let database = self
            .store
            .client
            .database(&self.store.sandboxes.namespace().db);
        for name in [
            "channel_reuse_cleanup_tombstones",
            "owned_workspace_cleanup_tombstones_v1",
        ] {
            if database
                .collection::<Document>(name)
                .find_one(doc! {"$or":[
                    {"sandbox_id": self.sandbox.id.as_str()},
                    {"record.seal.target.sandbox_id": self.sandbox.id.as_str()},
                    {"record.admission.sandbox_id": self.sandbox.id.as_str()}
                ]})
                .session(&mut *session)
                .await
                .map_err(CleanupError::Driver)?
                .is_some()
            {
                return Err(CleanupError::Domain(SandboxStoreError::Unavailable(
                    "retained legacy removal evidence requires explicit migration before restore"
                        .into(),
                )));
            }
        }
        for rows in [&self.store.agents, &self.store.workspaces] {
            if rows
                .find_one(doc! {"$and":[
                    {"$or":[
                        {"sandbox_id": self.sandbox.id.as_str()},
                        {"record.sandbox_id": self.sandbox.id.as_str()}
                    ]},
                    {"$or":[
                        {"channel_reuse_cleanup_execution": {"$exists": true}},
                        {"owned_workspace_cleanup_admission_v1": {"$exists": true}}
                    ]}
                ]})
                .session(&mut *session)
                .await
                .map_err(CleanupError::Driver)?
                .is_some()
            {
                return Err(CleanupError::Domain(SandboxStoreError::Conflict));
            }
        }
        let changed = self
            .store
            .sandboxes
            .update_one(
                crate::store::work_schema::query(parent),
                doc! {"$inc": {"cleanup_restore_fence": 1_i64}},
            )
            .session(&mut *session)
            .await
            .map_err(CleanupError::Driver)?;
        if changed.matched_count != 1 {
            return Err(CleanupError::Domain(SandboxStoreError::Conflict));
        }
        Ok(())
    }

    async fn abort(&mut self, session: &mut Self::Session) {
        if let Err(error) = session.abort_guarded().await {
            tracing::warn!(error = %error, "cleanup restore abort was not acknowledged");
        }
    }

    async fn commit(&mut self, session: &mut Self::Session) -> CommitOutcome {
        commit_transaction(session).await
    }
}

pub(super) async fn paths(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
) -> Result<RetiredRuntimeCleanupPlan, SandboxStoreError> {
    let mut driver = MongoCleanupDriver { store, sandbox };
    run_paths(&mut driver).await
}

async fn run_paths<D: CleanupTransactionDriver>(
    driver: &mut D,
) -> Result<RetiredRuntimeCleanupPlan, SandboxStoreError> {
    for attempt in 0..TRANSACTION_ATTEMPTS {
        if attempt > 0 {
            tokio::time::sleep(transient_retry_delay(attempt)).await;
        }
        let mut session = match driver.start().await {
            Ok(session) => session,
            Err(error) if is_transient(&error) => continue,
            Err(error) => return Err(start_error(error)),
        };
        match driver.apply(&mut session).await {
            Ok(()) => {}
            Err(CleanupError::Domain(error)) => {
                driver.abort(&mut session).await;
                return Err(error);
            }
            Err(CleanupError::Driver(error)) if is_transient(&error) => {
                driver.abort(&mut session).await;
                continue;
            }
            Err(CleanupError::Driver(error)) => {
                driver.abort(&mut session).await;
                return Err(unavailable(error));
            }
        }
        match driver.commit(&mut session).await {
            CommitOutcome::Committed => {
                return Ok(RetiredRuntimeCleanupPlan {
                    agents: vec![],
                    workspaces: vec![],
                });
            }
            CommitOutcome::Retry(_) => continue,
            CommitOutcome::Unknown(_) | CommitOutcome::Failed(_) => {
                return Err(SandboxStoreError::Conflict);
            }
        }
    }
    Err(SandboxStoreError::Conflict)
}

fn start_error(error: mongodb::error::Error) -> SandboxStoreError {
    if let mongodb::error::ErrorKind::Custom(custom) = error.kind.as_ref() {
        if matches!(
            custom.downcast_ref::<SandboxStoreError>(),
            Some(SandboxStoreError::Conflict)
        ) {
            return SandboxStoreError::Conflict;
        }
    }
    unavailable(error)
}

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
}
