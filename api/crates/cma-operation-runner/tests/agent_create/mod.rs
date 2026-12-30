use cma_operation_runner::agent_create::{
    AgentCreateEnd, AgentCreateFailure, AgentCreateOutcome, AgentCreateOwnerAction,
    AgentCreatePhase, AgentCreateReadback, AgentCreateStage, AgentCreateWait, decide_agent_create,
};

use AgentCreateEnd::{FailTerminal, KeepWaiting, RetryAt};
use AgentCreateOutcome::{FirstQuotaRetry, OwnerAction, Pending, SecondQuotaRetry, Unavailable};
use AgentCreatePhase::{Closed, Open, Settling};
use AgentCreateReadback::{CurrentAndIncomplete, Inconclusive};
use AgentCreateStage::{AgentReadiness, ParentReadiness, Preparation};

const ADMITTED: i64 = 1_000;
const OLD: i64 = ADMITTED + 15 * 24 * 60 * 60 * 1_000;
const OPEN: AgentCreatePhase<u8> = Open {
    stage: Preparation,
    progress_at_ms: ADMITTED,
    readback: CurrentAndIncomplete,
};

#[test]
fn agent_create_respects_authoritative_settlement() {
    for (outcome, expected) in [
        (
            OwnerAction(AgentCreateOwnerAction::Connection),
            KeepWaiting(AgentCreateWait::Parked(AgentCreateOwnerAction::Connection)),
        ),
        (
            OwnerAction(AgentCreateOwnerAction::RepositoryAccess),
            KeepWaiting(AgentCreateWait::Parked(
                AgentCreateOwnerAction::RepositoryAccess,
            )),
        ),
        (
            Pending,
            FailTerminal(AgentCreateFailure::Stalled(Preparation)),
        ),
        (
            AgentCreateOutcome::VerifiedSuccess(7u8),
            KeepWaiting(AgentCreateWait::PublishSuccess(7u8)),
        ),
        (
            AgentCreateOutcome::PermanentRefusal(9),
            FailTerminal(AgentCreateFailure::Refused(9)),
        ),
    ] {
        assert_eq!(
            decide_agent_create(ADMITTED, OLD, u32::MAX, outcome, OPEN),
            expected
        );
    }

    let uncertain = Open {
        stage: Preparation,
        progress_at_ms: ADMITTED,
        readback: Inconclusive,
    };
    for (now, outcome) in [
        (OLD, Unavailable::<u8, u8>),
        (ADMITTED, AgentCreateOutcome::PermanentRefusal(9)),
    ] {
        assert_eq!(
            decide_agent_create(ADMITTED, now, 1, outcome, uncertain),
            KeepWaiting(AgentCreateWait::ReconcileOnly),
        );
    }
    let success = AgentCreateOutcome::VerifiedSuccess(7u8);
    assert_eq!(
        decide_agent_create(
            ADMITTED,
            OLD,
            1,
            success,
            Settling(AgentCreateFailure::Refused(9))
        ),
        FailTerminal(AgentCreateFailure::Refused(9)),
    );
    assert_eq!(
        decide_agent_create(ADMITTED, OLD, 1, success, Closed::<u8>),
        KeepWaiting(AgentCreateWait::Replay),
    );
}

#[test]
fn agent_create_keeps_each_machine_progress_window() {
    let reached = ADMITTED + 599_000;
    let parent = Open {
        stage: ParentReadiness,
        progress_at_ms: reached,
        readback: CurrentAndIncomplete,
    };
    let agent = Open {
        stage: AgentReadiness,
        progress_at_ms: reached,
        readback: CurrentAndIncomplete,
    };
    for (phase, now, expected) in [
        (
            parent,
            ADMITTED + 600_000,
            KeepWaiting(AgentCreateWait::ContinueUntil(1_200_000)),
        ),
        (
            parent,
            1_200_000,
            FailTerminal(AgentCreateFailure::Stalled(ParentReadiness)),
        ),
        (
            agent,
            779_999,
            KeepWaiting(AgentCreateWait::ContinueUntil(780_000)),
        ),
        (
            agent,
            780_000,
            FailTerminal(AgentCreateFailure::Stalled(AgentReadiness)),
        ),
    ] {
        assert_eq!(
            decide_agent_create(ADMITTED, now, 100, Pending::<u8, u8>, phase),
            expected
        );
    }
}

#[test]
fn agent_create_retry_uses_the_current_budget_and_safe_time_bounds() {
    for (attempts, outcome, delay) in [
        (0, Unavailable::<u8, u8>, 5_000),
        (1, Unavailable, 5_000),
        (2, Unavailable, 10_000),
        (3, Unavailable, 20_000),
        (4, Unavailable, 40_000),
        (5, Unavailable, 60_000),
        (u32::MAX, Unavailable, 60_000),
        (100, FirstQuotaRetry, 5_000),
        (100, SecondQuotaRetry, 10_000),
    ] {
        assert_eq!(
            decide_agent_create(ADMITTED, 0, attempts, outcome, OPEN),
            RetryAt(ADMITTED + delay)
        );
    }
    assert_eq!(
        decide_agent_create(ADMITTED, 600_999, 1, Unavailable::<u8, u8>, OPEN),
        RetryAt(601_000),
    );
    assert_eq!(
        decide_agent_create(i64::MAX - 1, i64::MAX - 1, 1, Unavailable::<u8, u8>, OPEN),
        RetryAt(i64::MAX),
    );
    assert_eq!(
        decide_agent_create(i64::MAX, i64::MAX, 1, Pending::<u8, u8>, OPEN),
        FailTerminal(AgentCreateFailure::Stalled(Preparation)),
    );
    assert_eq!(
        decide_agent_create(
            i64::MIN,
            i64::MIN,
            1,
            Unavailable::<u8, u8>,
            Open {
                stage: Preparation,
                progress_at_ms: i64::MIN,
                readback: CurrentAndIncomplete
            },
        ),
        RetryAt(i64::MIN + 5_000),
    );
}
