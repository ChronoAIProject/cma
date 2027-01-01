verus! {

/// The late check or read has at most one result, with its value or its error.
#[verifier::prophetic]
pub open spec fn one_late<T, F: FnOnce() -> T>(late: F) -> bool {
    forall|one: T, other: T| #[trigger] late.ensures((), one) && #[trigger] late.ensures((), other) ==> one == other
}

/// The check of this one value has at most one result, with its answer or its error.
#[verifier::prophetic]
pub open spec fn one_result_of<A, T, F: FnOnce(A) -> T>(check: F, value: A) -> bool {
    forall|one: T, other: T| #[trigger] check.ensures((value,), one) && #[trigger] check.ensures((value,), other) ==> one == other
}

/// The comparison of these two values has at most one answer.
#[verifier::prophetic]
pub open spec fn one_comparison<A, F: FnOnce(A, A) -> bool>(same: F, left: A, right: A) -> bool {
    !(same.ensures((left, right), true) && same.ensures((left, right), false))
}

/// The late read of a text has at most one result, with its characters or its error.
#[verifier::prophetic]
pub open spec fn one_text<E, F: FnOnce() -> Result<String, E>>(read: F) -> bool {
    forall|one: Result<String, E>, other: Result<String, E>| #[trigger] read.ensures((), one) && #[trigger] read.ensures((), other)
        ==> match (one, other) { (Ok(a), Ok(b)) => a@ == b@, (Err(a), Err(b)) => a == b, _ => false }
}

#[verifier::prophetic]
pub open spec fn target_admitted_rule<F: FnOnce(&str) -> bool>(
    target: &AdmittedTarget<'_>, operation: &UpdateOperation<'_>, rollback_image: Option<&str>,
    immutable: F, admitted: bool,
) -> bool {
    let named = target.generation == operation.generation
        && target.operation_id@ == operation.operation_id@
        && target.origin_fence == operation.origin_fence
        && rollback_image is Some && rollback_image->0@ == target.original_image@;
    if admitted {
        named && immutable.ensures((target.target_image,), true)
    } else {
        !named || immutable.ensures((target.target_image,), false)
    }
}

#[verifier::prophetic]
pub open spec fn source_generation_rule<V: FnOnce() -> bool, K: FnOnce() -> bool>(
    recovery: Option<OpenRecovery<'_>>, operation_id: &str, original: Option<u64>,
    valid: V, keeps_original: K, generation: Option<u64>,
) -> bool {
    match recovery {
        None => generation == original,
        Some(recovery) => match generation {
            Some(generation) => generation == recovery.source_generation
                && recovery.operation_id@ == operation_id@
                && valid.ensures((), true) && keeps_original.ensures((), true),
            None => recovery.operation_id@ != operation_id@
                || valid.ensures((), false) || keeps_original.ensures((), false),
        },
    }
}

pub open spec fn target_finality_named<L>(
    finality: &TargetFinality<'_, L>, target: &AdmittedTarget<'_>, source_generation: u64,
) -> bool {
    &&& finality.operation_id@ == target.operation_id@
    &&& finality.origin_fence == target.origin_fence
    &&& finality.runtime_id@ == target.original_runtime@
    &&& finality.target_generation == target.generation
    &&& finality.suspended_generation == source_generation
        || finality.suspended_generation == target.generation && finality.closed_launch is Some
}

#[verifier::prophetic]
pub open spec fn target_finality_rule<L, E, R: FnOnce() -> Result<Option<L>, E>, F: FnOnce(&L, &L) -> bool>(
    finality: &TargetFinality<'_, L>, target: &AdmittedTarget<'_>, source_generation: u64,
    recorded: R, same: F, admitted: Result<bool, E>,
) -> bool {
    if !target_finality_named(finality, target, source_generation) {
        admitted == Ok::<bool, E>(false)
    } else {
        exists|row: Result<Option<L>, E>| #[trigger] recorded.ensures((), row) && match (row, admitted) {
            (Err(error), Err(refused)) => refused == error,
            (Ok(None), Ok(admitted)) => admitted == (finality.closed_launch is None),
            (Ok(Some(launch)), Ok(admitted)) => match finality.closed_launch {
                Some(closed) => same.ensures((&launch, closed), admitted),
                None => !admitted,
            },
            _ => false,
        }
    }
}

pub open spec fn same_launch_rule(recorded: &ProviderPermit<'_>, closed: &ProviderPermit<'_>, same: bool) -> bool {
    same <==> recorded.operation_id@ == closed.operation_id@ && recorded.action == closed.action
        && recorded.runtime_id@ == closed.runtime_id@ && recorded.generation == closed.generation
        && recorded.controller_uid@ == closed.controller_uid@ && recorded.resource_version@ == closed.resource_version@
}

pub open spec fn same_end_fields<L>(stored: &TargetFinality<'_, L>, proposed: &TargetFinality<'_, L>) -> bool {
    &&& stored.operation_id@ == proposed.operation_id@
    &&& stored.origin_fence == proposed.origin_fence
    &&& stored.runtime_id@ == proposed.runtime_id@
    &&& stored.target_generation == proposed.target_generation
    &&& stored.suspended_generation == proposed.suspended_generation
}

#[verifier::prophetic]
pub open spec fn same_target_end_rule<L, F: FnOnce(&L, &L) -> bool>(
    stored: &TargetFinality<'_, L>, proposed: &TargetFinality<'_, L>, launch: F, same: bool,
) -> bool {
    if !same_end_fields(stored, proposed) {
        !same
    } else {
        match (stored.closed_launch, proposed.closed_launch) {
            (Some(left), Some(right)) => launch.ensures((left, right), same),
            (None, None) => same,
            _ => !same,
        }
    }
}

#[verifier::prophetic]
pub open spec fn rollback_leg_rule<E, F: FnOnce() -> Result<bool, E>>(
    leg: RollbackLeg, target_generation: u64, finality: F, admitted: Result<bool, E>,
) -> bool {
    if leg.generation == target_generation + 1 && leg.deadline_at_ms > 0 {
        finality.ensures((), admitted)
    } else {
        admitted == Ok::<bool, E>(false)
    }
}

#[verifier::prophetic]
pub open spec fn permit_generation_rule<E, F: FnOnce() -> Result<u64, E>>(
    effect: ImageUpdateEffect, target_generation: u64, rollback: Option<RollbackGenerations>,
    source: F, generation: Result<Option<u64>, E>,
) -> bool {
    match effect {
        ImageUpdateEffect::SuspendTarget => generation == Ok::<Option<u64>, E>(Some(target_generation)),
        ImageUpdateEffect::StartAnchor => generation == Ok::<Option<u64>, E>(match rollback {
            Some(rollback) => Some(rollback.suspended), None => None,
        }),
        ImageUpdateEffect::SuspendAnchor => generation == Ok::<Option<u64>, E>(match rollback {
            Some(rollback) => Some(rollback.leg), None => None,
        }),
        _ => match generation {
            Ok(generation) => generation is Some && source.ensures((), Ok(generation->0)),
            Err(error) => source.ensures((), Err(error)),
        },
    }
}

pub open spec fn predecessor_named(
    source: &PolicyPredecessor<'_>, expected: &ExpectedPredecessor<'_>, target: &AdmittedTarget<'_>, home: Seq<char>,
) -> bool {
    &&& source.uid@ == expected.uid@
    &&& source.resource_version@ == expected.resource_version@
    &&& source.generation == expected.generation
    &&& source.home_identity@ == home
    &&& source.image@ == if expected.generation == target.generation { target.target_image@ } else { target.original_image@ }
}

#[verifier::prophetic]
pub open spec fn permit_predecessor_rule<E, F: FnOnce() -> Result<String, E>>(
    action: PermitAction, predecessor: Option<&PolicyPredecessor<'_>>, expected: &ExpectedPredecessor<'_>,
    target: &AdmittedTarget<'_>, home: F, matches: Result<bool, E>,
) -> bool {
    match predecessor {
        None => matches == Ok::<bool, E>(action is Suspend),
        Some(source) => if action is Suspend {
            matches == Ok::<bool, E>(false)
        } else {
            exists|identity: Result<String, E>| #[trigger] home.ensures((), identity) && match (identity, matches) {
                (Ok(identity), Ok(matches)) => matches == predecessor_named(source, expected, target, identity@),
                (Err(error), Err(refused)) => refused == error,
                _ => false,
            }
        },
    }
}

#[verifier::prophetic]
pub open spec fn permit_step_rule<P, F: FnOnce(&P, &P) -> bool>(
    stored: Option<&P>, refreshing: Option<&P>, proposed: Option<&P>, same: F, step: PermitStep<P>,
) -> bool {
    match (stored, refreshing) {
        (Some(stored), None) => match proposed {
            None => step is Replay,
            Some(proposed) => step is Replay && same.ensures((proposed, stored), true)
                || step is Supersede && same.ensures((proposed, stored), false),
        },
        (None, None) => match proposed {
            Some(proposed) => step matches PermitStep::Reserve(permit) && permit == proposed,
            None => step is Absent,
        },
        (Some(stored), Some(prior)) => {
            ||| step is Supersede && same.ensures((stored, prior), false)
            ||| step matches PermitStep::Refresh(permit) && proposed == Some(permit) && same.ensures((stored, prior), true)
            ||| step is Unproposed && proposed is None && same.ensures((stored, prior), true)
        },
        (None, Some(_)) => step is Supersede,
    }
}

pub open spec fn refresh_later_fields_rule<R, B, Q>(
    effect: ImageUpdateEffect, runtime: Option<R>, recovery: Option<RecoveryQuiet<B, Q>>,
    later: Option<[&'static str; 2]>,
) -> bool {
    let quiet = runtime is None && (recovery matches Some(recovery) && recovery.boot is None && recovery.quiescence is Some);
    let target = effect is SuspendTarget;
    let original = quiet && (effect is SuspendOriginal || effect is SuspendRollbackSource);
    &&& later is Some <==> target || original
    &&& target ==> later->0@[0]@ == "op_image_update_rollback"@ && later->0@[1]@ == "op_image_update_start_anchor"@
    &&& original ==> later->0@[0]@ == "op_image_update_start_target"@ && later->0@[1]@ == "op_image_update_start_anchor"@
}

pub open spec fn later_step_begun_rule<T>(fields: [Option<T>; 2], begun: bool) -> bool {
    begun == (fields@[0] is Some || fields@[1] is Some)
}

#[verifier::prophetic]
pub open spec fn refresh_step_rule<E, L: FnOnce() -> bool, V: FnOnce() -> Result<(), E>, U: FnOnce() -> bool>(
    later_step: L, validate: V, unchanged: U, step: Result<RefreshStep, E>,
) -> bool {
    match step {
        Ok(RefreshStep::Supersede) => later_step.ensures((), true),
        Ok(step) => later_step.ensures((), false) && unchanged.ensures((), step is Replay)
            && exists|valid: Result<(), E>| #[trigger] validate.ensures((), valid) && valid is Ok,
        Err(error) => later_step.ensures((), false) && validate.ensures((), Err(error)),
    }
}

pub open spec fn permit_usable_rule(commit: PhaseResult, usable: bool) -> bool {
    usable <==> commit is Committed
}

/// The end of the target has one judgement, and only for the next generation with a deadline.
#[verifier::prophetic]
pub open spec fn rollback_leg_answers<E, F: FnOnce() -> Result<bool, E>>(leg: RollbackLeg, target_generation: u64, finality: F) -> bool {
    leg.generation == target_generation + 1 && leg.deadline_at_ms > 0 ==> crate::rules::answers_one_result(finality)
}

/// The later step has one answer. Without one, the permit has one validation and one comparison.
#[verifier::prophetic]
pub open spec fn refresh_step_answers<E, F: FnOnce() -> bool, G: FnOnce() -> Result<(), E>, H: FnOnce() -> bool>(
    later_step: F, validate: G, unchanged: H,
) -> bool {
    &&& later_step.requires(()) && one_late(later_step)
    &&& later_step.ensures((), false) ==> validate.requires(()) && one_late(validate) && unchanged.requires(()) && one_late(unchanged)
}

} // verus!
