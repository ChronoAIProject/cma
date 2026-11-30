use super::*;
use crate::store::sandbox_mongo::{
    commit_transaction, is_transient, start_transaction, transient_retry_delay, CommitOutcome,
    TRANSACTION_ATTEMPTS,
};
use crate::store::transaction_terminal::GuardedTerminal as _;
use mongodb::ClientSession;
use std::future::Future;

pub(super) enum IssuanceTxError {
    Custody(CredentialCustodyError),
    Driver(mongodb::error::Error),
}

impl From<CredentialCustodyError> for IssuanceTxError {
    fn from(error: CredentialCustodyError) -> Self {
        Self::Custody(error)
    }
}

pub(super) trait IssuanceBody<T>: Send {
    fn execute(
        &mut self,
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<T, IssuanceTxError>> + Send;
}

pub(super) async fn run<T, B: IssuanceBody<T>>(
    store: &MongoSandboxCredentialStore,
    sandbox: &Sandbox,
    body: B,
) -> Result<T, CredentialCustodyError> {
    run_with_marker(
        store,
        sandbox,
        doc! {"$or":[{"credential_issuance_fence":{"$exists":false}},
        {"credential_issuance_fence":{"$type":"long","$lt":i64::MAX}}]},
        body,
    )
    .await
}

pub(super) async fn run_with_marker<T, B: IssuanceBody<T>>(
    store: &MongoSandboxCredentialStore,
    sandbox: &Sandbox,
    marker_filter: Document,
    body: B,
) -> Result<T, CredentialCustodyError> {
    let mut driver = MongoIssuanceDriver {
        store,
        sandbox,
        marker_filter,
        body,
    };
    run_issuance_tx(&mut driver).await
}

async fn fence_sandbox(
    store: &MongoSandboxCredentialStore,
    sandbox: &Sandbox,
    marker_filter: &Document,
    session: &mut ClientSession,
) -> Result<(), IssuanceTxError> {
    let protocol = sandbox.work.authority_protocol.ok_or_else(corrupt)?;
    let identity =
        crate::store::work_claim_authority::sandbox_claim(sandbox).map_err(|_| corrupt())?;
    let identity = crate::store::work_publication::sandbox(identity, sandbox.id.as_str())
        .map_err(|_| corrupt())?;
    let envelope = crate::store::work_schema::sandbox_version(sandbox);
    let protocol = mongodb::bson::serialize_to_bson(&protocol).map_err(|_| corrupt())?;
    let result = store
        .sandboxes
        .update_one(
            doc! {"$and":[identity, marker_filter.clone(), {
                "$expr":{"$and":[
                    {"$eq":["$document_schema_version", envelope]},
                    {"$eq":["$record.work.authority_protocol", {"$literal": protocol}]},
                ]},
                "record.credential": mongodb::bson::serialize_to_bson(&sandbox.credential)
                    .map_err(|_| corrupt())?,
            }]},
            doc! {"$inc":{"credential_issuance_fence":1_i64}},
        )
        .session(session)
        .await
        .map_err(IssuanceTxError::Driver)?;
    if result.matched_count != 1 {
        return Err(IssuanceTxError::Custody(corrupt()));
    }
    Ok(())
}

trait IssuanceTransactionDriver<T>: Send {
    type Session: Send;
    fn start(
        &mut self,
    ) -> impl Future<Output = Result<Self::Session, mongodb::error::Error>> + Send;
    fn apply(
        &mut self,
        session: &mut Self::Session,
    ) -> impl Future<Output = Result<T, IssuanceTxError>> + Send;
    fn abort(&mut self, session: &mut Self::Session) -> impl Future<Output = ()> + Send;
    fn commit(&mut self, session: &mut Self::Session)
        -> impl Future<Output = CommitOutcome> + Send;
}

struct MongoIssuanceDriver<'a, B> {
    store: &'a MongoSandboxCredentialStore,
    sandbox: &'a Sandbox,
    marker_filter: Document,
    body: B,
}

impl<T, B: IssuanceBody<T>> IssuanceTransactionDriver<T> for MongoIssuanceDriver<'_, B> {
    type Session = ClientSession;

    async fn start(&mut self) -> Result<Self::Session, mongodb::error::Error> {
        let mut session = self.store.client.start_session().await?;
        start_transaction(&mut session).await?;
        Ok(session)
    }

    async fn apply(&mut self, session: &mut Self::Session) -> Result<T, IssuanceTxError> {
        fence_sandbox(self.store, self.sandbox, &self.marker_filter, session).await?;
        self.body.execute(session).await
    }

    async fn abort(&mut self, session: &mut Self::Session) {
        if let Err(abort) = session.abort_guarded().await {
            tracing::warn!(error = %abort, "credential custody abort was not acknowledged");
        }
    }

    async fn commit(&mut self, session: &mut Self::Session) -> CommitOutcome {
        commit_transaction(session).await
    }
}

async fn run_issuance_tx<T, D: IssuanceTransactionDriver<T>>(
    driver: &mut D,
) -> Result<T, CredentialCustodyError> {
    for attempt in 0..TRANSACTION_ATTEMPTS {
        if attempt > 0 {
            tokio::time::sleep(transient_retry_delay(attempt)).await;
        }
        let mut session = match driver.start().await {
            Ok(session) => session,
            Err(error) if is_transient(&error) => continue,
            Err(error) => return Err(unavailable(error)),
        };
        let value = match driver.apply(&mut session).await {
            Ok(value) => value,
            Err(IssuanceTxError::Custody(error)) => {
                driver.abort(&mut session).await;
                return Err(error);
            }
            Err(IssuanceTxError::Driver(error)) if is_transient(&error) => {
                driver.abort(&mut session).await;
                continue;
            }
            Err(IssuanceTxError::Driver(error)) => {
                driver.abort(&mut session).await;
                return Err(unavailable(error));
            }
        };
        match driver.commit(&mut session).await {
            CommitOutcome::Committed => return Ok(value),
            CommitOutcome::Retry(_) => continue,
            // Never retry Unknown: ambiguous commits preserve no-resend custody
            // and delegate read-only reconciliation to the caller.
            CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => {
                return Err(unavailable(error));
            }
        }
    }
    Err(CredentialCustodyError::Unavailable(
        "credential issuance outcome is unresolved".into(),
    ))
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
        ApplyErr(IssuanceTxError),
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

    impl IssuanceTransactionDriver<bool> for FakeDriver {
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

        async fn apply(&mut self, _: &mut ()) -> Result<bool, IssuanceTxError> {
            if matches!(self.steps.front(), Some(Step::ApplyErr(_))) {
                let Some(Step::ApplyErr(error)) = self.steps.pop_front() else {
                    unreachable!()
                };
                return Err(error);
            }
            Ok(true)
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
    async fn retries_write_conflict_and_commit_retry_with_abort_guard() {
        let mut driver = FakeDriver::new(vec![
            Step::StartErr(driver_error(112, &[TRANSIENT_TRANSACTION_ERROR])),
            Step::ApplyErr(IssuanceTxError::Driver(driver_error(
                112,
                &[TRANSIENT_TRANSACTION_ERROR],
            ))),
            Step::Commit(CommitOutcome::Retry(driver_error(
                112,
                &[TRANSIENT_TRANSACTION_ERROR],
            ))),
            Step::Commit(CommitOutcome::Committed),
        ]);
        assert!(run_issuance_tx(&mut driver).await.unwrap());
        assert_eq!(driver.starts, 4);
        assert_eq!(driver.aborts, 1);
    }

    #[tokio::test(start_paused = true)]
    async fn never_retries_unknown_commit_or_custody_domain_errors() {
        let mut unknown = FakeDriver::new(vec![Step::Commit(CommitOutcome::Unknown(
            driver_error(112, &[UNKNOWN_TRANSACTION_COMMIT_RESULT]),
        ))]);
        assert!(matches!(
            run_issuance_tx(&mut unknown).await,
            Err(CredentialCustodyError::Unavailable(_))
        ));
        assert_eq!(unknown.starts, 1);
        assert_eq!(unknown.aborts, 0);

        let mut mixed_unknown =
            FakeDriver::new(vec![Step::ApplyErr(IssuanceTxError::Driver(driver_error(
                112,
                &[
                    TRANSIENT_TRANSACTION_ERROR,
                    UNKNOWN_TRANSACTION_COMMIT_RESULT,
                ],
            )))]);
        assert!(matches!(
            run_issuance_tx(&mut mixed_unknown).await,
            Err(CredentialCustodyError::Unavailable(_))
        ));
        assert_eq!(mixed_unknown.starts, 1);
        assert_eq!(mixed_unknown.aborts, 1);

        let mut domain = FakeDriver::new(vec![Step::ApplyErr(IssuanceTxError::Custody(corrupt()))]);
        assert!(matches!(
            run_issuance_tx(&mut domain).await,
            Err(CredentialCustodyError::Corrupt(_))
        ));
        assert_eq!(domain.starts, 1);
        assert_eq!(domain.aborts, 1);
    }

    #[tokio::test(start_paused = true)]
    async fn bounded_retry_exhaustion_returns_unavailable() {
        let mut driver = FakeDriver::new(
            (0..TRANSACTION_ATTEMPTS)
                .map(|_| {
                    Step::ApplyErr(IssuanceTxError::Driver(driver_error(
                        112,
                        &[TRANSIENT_TRANSACTION_ERROR],
                    )))
                })
                .collect(),
        );
        assert!(matches!(
            run_issuance_tx(&mut driver).await,
            Err(CredentialCustodyError::Unavailable(_))
        ));
        assert_eq!(driver.starts, TRANSACTION_ATTEMPTS);
        assert_eq!(driver.aborts, TRANSACTION_ATTEMPTS);
    }
}
