use super::rules::retained_comparison_single_answer;

verus! {

pub open spec fn permit_route_is(
    route: RetainedPermitRoute, status: SandboxStatus, source: PermitRuntime, action: PermitAction,
    effect: Seq<char>, field: Seq<char>, generation: PermitGeneration,
) -> bool {
    &&& route.status == status
    &&& route.source == source
    &&& route.action == action
    &&& route.effect@ == effect
    &&& route.field@ == field
    &&& route.generation == generation
}

pub open spec fn retained_permit_route_rule(
    purpose: PermitPurpose, kind: MajorOpKind, phase: OpExecPhase, generation: u64, high_water: u64,
    route: Option<RetainedPermitRoute>,
) -> bool {
    let forward = "op_runtime_transition_permit"@;
    if purpose is Forward && kind is PauseSandbox {
        route is Some && permit_route_is(route->0, SandboxStatus::Pausing, PermitRuntime::Current,
            PermitAction::Suspend, "pause.suspend"@, forward, PermitGeneration::Source)
    } else if purpose is Forward && kind is ReviveSandbox {
        route is Some && permit_route_is(route->0, SandboxStatus::Reviving, PermitRuntime::Suspended,
            PermitAction::Resume, "revive.resume"@, forward, PermitGeneration::Source)
    } else if purpose is ReviveRollback && kind is ReviveSandbox
        && phase is FencingRollback && generation == high_water {
        route is Some && permit_route_is(route->0, SandboxStatus::Reviving, PermitRuntime::Suspended,
            PermitAction::Suspend, "revive.rollback_suspend"@, "op_revive_rollback_suspend_permit"@,
            PermitGeneration::Operation)
    } else {
        route is None
    }
}

pub open spec fn retained_permit_request_rule<T>(
    resource: &OperationResource, claimed: &str, observed: &str, purpose: PermitPurpose, proposed: Option<&T>,
    phase: OpExecPhase, allowed: bool,
) -> bool {
    allowed == retained_permit_request_admitted(resource, claimed, observed, purpose, proposed, phase)
}

pub open spec fn retained_permit_request_admitted<T>(
    resource: &OperationResource, claimed: &str, observed: &str, purpose: PermitPurpose,
    proposed: Option<&T>, phase: OpExecPhase,
) -> bool {
    resource is Sandbox && claimed@ == observed@
        && !(purpose is Forward && proposed is Some && phase is FencingRollback)
}

pub open spec fn qualified_permit_route_rule<T>(
    resource: &OperationResource, claimed: &str, observed: &str, purpose: PermitPurpose,
    proposed: Option<&T>, kind: MajorOpKind, phase: OpExecPhase, generations: (u64, u64),
    route: Option<RetainedPermitRoute>,
) -> bool {
    let admitted = retained_permit_request_admitted(resource, claimed, observed, purpose, proposed, phase);
    if admitted {
        retained_permit_route_rule(purpose, kind, phase, generations.0, generations.1, route)
    } else {
        route is None
    }
}

pub open spec fn dispatch_open_rule(phase: OpExecPhase, open: bool) -> bool {
    open == (phase is Executing)
}

#[verifier::prophetic]
pub open spec fn stored_permit_use_rule<T, F: FnOnce(T, T) -> bool>(
    purpose: PermitPurpose, stored: Option<T>, proposed: Option<T>, same: F, choice: StoredPermitUse,
) -> bool {
    let replacing = purpose is ReviveRollback && stored is Some && proposed is Some;
    &&& (choice is Reserve) == (stored is None && proposed is Some)
    &&& (choice is Replace) ==> replacing && same.ensures((stored->0, proposed->0), false)
    &&& (choice is Replay) ==> proposed is None || (purpose is Forward && stored is Some)
        || (replacing && same.ensures((stored->0, proposed->0), true))
}

} // verus!
