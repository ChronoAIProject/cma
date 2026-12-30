verus! {

pub open spec fn earlier(left: int, right: int) -> int {
    if left <= right { left } else { right }
}

pub open spec fn later(left: int, right: int) -> int {
    if left >= right { left } else { right }
}

pub open spec fn retry_delay_ms<Agent, Refusal>(
    outcome: AgentCreateOutcome<Agent, Refusal>, attempts: u32,
) -> Option<int> {
    match outcome {
        AgentCreateOutcome::FirstQuotaRetry => Some(5_000int),
        AgentCreateOutcome::SecondQuotaRetry => Some(10_000int),
        AgentCreateOutcome::Unavailable => {
            let delays = seq![5_000int, 10_000int, 20_000int, 40_000int, 60_000int];
            Some(delays[earlier(delays.len() - 1, later(0, attempts as int - 1))])
        },
        _ => None,
    }
}

pub open spec fn agent_create_end_result<Agent, Refusal>(
    admitted_at_ms: i64, now_ms: i64, attempts: u32,
    outcome: AgentCreateOutcome<Agent, Refusal>, phase: AgentCreatePhase<Refusal>,
    result: AgentCreateEnd<Agent, Refusal>,
) -> bool {
    match phase {
        AgentCreatePhase::Closed => result == AgentCreateEnd::KeepWaiting(AgentCreateWait::Replay),
        AgentCreatePhase::Settling(reason) => result == AgentCreateEnd::FailTerminal(reason),
        AgentCreatePhase::Open { stage, progress_at_ms, readback } => {
            let anchor = later(admitted_at_ms as int, progress_at_ms as int);
            let now = later(anchor, now_ms as int);
            let budget = if stage is AgentReadiness { 180_000int } else { 600_000int };
            let deadline = earlier(anchor + budget, i64::MAX as int);
            let machine = !(outcome is VerifiedSuccess || outcome is OwnerAction);
            let due = machine && (now >= deadline || outcome is PermanentRefusal);
            let delay = retry_delay_ms(outcome, attempts);

            &&& (outcome matches AgentCreateOutcome::VerifiedSuccess(agent) ==>
                result == AgentCreateEnd::KeepWaiting(AgentCreateWait::PublishSuccess(agent)))
            &&& (outcome matches AgentCreateOutcome::OwnerAction(action) ==>
                result == AgentCreateEnd::KeepWaiting(AgentCreateWait::Parked(action)))
            &&& (due && readback is Inconclusive ==>
                result == AgentCreateEnd::KeepWaiting(AgentCreateWait::ReconcileOnly))
            &&& (due && readback is CurrentAndIncomplete &&
                    outcome matches AgentCreateOutcome::PermanentRefusal(refusal) ==>
                result == AgentCreateEnd::FailTerminal(AgentCreateFailure::Refused(refusal)))
            &&& (due && readback is CurrentAndIncomplete && !(outcome is PermanentRefusal) ==>
                result == AgentCreateEnd::FailTerminal(AgentCreateFailure::Stalled(stage)))
            &&& (machine && !due && delay matches Some(delay_ms) ==>
                result == AgentCreateEnd::RetryAt(earlier(deadline, now + delay_ms) as i64))
            &&& (machine && !due && delay is None ==>
                result == AgentCreateEnd::KeepWaiting(AgentCreateWait::ContinueUntil(deadline as i64)))
        },
    }
}

}
