verus! {

pub open spec fn borrow_readback_claim_rule(
    agent: &String, command: &String, holder: &String, fence: u64, result: ReadbackClaim<'_>,
) -> bool {
    readback_claim_identity(result) == (agent@, command@, holder@, fence)
}

pub open spec fn readback_claim_identity(claim: ReadbackClaim<'_>) -> (Seq<char>, Seq<char>, Seq<char>, u64) {
    (claim.agent@, claim.command@, claim.holder@, claim.fence)
}

pub open spec fn readback_claim_rule(expected: Option<ReadbackClaim<'_>>, observed: Option<ReadbackClaim<'_>>, result: bool) -> bool {
    result <==> (expected is None && observed is None)
        || (expected is Some && observed is Some
            && readback_claim_identity(expected->Some_0) == readback_claim_identity(observed->Some_0))
}

pub open spec fn queue_lease_covers_deadline(window: Option<QueueLeaseWindow<'_>>) -> bool {
    match window {
        Some(window) => window.expiry@ == window.deadline@ || match (window.expiry_second, window.deadline_second) {
            (Some(expiry), Some(deadline)) => deadline < expiry,
            _ => false,
        },
        None => false,
    }
}

pub open spec fn command_readback_route_rule(
    current: bool, interrupt_target: bool, window: Option<QueueLeaseWindow>, result: CommandReadbackRoute,
) -> bool {
    let covers_queue = queue_lease_covers_deadline(window);
    &&& result is Reauthorize ==> !current
    &&& result is ReuseInterruptClaim ==> current && interrupt_target
    &&& result is ReuseInterruptClaim ==> covers_queue
    &&& result is ReadDurableClaim ==> current && (!interrupt_target || !covers_queue)
}

pub open spec fn command_claim_route_rule<A>(
    current: Option<A>, interrupt_target: bool, window: Option<QueueLeaseWindow<'_>>,
    result: CommandClaimRoute<A>,
) -> bool {
    let covers_queue = queue_lease_covers_deadline(window);
    match result {
        CommandClaimRoute::Reauthorize => current is None,
        CommandClaimRoute::ReadDurableClaim(authority) => current == Some(authority) && (!interrupt_target || !covers_queue),
        CommandClaimRoute::ReuseInterruptClaim(authority) => current == Some(authority) && interrupt_target && covers_queue,
    }
}

pub open spec fn cached_lineage_route_rule(
    observed: CachedLineage, interrupt: bool, ordinary_append: bool, startup: bool,
    agent_ready: bool, sandbox_active: bool, result: CachedLineageRoute,
) -> bool {
    let usable = observed is Eligible && (interrupt || ordinary_append && !startup && agent_ready && sandbox_active);
    &&& (result is WaitForTurn) == (observed is WaitingForTurn)
    &&& result is UseCachedLineage ==> observed is Eligible && (interrupt || ordinary_append && agent_ready && sandbox_active)
    &&& result is UseCachedLineage ==> interrupt || !startup
    &&& result is InspectCurrentLineage ==> !(observed is WaitingForTurn) && !usable
}

pub open spec fn interrupt_expiry_rule(interrupt: bool, deadline: Option<u64>, observed: Option<u64>, result: bool) -> bool {
    let closed = match (deadline, observed) {
        (Some(deadline), Some(observed)) => deadline <= observed,
        _ => false,
    };
    &&& result ==> interrupt
    &&& result ==> closed
    &&& interrupt && closed ==> result
}

pub open spec fn authorized_command_route_rule<R, E, G>(
    authorization: AuthorizedCommand<R, E>,
    continuation: bool,
    guard: Option<G>,
    result: AuthorizedCommandRoute<R, E, G>,
) -> bool {
    match result {
        AuthorizedCommandRoute::ReturnRevival(original) => {
            authorization == AuthorizedCommand::Revive(original)
        },
        AuthorizedCommandRoute::Execute(original) => {
            authorization == AuthorizedCommand::Execute(original) && !continuation
        },
        AuthorizedCommandRoute::AttachSourceGuard(original, source) => {
            authorization == AuthorizedCommand::Execute(original) && continuation && guard == Some(source)
        },
        AuthorizedCommandRoute::RefuseMissingGuard => {
            authorization is Execute && continuation && guard is None
        },
    }
}

pub open spec fn queued_authority_readiness_rule<R, E, F>(
    observed: Result<AuthorizedCommand<R, E>, F>,
    result: Result<(QueuedAuthorityReadiness, AuthorizedCommand<R, E>), F>,
) -> bool {
    match result {
        Ok((readiness, proof)) => observed == Ok(proof) && (
            readiness is Ready <==> proof is Execute
        ),
        Err(refusal) => observed == Err(refusal),
    }
}

pub open spec fn requested_execution_authority_rule<R, E, C>(
    observed: Result<AuthorizedCommand<R, E>, Option<C>>,
    result: Result<E, Option<C>>,
) -> bool {
    match result {
        Ok(proof) => observed == Ok(AuthorizedCommand::Execute(proof)),
        Err(Some(code)) => observed == Err(Some(code)),
        Err(None) => observed == Err(None) || (observed is Ok && observed->Ok_0 is Revive),
    }
}

pub open spec fn command_dispatch_result_rule<E>(
    observed: CommandDispatchObservation<E>,
    result: CommandDispatchAction<E>,
) -> bool {
    &&& (result is Finished) == (observed is Completed)
    &&& (result is QueueTimeout || result is InspectCurrentTarget) == (observed is Conflict)
    &&& result is QueueTimeout ==> observed == CommandDispatchObservation::Conflict { expired: true }
    &&& result is InspectCurrentTarget ==> observed == CommandDispatchObservation::Conflict { expired: false }
    &&& match result {
        CommandDispatchAction::Classify(error) => observed == CommandDispatchObservation::OtherFailure(error),
        _ => true,
    }
}

pub open spec fn conflict_target_outcome_rule<C>(
    observed: Result<(), Option<C>>,
    result: ConflictTargetOutcome<C>,
) -> bool {
    &&& (result is Reject) == (observed is Err && observed->Err_0 is Some)
    &&& match result {
        ConflictTargetOutcome::Reject(code) => observed == Err(Some(code)),
        _ => true,
    }
}

pub open spec fn current_command_target_rule<A, S>(
    agent: Option<&A>,
    sandbox: &S,
    result: Option<(&A, &S)>,
) -> bool {
    match result {
        Some((target, parent)) => agent == Some(target) && sandbox == parent,
        None => agent is None,
    }
}

pub open spec fn trigger_claim_readiness_rule<C>(
    observed: Result<(), Option<C>>,
    result: TriggerClaimReadiness<C>,
) -> bool {
    match result {
        TriggerClaimReadiness::Ready => observed is Ok,
        TriggerClaimReadiness::Retry => observed == Err(None),
        TriggerClaimReadiness::Reject(code) => observed == Err(Some(code)),
    }
}
} // verus!
