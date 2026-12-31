use cma_core_store::agent_control_attempt::rules::*;

type End = Attempt<&'static str, u16, &'static str, i32, i64>;
type Failure = BodyError<&'static str, i32>;
type Step = BodyStep<&'static str, u16, &'static str, i32>;

const CONFLICT: i32 = 112;

fn conflict(code: &i32) -> bool {
    *code == CONFLICT
}

fn unanswered() -> Completion<&'static str, u16, i32, i64> {
    Completion::Unknown {
        write: 5,
        error: 9,
        operation_time: Some(6),
    }
}

#[test]
fn each_stage_has_its_label_and_its_time() {
    // A lease until 200 and a deadline at 100: only a Restart that goes forward keeps the deadline.
    for (stage, label, limit) in [
        (Stage::RestartDispatch, "restart_dispatch", 100),
        (Stage::RestartReady, "restart_ready", 100),
        (
            Stage::RestartRollbackReserve,
            "restart_rollback_reserve",
            200,
        ),
        (Stage::RestartRollbackSettle, "restart_rollback_settle", 200),
        (Stage::Delete, "delete_settle", 200),
        (Stage::OwnerStop, "owner_stop_settle", 200),
    ] {
        assert_eq!(stage_label(stage), label);
        assert_eq!(stage_limit(stage, 200, 100), limit);
        assert_eq!(stage_limit(stage, 100, 200), 100);
    }
    assert_eq!(stage_time(150, 100, 500), 50);
    assert_eq!(stage_time(10_000, 100, 500), 500);
    assert_eq!(stage_time(100, 100, 500), 0);
    assert_eq!(stage_time(100, 150, 500), 0);
    // The old subtraction stopped at the largest signed number.
    for (limit, now) in [(i64::MAX, i64::MIN), (i64::MAX, -1), (i64::MIN, i64::MAX)] {
        let old = u64::try_from(limit.saturating_sub(now)).unwrap_or_default();
        assert_eq!(stage_time(limit, now, u64::MAX), old);
    }
}

#[test]
fn a_control_starts_only_for_its_own_agent() {
    assert!(authority_accepted(true, Some("agent"), "agent"));
    assert!(!authority_accepted(true, Some("other"), "agent"));
    assert!(!authority_accepted(true, None, "agent"));
    // Without Agent owners no authority is needed.
    assert!(authority_accepted(false, None, "agent"));
    assert!(authority_accepted(false, Some("other"), "agent"));
}

#[test]
fn only_a_write_conflict_runs_again() {
    for (error, source, repeats, reported) in [
        (Failure::Domain("refused"), None, false, "refused"),
        (Failure::Driver(9), Some(9), false, "unavailable"),
        (
            Failure::Driver(CONFLICT),
            Some(CONFLICT),
            true,
            "unavailable",
        ),
        (Failure::Fence(9), Some(9), false, "fence"),
        (Failure::Fence(CONFLICT), Some(CONFLICT), true, "fence"),
    ] {
        let again = || match error {
            Failure::Domain(refusal) => Failure::Domain(refusal),
            Failure::Driver(code) => Failure::Driver(code),
            Failure::Fence(code) => Failure::Fence(code),
        };
        assert_eq!(driver_error(&error).copied(), source);
        assert_eq!(attempt_repeats(&error, conflict), repeats);
        let confirmed = if repeats {
            End::Retry(again())
        } else {
            End::Finished(Err(again()))
        };
        assert_eq!(aborted_attempt(again(), conflict, true), confirmed);
        let unknown = End::UnconfirmedAbort(again());
        assert_eq!(aborted_attempt(again(), conflict, false), unknown);
        assert_eq!(failed_start(again(), true), End::Retry(again()));
        assert_eq!(failed_start(again(), false), unknown);
        assert_eq!(
            reported_error(error, |_| "unavailable", |_| "fence"),
            reported
        );
    }
}

#[test]
fn only_a_live_control_commits_its_write() {
    let late = Step::Abort(Failure::Domain("late"));
    assert_eq!(
        body_step(Some(Ok(Body::Write(5))), true, "late"),
        Step::Commit(5)
    );
    assert_eq!(body_step(Some(Ok(Body::Write(5))), false, "late"), late);
    let unchanged = Some(Ok(Body::Unchanged("same")));
    assert_eq!(body_step(unchanged, true, "late"), Step::Leave("same"));
    let failed = body_step(Some(Err(Failure::Fence(9))), true, "late");
    assert_eq!(failed, Step::Abort(Failure::Fence(9)));
    assert_eq!(body_step(None, true, "late"), late);

    let finished = End::Finished(Ok(Completion::Unchanged("same")));
    assert_eq!(unchanged_attempt("same", Some(Ok(())), "late"), finished);
    let refused = End::UnconfirmedAbort(Failure::Driver(9));
    assert_eq!(unchanged_attempt("same", Some(Err(9)), "late"), refused);
    let silent = End::UnconfirmedAbort(Failure::Domain("late"));
    assert_eq!(unchanged_attempt("same", None, "late"), silent);
}

#[test]
fn a_commit_without_an_answer_keeps_its_write() {
    for (reply, end) in [
        (
            CommitReply::Committed,
            End::Finished(Ok(Completion::Committed(5))),
        ),
        (CommitReply::Unknown(9), End::Finished(Ok(unanswered()))),
        (CommitReply::Late(9), End::UnconfirmedCommit(unanswered())),
        (
            CommitReply::Retry(CONFLICT),
            End::Retry(Failure::Driver(CONFLICT)),
        ),
        (
            CommitReply::Retry(9),
            End::Finished(Err(Failure::Driver(9))),
        ),
        (
            CommitReply::Failed(CONFLICT),
            End::Finished(Err(Failure::Driver(CONFLICT))),
        ),
    ] {
        assert_eq!(committed_attempt(5, reply, conflict, Some(6)), end);
    }
}

#[test]
fn every_end_has_its_label_and_its_next_step() {
    let failure = || Failure::Driver(CONFLICT);
    let done = || Completion::Committed(5);
    for (end, label, settled, source, next) in [
        (
            End::Finished(Ok(done())),
            "committed",
            true,
            None,
            Next::Return(Ok(done())),
        ),
        (
            End::Finished(Ok(unanswered())),
            "commit_readback",
            true,
            Some(9),
            Next::Return(Ok(unanswered())),
        ),
        (
            End::Finished(Ok(Completion::Unchanged("same"))),
            "unchanged",
            true,
            None,
            Next::Return(Ok(Completion::Unchanged("same"))),
        ),
        (
            End::Finished(Err(failure())),
            "failed",
            true,
            Some(CONFLICT),
            Next::Return(Err(failure())),
        ),
        (
            End::Retry(failure()),
            "retry_write_conflict",
            true,
            Some(CONFLICT),
            Next::Again(failure()),
        ),
        (
            End::UnconfirmedAbort(failure()),
            "abort_unconfirmed",
            false,
            Some(CONFLICT),
            Next::Return(Err(failure())),
        ),
        (
            End::UnconfirmedCommit(unanswered()),
            "commit_timeout_readback",
            false,
            None,
            Next::Return(Ok(unanswered())),
        ),
    ] {
        assert_eq!(attempt_label(&end), label);
        assert_eq!(attempt_settled(&end), settled, "{label}");
        assert_eq!(attempt_error(&end).copied(), source, "{label}");
        assert_eq!(attempt_next(end), next, "{label}");
    }
    assert_eq!(last_error(Some(failure()), "late"), failure());
    assert_eq!(last_error::<_, i32>(None, "late"), Failure::Domain("late"));
}

#[test]
fn each_step_error_keeps_its_category() {
    use cma_core_store::{
        agent_control_attempt::{lineage_failure, BodyError},
        agent_control_lineage::snapshot::LineageError,
        agent_log_segments::TransactionLogError,
        guarded::GuardedWriteError,
        sandbox_storage::event_append::EventAppendError,
    };
    use layer2_core::sandbox::store::{AgentControlStoreError, SandboxStoreError};
    let driver = || super::store_errors::driver_error("driver payload");
    let corrupt = |detail: &str| SandboxStoreError::Corrupt(detail.into());
    let table: [(&str, BodyError, Option<&str>); 11] = [
        ("domain", corrupt("payload").into(), Some("payload")),
        ("driver", driver().into(), None),
        (
            "refused guard",
            GuardedWriteError::Invalid("guard".into()).into(),
            Some("guard"),
        ),
        (
            "guard driver",
            GuardedWriteError::Mongo(driver()).into(),
            None,
        ),
        (
            "log",
            TransactionLogError::Domain(corrupt("log")).into(),
            Some("log"),
        ),
        (
            "log driver",
            TransactionLogError::Driver(driver()).into(),
            None,
        ),
        (
            "event",
            EventAppendError::Domain(corrupt("event")).into(),
            Some("event"),
        ),
        (
            "event driver",
            EventAppendError::Driver(driver()).into(),
            None,
        ),
        (
            "receipt",
            lineage_failure(LineageError::ReceiptCorrupt("receipt".into())),
            Some("receipt"),
        ),
        (
            "lineage driver",
            lineage_failure(LineageError::Driver(driver())),
            None,
        ),
        (
            "parents",
            lineage_failure(LineageError::Domain(AgentControlStoreError::Corrupt(
                "parents".into(),
            ))),
            Some("conflict"),
        ),
    ];
    for (name, error, detail) in table {
        match error {
            BodyError::Domain(SandboxStoreError::Corrupt(kept)) => {
                assert_eq!(Some(kept.as_str()), detail, "{name}");
            }
            BodyError::Domain(SandboxStoreError::Conflict) => assert_eq!(name, "parents"),
            BodyError::Driver(error) => {
                assert_eq!(detail, None, "{name}");
                let kept = error.get_custom::<&str>().copied();
                assert_eq!(kept, Some("driver payload"), "{name}");
            }
            BodyError::Domain(_) | BodyError::Fence(_) => panic!("{name}: another category"),
        }
    }
}

#[test]
fn a_refused_control_keeps_its_category() {
    use cma_core_store::{
        agent_control_attempt::BodyError, agent_control_errors::history_error,
        agent_control_transaction::ApplyError,
    };
    for error in super::control_parents::every_control_error() {
        let expected = history_error(error.clone());
        match BodyError::from(ApplyError::Domain(error)) {
            BodyError::Domain(answer) => assert_eq!(answer, expected),
            _ => panic!("{expected:?}: the refusal is lost"),
        }
    }
    let driver = ApplyError::Driver(super::store_errors::driver_error("driver payload"));
    match BodyError::from(driver) {
        BodyError::Driver(error) => assert!(error.to_string().contains("driver payload")),
        _ => panic!("the driver error is lost"),
    }
}

#[test]
fn a_refused_read_keeps_its_category() {
    use cma_core_store::{
        agent_control_attempt::{lineage_history, BodyError},
        agent_control_errors::history_error,
        agent_control_lineage::snapshot::LineageError,
    };
    use layer2_core::sandbox::store::SandboxStoreError;
    for error in super::control_parents::every_control_error() {
        let expected = history_error(error.clone());
        match lineage_history(LineageError::Domain(error)) {
            BodyError::Domain(answer) => assert_eq!(answer, expected),
            _ => panic!("{expected:?}: the refusal is lost"),
        }
    }
    let corrupt = lineage_history(LineageError::ReceiptCorrupt("receipt".into()));
    assert!(matches!(
        corrupt,
        BodyError::Domain(SandboxStoreError::Corrupt(detail)) if detail == "receipt"
    ));
    let driver = LineageError::Driver(super::store_errors::driver_error("driver payload"));
    match lineage_history(driver) {
        BodyError::Driver(error) => assert!(error.to_string().contains("driver payload")),
        _ => panic!("the driver error is lost"),
    }
}
