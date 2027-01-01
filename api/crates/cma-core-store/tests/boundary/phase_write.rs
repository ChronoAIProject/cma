use super::image_update_followup::driver_error;
use super::retained_revive_readback::{revive, unreachable_session, unreachable_store};
use super::store_errors;
use cma_core_store::guarded::GuardedWriteError;
use cma_core_store::retained_revive_agents::RetainedReviveAgentReadError;
use cma_core_store::sandbox_storage::event_append::EventAppendError;
use cma_core_store::sandbox_transactions::phase_write::{
    abort_attempt, finish_readback, observe_commit, observe_write, store_error, PhaseWrite,
    TransactionMeasurement,
};
use cma_core_store::sandbox_transactions::phase_write_rules::{
    abort_awaits_reply, acknowledged_outcome, phase_next, phase_outcome, MeasuredOutcome,
    PhaseNext, PhaseResult,
};
use cma_core_store::sandbox_transactions::ApplyError;
use cma_core_store::transaction_terminal::publication::CommitOutcome;
use cma_operation_runner::fenced_timeout::Confirmed;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::error::Error;
use std::sync::{Arc, Mutex};

/// Keeps the measured ends of the transactions of one test.
#[derive(Clone, Default)]
pub(super) struct Measured(Arc<Mutex<Vec<MeasuredOutcome>>>);

impl Measured {
    pub(super) fn outcomes(&self) -> Vec<MeasuredOutcome> {
        self.0.lock().unwrap().clone()
    }
}

impl TransactionMeasurement for Measured {
    fn finish(self, outcome: MeasuredOutcome) {
        self.0.lock().unwrap().push(outcome);
    }
}

fn error(transient: bool) -> Error {
    if transient {
        driver_error(&["TransientTransactionError"])
    } else {
        Error::custom("driver")
    }
}

#[tokio::test]
async fn a_transaction_that_never_starts_runs_no_write() {
    let measured = Measured::default();
    let result = unreachable_store()
        .await
        .run_phase_write::<_, (), _>(
            &(),
            &revive(),
            || measured.clone(),
            |_, _, _| panic!("no transaction started"),
        )
        .await;
    assert!(matches!(result, Err(SandboxStoreError::Unavailable(_))));
    let outcomes = measured.outcomes();
    assert!(!outcomes.is_empty() && outcomes.len() <= 5);
    assert!(outcomes.iter().all(|outcome| matches!(
        outcome,
        MeasuredOutcome::Unconfirmed | MeasuredOutcome::Aborted
    )));
}

#[test]
fn every_result_has_one_continuation() {
    use MeasuredOutcome as M;
    for (written, next, outcome) in [
        (
            Ok(Confirmed::Applied(())),
            PhaseNext::Commit,
            M::Unconfirmed,
        ),
        (
            Ok(Confirmed::Replayed(())),
            PhaseNext::Answer,
            M::ConfirmedByReadback,
        ),
        (Ok(Confirmed::StaleFence), PhaseNext::Answer, M::Refused),
        (Ok(Confirmed::Superseded), PhaseNext::Answer, M::Refused),
        (
            Err(ApplyError::Driver(error(true))),
            PhaseNext::Retry,
            M::Aborted,
        ),
        (
            Err(ApplyError::Driver(error(false))),
            PhaseNext::Refuse,
            M::Unconfirmed,
        ),
        (
            Err(ApplyError::Domain(SandboxStoreError::Conflict)),
            PhaseNext::Refuse,
            M::Unconfirmed,
        ),
    ] {
        let result = observe_write(&written);
        assert_eq!(phase_next(result), next, "{result:?}");
        assert_eq!(phase_outcome(result), outcome, "{result:?}");
    }
    for (committed, next, outcome) in [
        (CommitOutcome::Committed, PhaseNext::Publish, M::Committed),
        (
            CommitOutcome::Unknown(error(false)),
            PhaseNext::ReadBack,
            M::Unconfirmed,
        ),
        (
            CommitOutcome::Retry(error(true)),
            PhaseNext::Retry,
            M::Aborted,
        ),
        (
            CommitOutcome::Failed(error(false)),
            PhaseNext::Refuse,
            M::Unconfirmed,
        ),
    ] {
        let result = observe_commit(&committed);
        assert_eq!(phase_next(result), next, "{result:?}");
        assert_eq!(phase_outcome(result), outcome, "{result:?}");
    }
    for (transient, next) in [(true, PhaseNext::Retry), (false, PhaseNext::Refuse)] {
        assert_eq!(phase_next(PhaseResult::StartFailed { transient }), next);
    }
}

#[test]
fn an_error_keeps_its_kind_and_its_text() {
    let driver = || store_errors::driver_error("driver");
    let text = driver().to_string();
    for error in [
        ApplyError::from(GuardedWriteError::Mongo(driver())),
        ApplyError::from(EventAppendError::Driver(driver())),
        ApplyError::from(RetainedReviveAgentReadError::Driver(driver())),
        ApplyError::Driver(driver()),
    ] {
        assert!(matches!(&error, ApplyError::Driver(error) if error.to_string() == text));
        assert!(
            matches!(store_error(error), SandboxStoreError::Unavailable(found) if found == text)
        );
    }
    let invalid = ApplyError::from(GuardedWriteError::Invalid("row".into()));
    assert!(matches!(store_error(invalid), SandboxStoreError::Corrupt(found) if found == "row"));
    let refusals = store_errors::every_store_error;
    for (((name, event), (_, page)), (_, plain)) in
        refusals().into_iter().zip(refusals()).zip(refusals())
    {
        let named = format!("{plain:?}");
        for error in [
            ApplyError::from(EventAppendError::Domain(event)),
            ApplyError::from(RetainedReviveAgentReadError::Domain(page)),
            ApplyError::Domain(plain),
        ] {
            assert!(matches!(error, ApplyError::Domain(_)), "{name}");
            assert_eq!(format!("{:?}", store_error(error)), named);
        }
    }
}

#[tokio::test]
async fn an_unanswered_abort_keeps_the_answer_and_is_unconfirmed() {
    use MeasuredOutcome as M;
    for (outcome, waits) in [
        (M::Refused, true),
        (M::ConfirmedByReadback, true),
        (M::Aborted, false),
        (M::Unconfirmed, false),
        (M::Committed, false),
    ] {
        assert_eq!(abort_awaits_reply(outcome), waits, "{outcome:?}");
        assert_eq!(acknowledged_outcome(outcome, true), outcome);
        assert_eq!(acknowledged_outcome(outcome, false), M::Unconfirmed);
    }
    for outcome in [M::Refused, M::ConfirmedByReadback] {
        let (_, _, mut session) = unreachable_session().await;
        let measured = Measured::default();
        abort_attempt(&mut session, Some(measured.clone()), outcome)
            .await
            .unwrap();
        assert_eq!(measured.outcomes(), [M::Unconfirmed]);
    }
}

#[test]
fn a_readback_is_measured_by_its_result() {
    let found = Measured::default();
    assert_eq!(finish_readback(found.clone(), Ok(7)).unwrap(), 7);
    assert_eq!(found.outcomes(), [MeasuredOutcome::ConfirmedByReadback]);
    let missing = Measured::default();
    assert!(matches!(
        finish_readback::<()>(missing.clone(), Err(SandboxStoreError::Conflict)),
        Err(SandboxStoreError::Conflict)
    ));
    assert_eq!(missing.outcomes(), [MeasuredOutcome::Unconfirmed]);
    let _: PhaseWrite<(), Measured> = PhaseWrite::Known(Confirmed::StaleFence);
}
