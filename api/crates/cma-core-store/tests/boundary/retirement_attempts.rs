use std::sync::atomic::{AtomicUsize, Ordering};

use cma_core_store::operation_claims::folded_retirement::OperationClaimCollision;
use cma_core_store::sandbox_transactions::retirement_attempts::{
    retryable_body_error,
    rules::{
        retirement_attempt, retirement_body_retries, retirement_commit_step,
        retirement_confirmation, retirement_failure_step, retirement_pause, RetirementAttempt,
        RetirementCommit, RetirementFailure, RetirementFailureStep, RetirementPause,
    },
    AttemptFuture, OutboxIdentityCollision, RetirementAttemptError, RetirementTransactionStart,
};
use cma_core_store::{sandbox_transactions::ApplyError, CoreStore};
use cma_kit_mongo::transactions::CommitResolution;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{error::Error, Client};

use super::scripted_server::{accepted, server};

#[test]
fn a_retirement_has_sixteen_attempts() {
    use RetirementTransactionStart::{CallerScope, Runner};
    for (start, begin) in [(Runner, true), (CallerScope, false)] {
        for attempt in 0..16 {
            let pause = attempt != 0;
            assert_eq!(
                retirement_attempt(attempt, start),
                RetirementAttempt::Run { pause, begin }
            );
        }
        for attempt in [16, 17, usize::MAX] {
            assert_eq!(retirement_attempt(attempt, start), RetirementAttempt::Stop);
        }
    }
}

#[test]
fn the_pauses_keep_their_original_windows() {
    for (attempt, base, window) in [
        (1, 500, 1_000),
        (2, 1_000, 2_000),
        (3, 2_000, 3_000),
        (4, 3_000, 4_000),
        (5, 5_000, 5_000),
    ] {
        for (seed, jitter) in [
            (0, 0),
            (window - 1, window - 1),
            (window, 0),
            (u64::MAX, u64::MAX % window),
        ] {
            assert_eq!(
                retirement_pause(attempt, seed),
                RetirementPause::Micros(base + jitter)
            );
        }
    }
    for (attempt, step) in [(0, 0), (6, 3), (7, 4), (15, 12)] {
        assert_eq!(
            retirement_pause(attempt, 9),
            RetirementPause::Contention(step)
        );
    }
}

#[test]
fn only_known_reasons_repeat_a_body() {
    for bits in 0..8 {
        let [transient, outbox, claim] = [1, 2, 4].map(|bit| bits & bit != 0);
        assert_eq!(retirement_body_retries(transient, outbox, claim), bits != 0);
    }
    let driver = || Error::custom("fixture");
    assert!(!retryable_body_error(&driver()));
    assert!(retryable_body_error(&Error::custom(
        OutboxIdentityCollision(driver())
    )));
    assert!(retryable_body_error(&Error::custom(
        OperationClaimCollision(driver())
    )));
}

#[test]
fn a_failed_body_is_repeated_only_after_the_abort_call() {
    use RetirementFailureStep::{Again, Refused};
    let driver = |retryable, aborted, attempt| {
        let failure = RetirementFailure::Driver {
            error: "body",
            retryable,
            aborted,
        };
        retirement_failure_step(failure, attempt)
    };
    for attempt in [0, 14] {
        assert_eq!(driver(true, Ok(()), attempt), Again);
        assert_eq!(driver(true, Err("abort"), attempt), Refused("abort"));
        assert_eq!(driver(false, Ok(()), attempt), Refused("body"));
        assert_eq!(driver(false, Err("abort"), attempt), Refused("body"));
        assert_eq!(
            retirement_failure_step(RetirementFailure::Start("start"), attempt),
            Refused("start")
        );
        assert_eq!(
            retirement_failure_step(RetirementFailure::Domain("domain"), attempt),
            Refused("domain")
        );
    }
    assert_eq!(driver(true, Ok(()), 15), Refused("body"));
    assert_eq!(driver(true, Err("abort"), 15), Refused("body"));
}

#[test]
fn only_a_confirmed_commit_seals() {
    let step = |resolution| retirement_commit_step::<_, &str>(resolution, 7);
    assert_eq!(
        step(CommitResolution::Committed),
        RetirementCommit::Sealed(7)
    );
    assert_eq!(
        step(CommitResolution::Retry("driver")),
        RetirementCommit::Again
    );
    assert_eq!(
        step(CommitResolution::Unknown("driver")),
        RetirementCommit::Confirm(7, "driver")
    );
    assert_eq!(
        step(CommitResolution::Failed("driver")),
        RetirementCommit::Unavailable("driver")
    );
}

#[test]
fn an_unknown_commit_needs_its_durable_record() {
    assert_eq!(retirement_confirmation(Ok(Some(7)), "driver"), Ok(7));
    assert_eq!(
        retirement_confirmation(Ok(None::<u8>), "driver"),
        Err("driver")
    );
    assert_eq!(
        retirement_confirmation(Err::<Option<u8>, _>("read"), "driver"),
        Err("read")
    );
}

/// A store without a server.
async fn unreachable() -> CoreStore {
    let uri = "mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=50&connectTimeoutMS=50";
    let client = Client::with_uri_str(uri).await.unwrap();
    CoreStore::new(client.database("retirement_attempts_fixture"))
}

/// The driver needs a server to start a transaction, and sends nothing for one without an operation.
async fn store() -> CoreStore {
    let (client, _) = server(|_, _| accepted()).await;
    CoreStore::new(client.database("retirement_attempts_fixture"))
}

fn race(claim: bool) -> ApplyError {
    let original = Error::custom("identity race");
    ApplyError::Driver(if claim {
        Error::custom(OperationClaimCollision(original))
    } else {
        Error::custom(OutboxIdentityCollision(original))
    })
}

#[tokio::test]
#[allow(clippy::disallowed_methods)]
async fn the_runner_repeats_lost_races_and_returns_the_original_error() {
    use RetirementTransactionStart::CallerScope;
    let store = store().await;
    for claim in [false, true] {
        let runs = AtomicUsize::new(0);
        let sealed = store
            .retirement_transaction_attempts(
                CallerScope,
                &runs,
                |tx, runs| {
                    Box::pin(async move {
                        tx.start_transaction().await.unwrap();
                        if runs.fetch_add(1, Ordering::Relaxed) < 2 {
                            return Err(race(claim));
                        }
                        Ok(7)
                    })
                },
                async |_| panic!("a known commit needs no confirmation"),
            )
            .await;
        assert_eq!((sealed, runs.load(Ordering::Relaxed)), (Ok(7), 3));

        let runs = AtomicUsize::new(0);
        let lost = store
            .retirement_transaction_attempts(
                CallerScope,
                &runs,
                |tx, runs| {
                    Box::pin(async move {
                        tx.start_transaction().await.unwrap();
                        runs.fetch_add(1, Ordering::Relaxed);
                        Err::<u8, _>(race(claim))
                    })
                },
                async |_| Ok(None),
            )
            .await;
        let text = Error::custom("identity race").to_string();
        assert_eq!(lost, Err(SandboxStoreError::Unavailable(text)));
        assert_eq!(runs.load(Ordering::Relaxed), 16);
    }
}

#[tokio::test]
#[allow(clippy::disallowed_methods)]
async fn the_runner_ends_at_the_first_failure_that_is_no_race() {
    use RetirementTransactionStart::{CallerScope, Runner};
    let store = store().await;
    let text = Error::custom("driver").to_string();
    for (failure, expected) in [
        (0, SandboxStoreError::Unavailable(text.clone())),
        (1, SandboxStoreError::Unavailable(text)),
        (2, SandboxStoreError::Conflict),
    ] {
        let runs = AtomicUsize::new(0);
        let result = store
            .retirement_transaction_attempts(
                CallerScope,
                &runs,
                |tx, runs| {
                    Box::pin(async move {
                        tx.start_transaction().await.unwrap();
                        runs.fetch_add(1, Ordering::Relaxed);
                        let driver = Error::custom("driver");
                        let error = match failure {
                            0 => RetirementAttemptError::Start(driver),
                            1 => RetirementAttemptError::Body(ApplyError::Driver(driver)),
                            _ => ApplyError::Domain(SandboxStoreError::Conflict).into(),
                        };
                        Err::<u8, _>(error)
                    })
                },
                async |_| Ok(None),
            )
            .await;
        assert_eq!((result, runs.load(Ordering::Relaxed)), (Err(expected), 1));
    }
    // The runner's own start needs the server, so the body never runs.
    let result = unreachable()
        .await
        .retirement_transaction_attempts(
            Runner,
            &(),
            |_, ()| -> AttemptFuture<'_, u8, ApplyError> {
                panic!("the transaction did not start")
            },
            async |_| Ok(None),
        )
        .await;
    assert!(matches!(result, Err(SandboxStoreError::Unavailable(_))));
}
