verus! {

pub open spec fn create_max_ms(a: int, b: int) -> int {
    if a >= b { a } else { b }
}

pub open spec fn create_min_ms(a: int, b: int) -> int {
    if a <= b { a } else { b }
}

pub open spec fn create_deadline_ms(stage: CreateStage, progress_ms: int) -> int {
    let budget = if stage is AgentStartup { 180_000int } else { 600_000int };
    create_min_ms(progress_ms + budget, i64::MAX as int)
}

pub open spec fn create_retry_delay_ms<C, R, E>(outcome: CreateOutcome<C, R, E>, attempts: u32) -> int {
    match outcome {
        CreateOutcome::QuotaRefusal(QuotaRetry::First) => 5_000,
        CreateOutcome::QuotaRefusal(QuotaRetry::Second) => 10_000,
        CreateOutcome::Unavailable =>
            if attempts >= 5 { 60_000int }
            else if attempts == 4 { 40_000int }
            else if attempts == 3 { 20_000int }
            else if attempts == 2 { 10_000int }
            else { 5_000int },
        _ => 0,
    }
}

pub open spec fn agent_create_end_result<C, R, E>(
    admitted_ms: i64,
    clock: CreateClock,
    attempts: u32,
    phase: CreatePhase<C, R, E>,
    result: CreateDecision<C, R, E>,
) -> bool {
    match phase {
        CreatePhase::Closed => result == CreateDecision::KeepWaiting(CreateWait::Replay),
        CreatePhase::Settling(seal) => result == CreateDecision::FailTerminal(seal),
        CreatePhase::Open { stage, checkpoint_ms, outcome, child } => {
            let progress = create_max_ms(
                admitted_ms as int,
                match checkpoint_ms { Some(ms) => ms as int, None => admitted_ms as int },
            );
            let now = create_max_ms(progress, create_max_ms(
                clock.store_ms as int, clock.high_water_ms as int,
            ));
            let deadline = create_deadline_ms(stage, progress);
            let success = child is VerifiedSuccess;
            let machine = !success && !(outcome is OwnerAction);
            let due = outcome is Permanent || now >= deadline;
            let conclusive = child is NoUncreditedProgress;
            let delay = create_retry_delay_ms(outcome, attempts);

            &&& (result == CreateDecision::KeepWaiting(CreateWait::PublishSuccess) <==> success)
            &&& (result is Park <==> !success && outcome is OwnerAction)
            &&& (match outcome {
                CreateOutcome::OwnerAction(block) if !success =>
                    result == CreateDecision::Park(block),
                _ => true,
            })
            &&& (result == CreateDecision::KeepWaiting(CreateWait::ReconcileOnly)
                <==> machine && due && !conclusive)
            &&& (result is FailTerminal <==> machine && due && conclusive)
            &&& (result is FailTerminal ==> result == CreateDecision::FailTerminal(match outcome {
                CreateOutcome::Permanent(reason) => CreateFailure::Permanent(reason),
                _ => CreateFailure::TimedOut(stage),
            }))
            &&& (result is RetryAt <==> machine && !due && delay > 0)
            &&& (match result {
                CreateDecision::RetryAt(ms) => ms as int == create_min_ms(deadline, now + delay),
                _ => true,
            })
            &&& (match result {
                CreateDecision::KeepWaiting(CreateWait::Continue { deadline_ms }) =>
                    machine && !due && delay == 0 && deadline_ms as int == deadline,
                _ => !(machine && !due && delay == 0),
            })
        },
    }
}

}
