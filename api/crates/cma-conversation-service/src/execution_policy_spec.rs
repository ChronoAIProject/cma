verus! {

pub open spec fn credit_authority_route_rule<A, E>(read: Result<Option<A>, E>, result: CreditAuthority<A, E>) -> bool {
    match result {
        CreditAuthority::Execute(authority) => read == Ok(Some(authority)),
        CreditAuthority::Ordinary => read == Ok(None),
        CreditAuthority::Refuse(error) => read == Err(error),
    }
}

pub open spec fn command_readback_route_rule(
    current: bool, interrupt_target: bool, window: Option<QueueLeaseWindow>, result: CommandReadbackRoute,
) -> bool {
    let covers_queue = match window {
        Some(window) => window.expiry@ == window.deadline@ || match (window.expiry_second, window.deadline_second) {
            (Some(expiry), Some(deadline)) => deadline < expiry,
            _ => false,
        },
        None => false,
    };
    &&& result is Reauthorize ==> !current
    &&& result is ReuseInterruptClaim ==> current && interrupt_target
    &&& result is ReuseInterruptClaim ==> covers_queue
    &&& result is ReadDurableClaim ==> current && (!interrupt_target || !covers_queue)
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

pub open spec fn authorized_command_route_rule(
    revival: bool, continuation: bool, guard_available: bool, result: AuthorizedCommandRoute,
) -> bool {
    &&& result is ReturnRevival ==> revival
    &&& result is Execute ==> !revival && !continuation
    &&& result is AttachSourceGuard ==> !revival && continuation && guard_available
    &&& result is RefuseMissingGuard ==> !revival && continuation && !guard_available
}

} // verus!
