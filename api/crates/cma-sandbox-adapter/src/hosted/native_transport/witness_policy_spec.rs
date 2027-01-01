verus! {

pub open spec fn witness_route_rule(post: bool, path: &str, route: Option<WitnessRoute>) -> bool {
    route == if post && path@ == "/runtime/workspaces/initialize"@ {
        Some(WitnessRoute::Workspace)
    } else if post && path@ == "/runtime/agents/open-complete"@ {
        Some(WitnessRoute::Agent)
    } else {
        None
    }
}

pub open spec fn witness_scope_rule(
    route: WitnessRoute,
    workspace: Option<&str>,
    agent: Option<&str>,
    id: Option<&str>,
) -> bool {
    match route {
        WitnessRoute::Workspace => id == workspace,
        WitnessRoute::Agent => id == agent,
    }
}

pub open spec fn relay_cause_step_rule(
    previous: Option<RelayFailure>,
    hyper: Option<(bool, bool, bool, bool)>,
    io: RelayIoCause,
    next: RelayTrace,
) -> bool {
    if hyper is Some && (hyper->Some_0.0 || hyper->Some_0.1 || hyper->Some_0.2) {
        next == RelayTrace::Finish(None)
    } else if io == RelayIoCause::Reset {
        next == RelayTrace::Finish(Some(RelayFailure::ConnectionReset))
    } else if io == RelayIoCause::Eof {
        next == RelayTrace::Scan(Some(RelayFailure::UnexpectedEof))
    } else {
        next == RelayTrace::Scan(if previous is None && (io == RelayIoCause::BrokenPipe
            || io == RelayIoCause::Aborted || (hyper is Some && hyper->Some_0.3)) {
            Some(RelayFailure::IncompleteResponse)
        } else {
            previous
        })
    }
}

}
