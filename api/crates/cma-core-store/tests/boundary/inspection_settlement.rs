//! A confirmation is repeated only after a known abort, and an unknown commit is read back.
use cma_core_store::{
    agent_inspection_park::settlement::{rules::*, settle_confirmation, ConfirmTransaction},
    sandbox_storage::retirement_receipt::TRANSACTION_ATTEMPTS,
    sandbox_transactions::ApplyError,
    transaction_terminal::publication::CommitOutcome,
};
use cma_kit_mongo::transactions::CommitResolution;
use layer2_core::{agent_ownership::OwnershipError, sandbox::store::SandboxStoreError};
use mongodb::{
    bson::doc,
    error::{
        Error, ErrorKind, WriteConcernError, WriteFailure, TRANSIENT_TRANSACTION_ERROR,
        UNKNOWN_TRANSACTION_COMMIT_RESULT,
    },
};
use std::collections::VecDeque;

pub(super) fn driver_error(code: i32, labels: &[&str]) -> Error {
    let concern: WriteConcernError = mongodb::bson::deserialize_from_document(doc! {
        "code": code, "codeName": "WriteConflict", "errmsg": "synthetic",
        "errorLabels": labels,
    })
    .unwrap();
    Error::from(ErrorKind::Write(WriteFailure::WriteConcernError(concern)))
}

enum Step {
    StartErr(Error),
    Apply(Result<bool, ApplyError>),
    Commit(CommitOutcome),
}

struct FakeDriver {
    steps: VecDeque<Step>,
    reconcile: bool,
    starts: usize,
    aborts: usize,
    reconciles: usize,
}

impl FakeDriver {
    fn new(steps: Vec<Step>, reconcile: bool) -> Self {
        Self {
            steps: steps.into(),
            reconcile,
            starts: 0,
            aborts: 0,
            reconciles: 0,
        }
    }
}

impl ConfirmTransaction for FakeDriver {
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

    async fn apply(&mut self, _: &mut ()) -> Result<bool, ApplyError> {
        if matches!(self.steps.front(), Some(Step::Apply(_))) {
            let Some(Step::Apply(outcome)) = self.steps.pop_front() else {
                unreachable!()
            };
            return outcome;
        }
        Ok(true)
    }

    async fn abort(&mut self, _: &mut ()) -> Result<(), Error> {
        self.aborts += 1;
        Ok(())
    }

    async fn commit(&mut self, _: &mut ()) -> CommitOutcome {
        match self.steps.pop_front().expect("unexpected commit") {
            Step::Commit(outcome) => outcome,
            _ => panic!("expected commit outcome"),
        }
    }

    async fn confirmed(&mut self) -> Result<bool, SandboxStoreError> {
        self.reconciles += 1;
        Ok(self.reconcile)
    }
}

#[tokio::test(start_paused = true)]
async fn retries_write_conflict_and_commit_retry_with_abort_guard() {
    let mut driver = FakeDriver::new(
        vec![
            Step::StartErr(driver_error(112, &[TRANSIENT_TRANSACTION_ERROR])),
            Step::Apply(Err(ApplyError::Driver(driver_error(
                112,
                &[TRANSIENT_TRANSACTION_ERROR],
            )))),
            Step::Commit(CommitOutcome::Retry(driver_error(
                112,
                &[TRANSIENT_TRANSACTION_ERROR],
            ))),
            Step::Commit(CommitOutcome::Committed),
        ],
        false,
    );
    settle_confirmation(&mut driver).await.unwrap();
    assert_eq!(driver.starts, 4);
    assert_eq!(driver.aborts, 1);
    assert_eq!(driver.reconciles, 0);
}

#[tokio::test(start_paused = true)]
async fn unknown_commit_reconciles_by_readback_without_retrying() {
    for durable in [true, false] {
        let mut driver = FakeDriver::new(
            vec![Step::Commit(CommitOutcome::Unknown(driver_error(
                112,
                &[UNKNOWN_TRANSACTION_COMMIT_RESULT],
            )))],
            durable,
        );
        let result = settle_confirmation(&mut driver).await;
        if durable {
            assert!(result.is_ok());
        } else {
            assert!(matches!(result, Err(OwnershipError::Stale)));
        }
        assert_eq!(driver.starts, 1);
        assert_eq!(driver.aborts, 0);
        assert_eq!(driver.reconciles, 1);
    }
}

#[tokio::test(start_paused = true)]
async fn stale_domain_and_exhaustion_abort_and_do_not_spin() {
    let mut stale = FakeDriver::new(vec![Step::Apply(Ok(false))], false);
    assert!(matches!(
        settle_confirmation(&mut stale).await,
        Err(OwnershipError::Stale)
    ));
    assert_eq!((stale.starts, stale.aborts), (1, 1));

    let mut conflict = FakeDriver::new(
        vec![Step::Apply(Err(ApplyError::Domain(
            SandboxStoreError::Conflict,
        )))],
        false,
    );
    assert!(matches!(
        settle_confirmation(&mut conflict).await,
        Err(OwnershipError::Unavailable(_))
    ));
    assert_eq!((conflict.starts, conflict.aborts), (1, 1));

    let mut exhausted = FakeDriver::new(
        (0..TRANSACTION_ATTEMPTS)
            .map(|_| {
                Step::Apply(Err(ApplyError::Driver(driver_error(
                    112,
                    &[TRANSIENT_TRANSACTION_ERROR],
                ))))
            })
            .collect(),
        false,
    );
    assert!(matches!(
        settle_confirmation(&mut exhausted).await,
        Err(OwnershipError::Unavailable(_))
    ));
    assert_eq!(
        (exhausted.starts, exhausted.aborts),
        (TRANSACTION_ATTEMPTS, TRANSACTION_ATTEMPTS)
    );
}

#[tokio::test(start_paused = true)]
async fn only_a_transient_start_is_repeated() {
    assert!(start_repeats(true));
    assert!(!start_repeats(false));
    for labels in [
        vec![],
        vec![
            TRANSIENT_TRANSACTION_ERROR,
            UNKNOWN_TRANSACTION_COMMIT_RESULT,
        ],
    ] {
        let error = driver_error(112, &labels);
        let text = error.to_string();
        let mut driver = FakeDriver::new(vec![Step::StartErr(error)], false);
        match settle_confirmation(&mut driver).await {
            Err(OwnershipError::Unavailable(told)) => assert_eq!(told, text),
            other => panic!("{other:?}"),
        }
        assert_eq!((driver.starts, driver.aborts), (1, 0));
    }
}

#[test]
fn every_write_result_has_its_name() {
    let driver = |labels: &[&str]| Err(ApplyError::Driver(driver_error(112, labels)));
    let both = [
        TRANSIENT_TRANSACTION_ERROR,
        UNKNOWN_TRANSACTION_COMMIT_RESULT,
    ];
    for (result, name, step) in [
        (Ok(true), Applied::Written, AppliedStep::Commit),
        (Ok(false), Applied::Unchanged, AppliedStep::Stale),
        (driver(&both[..1]), Applied::Transient, AppliedStep::Repeat),
        (driver(&both[1..]), Applied::Refused, AppliedStep::Fail),
        (driver(&both), Applied::Refused, AppliedStep::Fail),
        (driver(&[]), Applied::Refused, AppliedStep::Fail),
        (
            Err(ApplyError::Domain(SandboxStoreError::Conflict)),
            Applied::Refused,
            AppliedStep::Fail,
        ),
    ] {
        assert_eq!(Applied::from(&result), name);
        assert_eq!(applied_step(name), step);
    }
}

#[test]
fn every_commit_result_has_its_step() {
    let committed = commit_step::<u8>(CommitResolution::Committed);
    assert_eq!(committed, CommitStep::Confirmed);
    assert_eq!(commit_step(CommitResolution::Retry(1)), CommitStep::Repeat);
    let unknown = commit_step(CommitResolution::Unknown(2));
    assert_eq!(unknown, CommitStep::ReadBack);
    assert_eq!(
        commit_step(CommitResolution::Failed(3)),
        CommitStep::Fail(3)
    );
}

#[tokio::test(start_paused = true)]
async fn a_refused_write_keeps_its_text() {
    let driver = || driver_error(8_000, &[]);
    let hidden = SandboxStoreError::Unavailable(driver().to_string());
    for (error, text) in [
        (
            ApplyError::Domain(SandboxStoreError::Conflict),
            SandboxStoreError::Conflict.to_string(),
        ),
        (ApplyError::Driver(driver()), hidden.to_string()),
    ] {
        let mut fake = FakeDriver::new(vec![Step::Apply(Err(error))], false);
        match settle_confirmation(&mut fake).await {
            Err(OwnershipError::Unavailable(told)) => assert_eq!(told, text),
            other => panic!("{other:?}"),
        }
        assert_eq!((fake.starts, fake.aborts), (1, 1));
    }
    let failed = CommitOutcome::Failed(driver());
    let mut fake = FakeDriver::new(vec![Step::Commit(failed)], true);
    match settle_confirmation(&mut fake).await {
        Err(OwnershipError::Unavailable(told)) => assert_eq!(told, driver().to_string()),
        other => panic!("{other:?}"),
    }
    // A failed commit is neither aborted nor read back.
    assert_eq!((fake.starts, fake.aborts, fake.reconciles), (1, 0, 0));
}
