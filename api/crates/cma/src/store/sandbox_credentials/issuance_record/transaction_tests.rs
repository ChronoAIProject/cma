use super::*;
use mongodb::error::{
    Error, ErrorKind, WriteConcernError, WriteFailure, TRANSIENT_TRANSACTION_ERROR,
    UNKNOWN_TRANSACTION_COMMIT_RESULT,
};
use std::collections::VecDeque;

fn driver_error(code: i32, labels: &[&str]) -> Error {
    let concern: WriteConcernError = mongodb::bson::deserialize_from_document(doc! {
        "code": code,
        "codeName": "WriteConflict",
        "errmsg": "synthetic",
        "errorLabels": labels,
    })
    .unwrap();
    Error::from(ErrorKind::Write(WriteFailure::WriteConcernError(concern)))
}

enum Step {
    StartErr(Error),
    ApplyStep(AdmittedIssuanceStep),
    ApplyErr(IssuanceWriteError),
    Commit(CommitOutcome),
}

struct FakeDriver {
    steps: VecDeque<Step>,
    starts: usize,
    aborts: Vec<&'static str>,
}

fn outcome_label(outcome: TransactionOutcome) -> &'static str {
    match outcome {
        TransactionOutcome::Committed => "committed",
        TransactionOutcome::ConfirmedByReadback => "confirmed_by_readback",
        TransactionOutcome::Refused => "refused",
        TransactionOutcome::Aborted => "aborted",
        TransactionOutcome::Unconfirmed => "unconfirmed",
    }
}

impl FakeDriver {
    fn new(steps: Vec<Step>) -> Self {
        Self {
            steps: steps.into(),
            starts: 0,
            aborts: Vec::new(),
        }
    }
}

impl AdmittedIssuanceDriver for FakeDriver {
    type Session = ();

    fn begin_measurement(&self) -> Option<Transaction> {
        None
    }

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

    async fn apply(&mut self, _: &mut ()) -> Result<AdmittedIssuanceStep, IssuanceWriteError> {
        match self.steps.front() {
            Some(Step::ApplyErr(_)) => {
                let Some(Step::ApplyErr(error)) = self.steps.pop_front() else {
                    unreachable!()
                };
                Err(error)
            }
            Some(Step::ApplyStep(_)) => {
                let Some(Step::ApplyStep(step)) = self.steps.pop_front() else {
                    unreachable!()
                };
                Ok(step)
            }
            _ => Ok(AdmittedIssuanceStep::Commit),
        }
    }

    async fn abort(
        &mut self,
        _: &mut (),
        _: Option<Transaction>,
        outcome: TransactionOutcome,
    ) -> mongodb::error::Result<()> {
        self.aborts.push(outcome_label(outcome));
        Ok(())
    }

    async fn commit(&mut self, _: &mut ()) -> CommitOutcome {
        match self.steps.pop_front().expect("unexpected commit") {
            Step::Commit(outcome) => outcome,
            _ => panic!("expected commit outcome"),
        }
    }

    fn authority_refused(&self) -> CredentialCustodyError {
        corrupt()
    }
}

#[tokio::test(start_paused = true)]
async fn retries_write_conflict_on_start_apply_and_commit_retry() {
    let mut driver = FakeDriver::new(vec![
        Step::StartErr(driver_error(112, &[TRANSIENT_TRANSACTION_ERROR])),
        Step::ApplyErr(IssuanceWriteError::Driver(driver_error(
            112,
            &[TRANSIENT_TRANSACTION_ERROR],
        ))),
        Step::Commit(CommitOutcome::Retry(driver_error(
            112,
            &[TRANSIENT_TRANSACTION_ERROR],
        ))),
        Step::Commit(CommitOutcome::Committed),
    ]);
    assert!(run_admitted_issuance_tx(&mut driver).await.unwrap());
    assert_eq!(driver.starts, 4);
    assert_eq!(driver.aborts, vec!["aborted"]);
}

#[tokio::test(start_paused = true)]
async fn never_retries_unknown_commit_or_mixed_unknown_labels() {
    let mut unknown = FakeDriver::new(vec![Step::Commit(CommitOutcome::Unknown(driver_error(
        112,
        &[UNKNOWN_TRANSACTION_COMMIT_RESULT],
    )))]);
    assert!(matches!(
        run_admitted_issuance_tx(&mut unknown).await,
        Err(CredentialCustodyError::Unavailable(_))
    ));
    assert_eq!(unknown.starts, 1);
    assert!(unknown.aborts.is_empty());

    let mut failed = FakeDriver::new(vec![Step::Commit(CommitOutcome::Failed(driver_error(
        112,
        &[],
    )))]);
    assert!(matches!(
        run_admitted_issuance_tx(&mut failed).await,
        Err(CredentialCustodyError::Unavailable(_))
    ));
    assert_eq!(failed.starts, 1);
    assert!(failed.aborts.is_empty());

    let mut mixed_unknown = FakeDriver::new(vec![Step::ApplyErr(IssuanceWriteError::Driver(
        driver_error(
            112,
            &[
                TRANSIENT_TRANSACTION_ERROR,
                UNKNOWN_TRANSACTION_COMMIT_RESULT,
            ],
        ),
    ))]);
    assert!(matches!(
        run_admitted_issuance_tx(&mut mixed_unknown).await,
        Err(CredentialCustodyError::Unavailable(_))
    ));
    assert_eq!(mixed_unknown.starts, 1);
    assert_eq!(mixed_unknown.aborts, vec!["unconfirmed"]);
}

#[tokio::test(start_paused = true)]
async fn never_retries_refusals_stale_authority_or_domain_errors() {
    let mut refused = FakeDriver::new(vec![Step::ApplyStep(AdmittedIssuanceStep::Refuse)]);
    assert!(!run_admitted_issuance_tx(&mut refused).await.unwrap());
    assert_eq!(refused.starts, 1);
    assert_eq!(refused.aborts, vec!["refused"]);

    let mut stale = FakeDriver::new(vec![Step::ApplyStep(
        AdmittedIssuanceStep::AuthorityRefused,
    )]);
    assert!(matches!(
        run_admitted_issuance_tx(&mut stale).await,
        Err(CredentialCustodyError::Corrupt(_))
    ));
    assert_eq!(stale.starts, 1);
    assert_eq!(stale.aborts, vec!["refused"]);

    let mut domain = FakeDriver::new(vec![Step::ApplyErr(IssuanceWriteError::Custody(corrupt()))]);
    assert!(matches!(
        run_admitted_issuance_tx(&mut domain).await,
        Err(CredentialCustodyError::Corrupt(_))
    ));
    assert_eq!(domain.starts, 1);
    assert_eq!(domain.aborts, vec!["unconfirmed"]);
}

#[tokio::test(start_paused = true)]
async fn bounded_retry_exhaustion_returns_unavailable() {
    let mut driver = FakeDriver::new(
        (0..TRANSACTION_ATTEMPTS)
            .map(|_| {
                Step::ApplyErr(IssuanceWriteError::Driver(driver_error(
                    112,
                    &[TRANSIENT_TRANSACTION_ERROR],
                )))
            })
            .collect(),
    );
    assert!(matches!(
        run_admitted_issuance_tx(&mut driver).await,
        Err(CredentialCustodyError::Unavailable(_))
    ));
    assert_eq!(driver.starts, TRANSACTION_ATTEMPTS);
    assert_eq!(driver.aborts.len(), TRANSACTION_ATTEMPTS);
}
