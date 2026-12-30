verus! {

pub open spec fn image_update_route_result(effect: ImageUpdateEffect, route: PermitRoute) -> bool {
    let is_launch = effect is StartTarget || effect is StartAnchor;
    let is_forward = effect is SuspendOriginal || effect is StartTarget;
    ((route.action is Resume) == is_launch)
        && ((route.phase is Executing) == is_forward)
        && ((route.deadline is Operation) == is_forward)
        && ((route.deadline is Rollback) == (effect is StartAnchor))
        && match effect {
            ImageUpdateEffect::SuspendOriginal =>
                route.key@ == "update.suspend_original"@
                    && route.field@ == "op_image_update_suspend_original"@,
            ImageUpdateEffect::SuspendRollbackSource =>
                route.key@ == "update.rollback_suspend_source"@
                    && route.field@ == "op_image_update_suspend_rollback_source"@,
            ImageUpdateEffect::StartTarget =>
                route.key@ == "update.start_target"@
                    && route.field@ == "op_image_update_start_target"@,
            ImageUpdateEffect::SuspendTarget =>
                route.key@ == "update.suspend_target"@
                    && route.field@ == "op_image_update_suspend_target"@,
            ImageUpdateEffect::StartAnchor =>
                route.key@ == "update.start_anchor"@
                    && route.field@ == "op_image_update_start_anchor"@,
            ImageUpdateEffect::SuspendAnchor =>
                route.key@ == "update.suspend_anchor"@
                    && route.field@ == "op_image_update_suspend_anchor"@,
        }
}

pub open spec fn image_update_rollback_read_result(
    route: PermitRoute, phase: OpExecPhase, allowed: bool,
) -> bool {
    allowed == (phase is FencingRollback && route.action is Resume)
}

pub open spec fn image_update_row_access_result(
    route: PermitRoute, kind: MajorOpKind, phase: OpExecPhase, for_rollback: bool, allowed: bool,
) -> bool {
    allowed == (kind is UpdateSandboxImage && (for_rollback || phase == route.phase))
}

pub open spec fn image_update_deadline_result(
    route: PermitRoute, operation: i64, rollback: Option<i64>, for_rollback: bool, result: Option<i64>,
) -> bool {
    &&& (for_rollback || route.deadline is None) ==> result is None
    &&& (!for_rollback && route.deadline is Operation) ==> result == Some(operation)
    &&& (!for_rollback && route.deadline is Rollback) ==> result == rollback
}

pub open spec fn image_update_refresh_fields_result(
    effect: ImageUpdateEffect, runtime_present: bool, recovery: Option<(bool, bool)>,
    result: Option<RefreshFields>,
) -> bool {
    let target = effect is SuspendTarget;
    let quiesced_before_boot = !runtime_present && recovery == Some((false, true));
    let predecessor = effect is SuspendOriginal || effect is SuspendRollbackSource;
    match result {
        None => !target && !(predecessor && quiesced_before_boot),
        Some(fields) => (target || (predecessor && quiesced_before_boot))
            && fields.second@ == "op_image_update_start_anchor"@
            && (target ==> fields.first@ == "op_image_update_rollback"@)
            && (!target ==> fields.first@ == "op_image_update_start_target"@),
    }
}

pub open spec fn image_update_refresh_open_result(
    fields: RefreshFields, first_present: bool, second_present: bool, result: Option<RefreshFields>,
) -> bool {
    result == if first_present || second_present { None } else { Some(fields) }
}

pub open spec fn image_update_replay_result(proposal_matches: Option<bool>, result: bool) -> bool {
    result == (proposal_matches is None || proposal_matches == Some(true))
}


pub open spec fn image_update_transition_result<T>(
    expected: TransitionIdentity, observed: TransitionIdentity, version: &str, predecessor: Option<&T>,
    result: Result<Option<&T>, ()>,
) -> bool {
    let exact = observed.operation@ == expected.operation@ && observed.action == expected.action
        && observed.runtime@ == expected.runtime@ && observed.generation == expected.generation
        && observed.uid@ == expected.uid@ && version@.len() > 0;
    let suspend = expected.action is Suspend && predecessor is None;
    let resume = expected.action is Resume && predecessor is Some;
    match result {
        Ok(retained) => exact && (suspend || resume) && retained == predecessor,
        Err(()) => !exact || !(suspend || resume),
    }
}

pub open spec fn image_update_predecessor_result(
    expected: PredecessorIdentity, observed: PredecessorIdentity, observed_image: &str,
    target_generation: u64, target_image: &str, original_image: &str, matches: bool,
) -> bool {
    matches == (observed.uid@ == expected.uid@ && observed.version@ == expected.version@
        && observed.generation == expected.generation && observed.home@ == expected.home@
        && (if expected.generation == target_generation {
            observed_image@ == target_image@
        } else {
            observed_image@ == original_image@
        }))
}


pub open spec fn image_update_generation_result(effect: ImageUpdateEffect, source: PermitGeneration) -> bool {
    &&& (source is Target) == (effect is SuspendTarget)
    &&& (source is StoppedTarget) == (effect is StartAnchor)
    &&& (source is Anchor) == (effect is SuspendAnchor)
}

pub open spec fn image_update_rollback_bounds_result(target: u64, reserved: u64, deadline: i64, result: bool) -> bool {
    result == (reserved as int == target as int + 1 && deadline > 0)
}


pub open spec fn image_update_target_finality_result(
    admitted: ImageTargetIdentity, finality: ImageTargetIdentity,
    suspended: u64, original: u64, closed_launch: bool, result: bool,
) -> bool {
    result == (finality.operation@ == admitted.operation@ && finality.origin_fence == admitted.origin_fence
        && finality.runtime@ == admitted.runtime@ && finality.target_generation == admitted.target_generation
        && (suspended == original || (closed_launch && suspended == admitted.target_generation)))
}


pub open spec fn image_update_target_read_result(
    expected: ImageTargetCustody, stored: ImageTargetCustody,
    original_image: &str, rollback_image: Option<&str>, result: bool,
) -> bool {
    result == (stored.operation@ == expected.operation@ && stored.origin_fence == expected.origin_fence
        && stored.generation == expected.generation
        && (rollback_image matches Some(image) && image@ == original_image@))
}


pub open spec fn image_update_successor_result(target: u64, result: Option<u64>) -> bool {
    match result {
        Some(next) => next as int == target as int + 1,
        None => target == u64::MAX,
    }
}

pub open spec fn image_update_anchor_deadline_result(now: i64, lease_deadline: i64, result: Option<i64>) -> bool {
    let leg = now as int + 60_000;
    let lease_cap = vstd::math::max(lease_deadline as int - 15_000, 1);
    let readable = now > 0 && lease_deadline > 0 && leg <= i64::MAX as int;
    match result {
        Some(deadline) => readable && deadline as int == vstd::math::min(leg, lease_cap),
        None => !readable,
    }
}


pub open spec fn image_update_closed_launch_result(
    stored: Option<ClosedLaunch>, closed: Option<ClosedLaunch>, result: bool,
) -> bool {
    let pair = (stored, closed);
    result == ((stored is None && closed is None) || (pair matches (Some(actual), Some(expected))
        && actual.identity.operation@ == expected.identity.operation@
        && actual.identity.action == expected.identity.action
        && actual.identity.runtime@ == expected.identity.runtime@
        && actual.identity.generation == expected.identity.generation
        && actual.identity.uid@ == expected.identity.uid@ && actual.version@ == expected.version@))
}


pub open spec fn image_update_finality_equality_result(stored: TargetFinality, expected: TargetFinality, result: bool) -> bool {
    result == (stored.target.operation@ == expected.target.operation@
        && stored.target.origin_fence == expected.target.origin_fence
        && stored.target.runtime@ == expected.target.runtime@
        && stored.target.target_generation == expected.target.target_generation
        && stored.suspended_generation == expected.suspended_generation
        && image_update_closed_launch_result(stored.launch, expected.launch, true))
}

pub open spec fn image_update_leg_equality_result(current: Option<RollbackLeg>, expected: RollbackLeg, result: bool) -> bool {
    result == (current matches Some(stored)
        && (stored.generation, stored.deadline) == (expected.generation, expected.deadline)
        && image_update_finality_equality_result(stored.finality, expected.finality, true))
}


pub open spec fn image_update_quiescence_filter_result(
    requested: &str, current: &str, kind: MajorOpKind, phase: OpExecPhase,
    origin: u64, current_origin: Option<u64>, write_fence: u64, result: Option<QuiescenceWrite>,
) -> bool {
    let belongs = requested@ == current@ && kind is UpdateSandboxImage
        && phase is Executing && current_origin == Some(origin);
    match result {
        None => !belongs,
        Some(write) => belongs && write.sandbox@ == current@ && write.write_fence == write_fence
            && write.phase == phase && write.status@ == "rotating"@
            && write.deadline_field@ == "$op_lease.deadline_at_ms"@,
    }
}

}
