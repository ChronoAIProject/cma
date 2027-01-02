use cma_operation_runner::fenced_timeout::{
    restart_agent::{finish_restart, RestartCompletion},
    restart_agent_rules::*,
};
use std::cell::RefCell;

#[test]
fn restart_cutoff_wins_ties_and_never_extends() {
    assert_eq!(
        restart_timer(45_000, 40_999, 1_000_000),
        RestartTimer::Cutoff { remaining_ms: 1 }
    );
    assert_eq!(
        restart_timer(45_000, 40_999, 999_999),
        RestartTimer::OpenTimeout
    );
    assert_eq!(
        restart_timer(45_000, 41_000, u128::MAX),
        RestartTimer::Rollback
    );
    assert_eq!(restart_timer(i64::MIN, i64::MIN, 0), RestartTimer::Rollback);
    assert_eq!(
        restart_timer(i64::MAX, i64::MIN, u128::MAX),
        RestartTimer::Cutoff {
            remaining_ms: i64::MAX as u64
        }
    );
}

#[test]
fn restart_only_samples_recoverable_results() {
    use RestartObservation as Input;
    for (input, expected) in [
        (Input::Attached(7), RestartAction::Continue(7)),
        (Input::StaleFence, RestartAction::StaleFence),
        (Input::AccessRevoked, RestartAction::Superseded),
        (Input::CutoffTimer, RestartAction::Rollback),
        (
            Input::OpenTimer,
            RestartAction::SampleClock(RestartPending::OpenTimer),
        ),
        (
            Input::Failed(9),
            RestartAction::SampleClock(RestartPending::Failed(9)),
        ),
        (
            Input::Custody(CustodyLoss::Expired),
            RestartAction::SampleClock(RestartPending::Custody(CustodyLoss::Expired)),
        ),
        (
            Input::Custody(CustodyLoss::Withdrawn),
            RestartAction::SampleClock(RestartPending::Custody(CustodyLoss::Withdrawn)),
        ),
    ] {
        assert_eq!(restart_observation(input), expected);
    }
}

#[test]
fn restart_cutoff_precedes_custody_refusal() {
    let withdrawn = RestartPending::<u8>::Custody(CustodyLoss::Withdrawn);
    let expired = RestartPending::<u8>::Custody(CustodyLoss::Expired);
    assert_eq!(
        restart_recovery(&withdrawn, 41_000, Ok::<_, u8>(40_999)),
        Ok(RestartRecovery::StaleFence)
    );
    assert_eq!(
        restart_recovery(&withdrawn, 41_000, Ok::<_, u8>(41_000)),
        Ok(RestartRecovery::Rollback)
    );
    assert_eq!(
        restart_recovery(&expired, 41_000, Ok::<_, u8>(40_999)),
        Ok(RestartRecovery::Retry)
    );
    assert_eq!(restart_recovery(&expired, 41_000, Err(9)), Err(9));
}

#[test]
fn restart_generation_requires_a_representable_successor() {
    assert_eq!(restart_generation(None), None);
    assert_eq!(restart_generation(Some(0)), Some(1));
    assert_eq!(restart_generation(Some(u64::MAX - 1)), Some(u64::MAX));
    assert_eq!(restart_generation(Some(u64::MAX)), None);
}

#[test]
fn restart_skew_retries_only_inside_tolerance() {
    assert_eq!(restart_skew_ms(41_000, 38_999), None);
    assert_eq!(restart_skew_ms(41_000, 39_000), Some(2_001));
    assert_eq!(restart_skew_ms(41_000, 40_999), Some(2));
    assert_eq!(restart_skew_ms(41_000, 41_000), None);
    assert_eq!(restart_skew_ms(i64::MAX, i64::MIN), None);
}

#[tokio::test]
async fn restart_ready_releases_before_sampling() {
    for (write, clock, expected, order) in [
        (
            RestartReady::StaleFence,
            Ok(41_000),
            Ok(RestartCompletion::StaleFence),
            &["release"][..],
        ),
        (RestartReady::Failed(9), Ok(41_000), Err(9), &["release"]),
        (
            RestartReady::Superseded,
            Err(13),
            Err(13),
            &["release", "clock"],
        ),
        (
            RestartReady::Superseded,
            Ok(40_999),
            Ok(RestartCompletion::Superseded),
            &["release", "clock"],
        ),
        (
            RestartReady::Superseded,
            Ok(41_000),
            Ok(RestartCompletion::RollbackAtCutoff),
            &["release", "clock"],
        ),
    ] {
        let steps = RefCell::new(Vec::new());
        let result = finish_restart(
            write,
            41_000,
            || steps.borrow_mut().push("release"),
            || {
                steps.borrow_mut().push("clock");
                clock
            },
            || Ok::<(), ()>(()),
            || async { steps.borrow_mut().push("recover") },
            || async { steps.borrow_mut().push("record") },
        )
        .await;
        assert_eq!(result, expected);
        assert_eq!(steps.into_inner(), order);
    }
}

#[tokio::test]
async fn restart_activation_has_one_followup() {
    for (activation, followup) in [(Ok(()), "record"), (Err(7), "recover")] {
        let steps = RefCell::new(Vec::new());
        let result = finish_restart(
            RestartReady::<u8>::Applied,
            41_000,
            || steps.borrow_mut().push("release"),
            || {
                steps.borrow_mut().push("clock");
                Ok(41_000)
            },
            || {
                steps.borrow_mut().push("activate");
                activation
            },
            || async { steps.borrow_mut().push("recover") },
            || async { steps.borrow_mut().push("record") },
        )
        .await;
        assert_eq!(result, Ok(RestartCompletion::Published));
        assert_eq!(steps.into_inner(), ["activate", followup]);
    }
}

#[test]
fn restart_requires_capability_then_fresh_attachment_custody() {
    use RestartAttachmentStep::*;
    assert_eq!(
        restart_attachment_step(None, Some(false), None::<Result<u8, u8>>),
        GenerationConflict
    );
    assert_eq!(
        restart_attachment_step(Some(8), None, Some(Ok::<u8, u8>(13))),
        CheckCapability
    );
    assert_eq!(
        restart_attachment_step(Some(8), Some(false), Some(Ok::<u8, u8>(13))),
        ReserveRollback
    );
    assert_eq!(
        restart_attachment_step(Some(8), Some(true), None::<Result<u8, u8>>),
        ReadCustody
    );
    assert_eq!(
        restart_attachment_step(Some(8), Some(true), Some(Err::<u8, u8>(9))),
        RefuseCustody(9)
    );
    assert_eq!(
        restart_attachment_step(Some(8), Some(true), Some(Ok::<u8, u8>(13))),
        Stage {
            generation: 8,
            lease: 13
        }
    );
}

#[test]
fn restart_resume_skips_clock_and_equality_reserves() {
    use RestartEntry::*;
    assert_eq!(restart_entry(true, 45_000, Some(Err(17u8))), ResumeRollback);
    assert_eq!(
        restart_entry(false, 45_000, None::<Result<i64, u8>>),
        SampleClock
    );
    assert_eq!(
        restart_entry(false, 45_000, Some(Err(17u8))),
        InvalidClock(17)
    );
    assert_eq!(
        restart_entry(false, 45_000, Some(Ok::<_, u8>(40_999))),
        Execute
    );
    assert_eq!(
        restart_entry(false, 45_000, Some(Ok::<_, u8>(41_000))),
        ReserveRollback
    );
    assert_eq!(
        restart_entry(false, i64::MIN, Some(Ok::<_, u8>(i64::MIN))),
        ReserveRollback
    );
}
