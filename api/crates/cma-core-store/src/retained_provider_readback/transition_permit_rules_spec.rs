verus! {

pub open spec fn permit_route_is(
    route: RetainedPermitRoute, status: SandboxStatus, source: PermitRuntime, suspends: bool,
    effect: Seq<char>, field: Seq<char>, generation: PermitGeneration,
) -> bool {
    &&& route.status == status
    &&& route.source == source
    &&& (route.action is Suspend) == suspends
    &&& route.effect@ == effect
    &&& route.field@ == field
    &&& route.generation == generation
}

pub open spec fn retained_permit_route_rule(
    purpose: PermitPurpose, kind: MajorOpKind, phase: OpExecPhase, newest_generation: bool,
    route: Option<RetainedPermitRoute>,
) -> bool {
    let forward = "op_runtime_transition_permit"@;
    if purpose is Forward && kind is PauseSandbox {
        route is Some && permit_route_is(route->0, SandboxStatus::Pausing, PermitRuntime::Current,
            true, "pause.suspend"@, forward, PermitGeneration::Source)
    } else if purpose is Forward && kind is ReviveSandbox {
        route is Some && permit_route_is(route->0, SandboxStatus::Reviving, PermitRuntime::Suspended,
            false, "revive.resume"@, forward, PermitGeneration::Source)
    } else if purpose is ReviveRollback && kind is ReviveSandbox
        && phase is FencingRollback && newest_generation {
        route is Some && permit_route_is(route->0, SandboxStatus::Reviving, PermitRuntime::Suspended,
            true, "revive.rollback_suspend"@, "op_revive_rollback_suspend_permit"@,
            PermitGeneration::Operation)
    } else {
        route is None
    }
}

pub open spec fn retained_permit_request_rule(
    sandbox_operation: bool, same_sandbox: bool, purpose: PermitPurpose, proposes: bool,
    phase: OpExecPhase, allowed: bool,
) -> bool {
    allowed == (sandbox_operation && same_sandbox
        && !(purpose is Forward && proposes && phase is FencingRollback))
}

pub open spec fn dispatch_open_rule(phase: OpExecPhase, open: bool) -> bool {
    open == (phase is Executing)
}

pub open spec fn stored_permit_use_rule(
    purpose: PermitPurpose, stored: bool, proposed_is_stored: Option<bool>, choice: StoredPermitUse,
) -> bool {
    &&& (choice is Reserve) == (!stored && proposed_is_stored is Some)
    &&& (choice is Replace) == (stored && purpose is ReviveRollback
        && proposed_is_stored == Some(false))
}

} // verus!
