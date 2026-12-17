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
    ApplyOutcome(TransitionOutcome),
    ApplyErr(ProgressApplyError),
    Commit(CommitOutcome),
}

struct FakeDriver {
    steps: VecDeque<Step>,
    starts: usize,
    refusal_aborts: usize,
    best_effort_aborts: usize,
}

impl FakeDriver {
    fn new(steps: Vec<Step>) -> Self {
        Self {
            steps: steps.into(),
            starts: 0,
            refusal_aborts: 0,
            best_effort_aborts: 0,
        }
    }
}

impl ColdCreateProgressDriver for FakeDriver {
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

    async fn apply(&mut self, _: &mut ()) -> Result<TransitionOutcome, ProgressApplyError> {
        match self.steps.front() {
            Some(Step::ApplyErr(_)) => {
                let Some(Step::ApplyErr(error)) = self.steps.pop_front() else {
                    unreachable!()
                };
                Err(error)
            }
            Some(Step::ApplyOutcome(_)) => {
                let Some(Step::ApplyOutcome(outcome)) = self.steps.pop_front() else {
                    unreachable!()
                };
                Ok(outcome)
            }
            _ => Ok(TransitionOutcome::Applied),
        }
    }

    async fn abort_refusal(&mut self, _: &mut ()) -> Result<(), Error> {
        self.refusal_aborts += 1;
        Ok(())
    }

    async fn abort_best_effort(&mut self, _: &mut ()) {
        self.best_effort_aborts += 1;
    }

    async fn commit(&mut self, _: &mut ()) -> CommitOutcome {
        match self.steps.pop_front().expect("unexpected commit") {
            Step::Commit(outcome) => outcome,
            _ => panic!("expected commit outcome"),
        }
    }
}

#[tokio::test(start_paused = true)]
async fn retries_write_conflict_on_start_apply_and_commit_retry() {
    let mut driver = FakeDriver::new(vec![
        Step::StartErr(driver_error(112, &[TRANSIENT_TRANSACTION_ERROR])),
        Step::ApplyErr(ProgressApplyError::Driver(driver_error(
            112,
            &[TRANSIENT_TRANSACTION_ERROR],
        ))),
        Step::Commit(CommitOutcome::Retry(driver_error(
            112,
            &[TRANSIENT_TRANSACTION_ERROR],
        ))),
        Step::Commit(CommitOutcome::Committed),
    ]);
    assert_eq!(
        run_transactional_cold_create_progress(&mut driver)
            .await
            .unwrap(),
        TransitionOutcome::Applied
    );
    assert_eq!(driver.starts, 4);
    assert_eq!(driver.best_effort_aborts, 1);
    assert_eq!(driver.refusal_aborts, 0);
}

#[tokio::test(start_paused = true)]
async fn never_retries_unknown_commit_stale_fence_or_domain_errors() {
    let mut unknown = FakeDriver::new(vec![Step::Commit(CommitOutcome::Unknown(driver_error(
        112,
        &[UNKNOWN_TRANSACTION_COMMIT_RESULT],
    )))]);
    assert!(matches!(
        run_transactional_cold_create_progress(&mut unknown).await,
        Err(SandboxStoreError::Unavailable(_))
    ));
    assert_eq!(unknown.starts, 1);
    assert_eq!(unknown.refusal_aborts, 0);
    assert_eq!(unknown.best_effort_aborts, 0);

    let mut mixed_unknown = FakeDriver::new(vec![Step::ApplyErr(ProgressApplyError::Driver(
        driver_error(
            112,
            &[
                TRANSIENT_TRANSACTION_ERROR,
                UNKNOWN_TRANSACTION_COMMIT_RESULT,
            ],
        ),
    ))]);
    assert!(matches!(
        run_transactional_cold_create_progress(&mut mixed_unknown).await,
        Err(SandboxStoreError::Unavailable(_))
    ));
    assert_eq!(mixed_unknown.starts, 1);
    assert_eq!(mixed_unknown.best_effort_aborts, 1);

    for refusal in [TransitionOutcome::StaleFence, TransitionOutcome::Superseded] {
        let mut driver = FakeDriver::new(vec![Step::ApplyOutcome(refusal)]);
        assert_eq!(
            run_transactional_cold_create_progress(&mut driver)
                .await
                .unwrap(),
            refusal
        );
        assert_eq!(driver.starts, 1);
        assert_eq!(driver.refusal_aborts, 1);
    }

    let mut conflict = FakeDriver::new(vec![Step::ApplyErr(ProgressApplyError::Domain(
        SandboxStoreError::Conflict,
    ))]);
    assert!(matches!(
        run_transactional_cold_create_progress(&mut conflict).await,
        Err(SandboxStoreError::Conflict)
    ));
    assert_eq!(conflict.starts, 1);
    assert_eq!(conflict.refusal_aborts, 1);
}

#[tokio::test(start_paused = true)]
async fn bounded_retry_exhaustion_returns_unavailable() {
    let mut driver = FakeDriver::new(
        (0..TRANSACTION_ATTEMPTS)
            .map(|_| {
                Step::ApplyErr(ProgressApplyError::Driver(driver_error(
                    112,
                    &[TRANSIENT_TRANSACTION_ERROR],
                )))
            })
            .collect(),
    );
    assert!(matches!(
        run_transactional_cold_create_progress(&mut driver).await,
        Err(SandboxStoreError::Unavailable(_))
    ));
    assert_eq!(driver.starts, TRANSACTION_ATTEMPTS);
    assert_eq!(driver.best_effort_aborts, TRANSACTION_ATTEMPTS);
}
