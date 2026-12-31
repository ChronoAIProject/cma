use cma_operation_runner::agent_create_end::{
    decide_agent_create, CreateChildReadback, CreateClock, CreateDecision, CreateFailure,
    CreateOutcome, CreateOwnerWait, CreatePhase, CreateStage, CreateWait, QuotaRetry,
};

type Outcome = CreateOutcome<&'static str, &'static str, &'static str>;
type Phase = CreatePhase<&'static str, &'static str, &'static str>;

fn open(
    stage: CreateStage,
    checkpoint_ms: Option<i64>,
    outcome: Outcome,
    child: CreateChildReadback,
) -> Phase {
    CreatePhase::Open {
        stage,
        checkpoint_ms,
        outcome,
        child,
    }
}

#[test]
fn owner_waits_park_without_expiry() {
    for block in [
        CreateOwnerWait::Connection("connect-provider"),
        CreateOwnerWait::RepositoryAccess("restore-repository-access"),
    ] {
        for clock in [
            CreateClock {
                store_ms: 0,
                high_water_ms: 0,
            },
            CreateClock {
                store_ms: 1_296_000_000,
                high_water_ms: 1_296_000_000,
            },
            CreateClock {
                store_ms: i64::MIN,
                high_water_ms: i64::MAX,
            },
        ] {
            for child in [
                CreateChildReadback::Inconclusive,
                CreateChildReadback::NoUncreditedProgress,
            ] {
                assert_eq!(
                    decide_agent_create(
                        0,
                        clock,
                        u32::MAX,
                        open(
                            CreateStage::AgentStartup,
                            None,
                            CreateOutcome::OwnerAction(block),
                            child
                        ),
                    ),
                    CreateDecision::Park(block),
                );
            }
        }
    }
}

#[test]
fn committed_success_and_sealed_or_closed_state_outrank_forward_work() {
    let clock = CreateClock {
        store_ms: 1_296_000_000,
        high_water_ms: 1_296_000_000,
    };
    for (phase, expected) in [
        (
            Phase::Closed,
            CreateDecision::KeepWaiting(CreateWait::Replay),
        ),
        (
            Phase::Settling(CreateFailure::Permanent("sealed-refusal")),
            CreateDecision::FailTerminal(CreateFailure::Permanent("sealed-refusal")),
        ),
        (
            Phase::Settling(CreateFailure::TimedOut(CreateStage::ParentReadiness)),
            CreateDecision::FailTerminal(CreateFailure::TimedOut(CreateStage::ParentReadiness)),
        ),
    ] {
        assert_eq!(decide_agent_create(0, clock, u32::MAX, phase), expected);
    }
    for outcome in [
        CreateOutcome::Permanent("stale-refusal"),
        CreateOutcome::OwnerAction(CreateOwnerWait::Connection("stale-block")),
        CreateOutcome::Unavailable,
    ] {
        assert_eq!(
            decide_agent_create(
                0,
                clock,
                u32::MAX,
                open(
                    CreateStage::AgentStartup,
                    None,
                    outcome,
                    CreateChildReadback::VerifiedSuccess
                ),
            ),
            CreateDecision::KeepWaiting(CreateWait::PublishSuccess),
        );
    }
}

#[test]
fn machine_budgets_use_credited_progress_and_expire_at_equality() {
    use CreateChildReadback::NoUncreditedProgress;
    use CreateStage::{AgentStartup, ParentReadiness, Preparation};
    for (stage, checkpoint, store, high_water, expected) in [
        (
            Preparation,
            None,
            599_999,
            0,
            CreateDecision::KeepWaiting(CreateWait::Continue {
                deadline_ms: 600_000,
            }),
        ),
        (
            Preparation,
            None,
            600_000,
            0,
            CreateDecision::FailTerminal(CreateFailure::TimedOut(Preparation)),
        ),
        (
            ParentReadiness,
            Some(599_000),
            600_000,
            0,
            CreateDecision::KeepWaiting(CreateWait::Continue {
                deadline_ms: 1_199_000,
            }),
        ),
        (
            ParentReadiness,
            Some(599_000),
            1_198_999,
            0,
            CreateDecision::KeepWaiting(CreateWait::Continue {
                deadline_ms: 1_199_000,
            }),
        ),
        (
            ParentReadiness,
            Some(599_000),
            1_198_999,
            1_199_000,
            CreateDecision::FailTerminal(CreateFailure::TimedOut(ParentReadiness)),
        ),
        (
            AgentStartup,
            Some(599_000),
            778_999,
            0,
            CreateDecision::KeepWaiting(CreateWait::Continue {
                deadline_ms: 779_000,
            }),
        ),
        (
            AgentStartup,
            Some(599_000),
            779_000,
            0,
            CreateDecision::FailTerminal(CreateFailure::TimedOut(AgentStartup)),
        ),
        (
            AgentStartup,
            Some(-10),
            -2,
            -1,
            CreateDecision::KeepWaiting(CreateWait::Continue {
                deadline_ms: 180_000,
            }),
        ),
    ] {
        assert_eq!(
            decide_agent_create(
                0,
                CreateClock {
                    store_ms: store,
                    high_water_ms: high_water
                },
                u32::MAX,
                open(
                    stage,
                    checkpoint,
                    CreateOutcome::Pending,
                    NoUncreditedProgress
                ),
            ),
            expected,
            "{stage:?}, {checkpoint:?}, {store}, {high_water}",
        );
    }
}

#[test]
fn due_failure_requires_conclusive_readback_and_retains_permanent_reason() {
    for (time, outcome, reason) in [
        (
            180_000,
            CreateOutcome::Unavailable,
            CreateFailure::TimedOut(CreateStage::AgentStartup),
        ),
        (
            1,
            CreateOutcome::Permanent("policy-refused"),
            CreateFailure::Permanent("policy-refused"),
        ),
        (
            180_000,
            CreateOutcome::Permanent("policy-refused"),
            CreateFailure::Permanent("policy-refused"),
        ),
    ] {
        let clock = CreateClock {
            store_ms: time,
            high_water_ms: 0,
        };
        for (child, expected) in [
            (
                CreateChildReadback::Inconclusive,
                CreateDecision::KeepWaiting(CreateWait::ReconcileOnly),
            ),
            (
                CreateChildReadback::NoUncreditedProgress,
                CreateDecision::FailTerminal(reason),
            ),
        ] {
            assert_eq!(
                decide_agent_create(
                    0,
                    clock,
                    0,
                    open(CreateStage::AgentStartup, None, outcome, child)
                ),
                expected,
            );
        }
    }
}

#[test]
fn retries_use_attempts_only_for_unavailability_and_stop_at_the_deadline() {
    for (admitted, store, high_water, checkpoint, attempts, outcome, expected_at) in [
        (1_000, 0, 0, None, 0, CreateOutcome::Unavailable, 6_000),
        (0, 10, 0, None, 1, CreateOutcome::Unavailable, 5_010),
        (0, 10, 20, None, 2, CreateOutcome::Unavailable, 10_020),
        (0, 10, 0, Some(30), 3, CreateOutcome::Unavailable, 20_030),
        (0, 10, 0, None, 4, CreateOutcome::Unavailable, 40_010),
        (0, 10, 0, None, 5, CreateOutcome::Unavailable, 60_010),
        (0, 10, 0, None, u32::MAX, CreateOutcome::Unavailable, 60_010),
        (
            0,
            10,
            0,
            None,
            u32::MAX,
            CreateOutcome::QuotaRefusal(QuotaRetry::First),
            5_010,
        ),
        (
            0,
            10,
            0,
            None,
            0,
            CreateOutcome::QuotaRefusal(QuotaRetry::Second),
            10_010,
        ),
        (0, 599_999, 0, None, 1, CreateOutcome::Unavailable, 600_000),
        (
            0,
            599_990,
            0,
            None,
            1,
            CreateOutcome::QuotaRefusal(QuotaRetry::Second),
            600_000,
        ),
    ] {
        assert_eq!(
            decide_agent_create(
                admitted,
                CreateClock {
                    store_ms: store,
                    high_water_ms: high_water
                },
                attempts,
                open(
                    CreateStage::Preparation,
                    checkpoint,
                    outcome,
                    CreateChildReadback::Inconclusive
                ),
            ),
            CreateDecision::RetryAt(expected_at),
            "{attempts}, {outcome:?}, {store}, {high_water}",
        );
    }
}

#[test]
fn deadline_and_retry_cover_signed_clock_extremes() {
    let phase = open(
        CreateStage::Preparation,
        None,
        CreateOutcome::Unavailable,
        CreateChildReadback::NoUncreditedProgress,
    );
    assert_eq!(
        decide_agent_create(
            i64::MIN,
            CreateClock {
                store_ms: i64::MIN,
                high_water_ms: i64::MIN
            },
            0,
            phase
        ),
        CreateDecision::RetryAt(-9_223_372_036_854_770_808),
    );
    assert_eq!(
        decide_agent_create(
            i64::MAX - 2,
            CreateClock {
                store_ms: i64::MAX - 1,
                high_water_ms: i64::MIN
            },
            0,
            phase
        ),
        CreateDecision::RetryAt(i64::MAX),
    );
    assert_eq!(
        decide_agent_create(
            i64::MAX,
            CreateClock {
                store_ms: i64::MIN,
                high_water_ms: i64::MIN
            },
            0,
            phase
        ),
        CreateDecision::FailTerminal(CreateFailure::TimedOut(CreateStage::Preparation)),
    );
}
