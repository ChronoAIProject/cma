use cma_operation_runner::agent_create_end::*;

verus! {

pub fn check_create_parks_for_owner<C, R, E>(
    clock: CreateClock,
    attempts: u32,
    admitted_ms: i64,
    checkpoint_ms: Option<i64>,
    stage: CreateStage,
    block: CreateOwnerWait<C, R>,
    child: CreateChildReadback,
)
    requires !(child is VerifiedSuccess),
{
    let ghost expected_block = block;
    let result = decide_agent_create(admitted_ms, clock, attempts, CreatePhase::<C, R, E>::Open {
        stage, checkpoint_ms, child, outcome: CreateOutcome::OwnerAction(block),
    });
    assert(result == CreateDecision::Park(expected_block)); // checks agent_create_end_result with check_create_parks_for_owner in agent_create_end::owner_waits_park_without_expiry
}

pub fn check_create_conclusive_failure<E>(reason: E, child: CreateChildReadback)
    requires !(child is VerifiedSuccess),
{
    let ghost expected_reason = reason;
    let result = decide_agent_create(0, CreateClock { store_ms: 0, high_water_ms: 0 }, 0,
        CreatePhase::<(), (), E>::Open {
            stage: CreateStage::Preparation,
            checkpoint_ms: None,
            outcome: CreateOutcome::Permanent(reason),
            child,
        });
    assert(result == if child is NoUncreditedProgress {
        CreateDecision::FailTerminal(CreateFailure::Permanent(expected_reason))
    } else {
        CreateDecision::KeepWaiting(CreateWait::ReconcileOnly)
    });
}

pub fn check_create_outcomes() {
    let old = CreateClock { store_ms: 1_296_000_000, high_water_ms: 1_295_000_000 };
    let closed = decide_agent_create(0, old, u32::MAX, CreatePhase::<u8, u8, u8>::Closed);
    assert(closed == CreateDecision::KeepWaiting(CreateWait::Replay));

    let seal = CreateFailure::TimedOut(CreateStage::Preparation);
    let sealed = decide_agent_create(0, old, u32::MAX, CreatePhase::<u8, u8, u8>::Settling(seal));
    assert(sealed == CreateDecision::FailTerminal(seal));

    let repository = decide_agent_create(0, old, u32::MAX, CreatePhase::<u8, u8, u8>::Open {
        stage: CreateStage::ParentReadiness, checkpoint_ms: None,
        child: CreateChildReadback::Inconclusive,
        outcome: CreateOutcome::OwnerAction(CreateOwnerWait::RepositoryAccess(42)),
    });
    assert(repository == CreateDecision::Park(CreateOwnerWait::RepositoryAccess(42)));

    let success = decide_agent_create(0, old, u32::MAX, CreatePhase::<u8, u8, u8>::Open {
        stage: CreateStage::AgentStartup, checkpoint_ms: None,
        child: CreateChildReadback::VerifiedSuccess, outcome: CreateOutcome::Permanent(7),
    });
    assert(success == CreateDecision::KeepWaiting(CreateWait::PublishSuccess));

    let progressed = decide_agent_create(0, CreateClock { store_ms: 600_000, high_water_ms: 0 }, 0,
        CreatePhase::<(), (), ()>::Open {
            stage: CreateStage::ParentReadiness, checkpoint_ms: Some(599_000),
            child: CreateChildReadback::NoUncreditedProgress, outcome: CreateOutcome::Pending,
        });
    assert(progressed == CreateDecision::KeepWaiting(CreateWait::Continue { deadline_ms: 1_199_000 }));

    let expired = decide_agent_create(0, CreateClock { store_ms: 179_999, high_water_ms: 180_000 }, 0,
        CreatePhase::<(), (), ()>::Open {
            stage: CreateStage::AgentStartup, checkpoint_ms: None,
            child: CreateChildReadback::Inconclusive, outcome: CreateOutcome::Unavailable,
        });
    assert(expired == CreateDecision::KeepWaiting(CreateWait::ReconcileOnly));

    let timeout = decide_agent_create(0, CreateClock { store_ms: 179_999, high_water_ms: 180_000 }, 0,
        CreatePhase::<(), (), ()>::Open {
            stage: CreateStage::AgentStartup, checkpoint_ms: None,
            child: CreateChildReadback::NoUncreditedProgress, outcome: CreateOutcome::Unavailable,
        });
    assert(timeout == CreateDecision::FailTerminal(CreateFailure::TimedOut(CreateStage::AgentStartup)));

    let quota = decide_agent_create(0, CreateClock { store_ms: 1, high_water_ms: 0 }, u32::MAX,
        CreatePhase::<(), (), ()>::Open {
            stage: CreateStage::Preparation, checkpoint_ms: None,
            child: CreateChildReadback::NoUncreditedProgress,
            outcome: CreateOutcome::QuotaRefusal(QuotaRetry::Second),
        });
    assert(quota == CreateDecision::RetryAt(10_001));
}

pub fn check_create_retry_bounds(admitted_ms: i64, clock: CreateClock, attempts: u32) {
    let result = decide_agent_create(admitted_ms, clock, attempts, CreatePhase::<(), (), ()>::Open {
        stage: CreateStage::Preparation, checkpoint_ms: None,
        child: CreateChildReadback::Inconclusive, outcome: CreateOutcome::Unavailable,
    });
    if let CreateDecision::RetryAt(retry_ms) = result {
        assert(admitted_ms < retry_ms && clock.store_ms < retry_ms && clock.high_water_ms < retry_ms);
        assert(retry_ms as int <= admitted_ms as int + 600_000);
    } else {
        assert(result == CreateDecision::KeepWaiting(CreateWait::ReconcileOnly));
    }
}

pub fn check_create_signed_extremes() {
    let high = decide_agent_create(i64::MAX - 2,
        CreateClock { store_ms: i64::MAX - 1, high_water_ms: i64::MIN }, 0,
        CreatePhase::<(), (), ()>::Open {
            stage: CreateStage::Preparation, checkpoint_ms: None,
            child: CreateChildReadback::NoUncreditedProgress, outcome: CreateOutcome::Unavailable,
        });
    assert(high == CreateDecision::RetryAt(i64::MAX));

    let low = decide_agent_create(i64::MIN,
        CreateClock { store_ms: i64::MIN, high_water_ms: i64::MIN }, 0,
        CreatePhase::<(), (), ()>::Open {
            stage: CreateStage::Preparation, checkpoint_ms: None,
            child: CreateChildReadback::NoUncreditedProgress, outcome: CreateOutcome::Unavailable,
        });
    let expected_low: i64 = -9_223_372_036_854_770_808;
    assert(low == CreateDecision::RetryAt(expected_low));
}

}
