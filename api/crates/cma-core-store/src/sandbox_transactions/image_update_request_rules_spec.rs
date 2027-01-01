verus! {

/// The check of this image gave this answer.
#[verifier::prophetic]
pub open spec fn judged<F: Fn(&str) -> bool>(immutable: F, image: Seq<char>, answer: bool) -> bool {
    exists|text: &str| text@ == image && #[trigger] immutable.ensures((text,), answer)
}

/// Each image is either immutable or not.
#[verifier::prophetic]
pub open spec fn single_judgement<F: Fn(&str) -> bool>(immutable: F) -> bool {
    forall|image: Seq<char>| !(#[trigger] judged(immutable, image, true) && #[trigger] judged(immutable, image, false))
}

/// The check of this one image has at most one answer.
#[verifier::prophetic]
pub open spec fn one_judgement<F: FnOnce(&str) -> bool>(immutable: F, image: &str) -> bool {
    !(immutable.ensures((image,), true) && immutable.ensures((image,), false))
}

/// The comparison of these two Sandboxes has at most one answer.
#[verifier::prophetic]
pub open spec fn one_comparison<S, E: FnOnce(&S, &S) -> bool>(same: E, stored: &S, expected: &S) -> bool {
    !(same.ensures((stored, expected), true) && same.ensures((stored, expected), false))
}

/// The late read of the first fence has at most one result, with its value or its error.
#[verifier::prophetic]
pub open spec fn one_fence<E, O: FnOnce() -> Result<i64, E>>(origin_fence: O) -> bool {
    forall|one: Result<i64, E>, other: Result<i64, E>|
        #[trigger] origin_fence.ensures((), one) && #[trigger] origin_fence.ensures((), other) ==> one == other
}

#[verifier::prophetic]
pub open spec fn update_names_rule<F: Fn(&str) -> bool>(names: UpdateNames<'_>, immutable: F, complete: bool) -> bool {
    let differ = names.request_id@.len() > 0 && names.first_leg_id@.len() > 0
        && names.request_id@ != names.first_leg_id@
        && names.original_image@ != names.target_image@;
    if complete {
        differ && judged(immutable, names.original_image@, true) && judged(immutable, names.target_image@, true)
    } else {
        !differ || judged(immutable, names.original_image@, false) || judged(immutable, names.target_image@, false)
    }
}

#[verifier::prophetic]
pub open spec fn stored_intent_rule<F: Fn(&str) -> bool>(
    names: UpdateNames<'_>, first_leg_fence: i64, immutable: F, admitted: bool,
) -> bool {
    if first_leg_fence > 0 { update_names_rule(names, immutable, admitted) } else { !admitted }
}

#[verifier::prophetic]
pub open spec fn paused_update_rule<F: Fn(&str) -> bool>(
    status: SandboxStatus, request: PausedRequest<'_>, original_image: Option<&str>, immutable: F, admitted: bool,
) -> bool {
    match original_image {
        Some(original_image) if status is Paused => update_names_rule(
            UpdateNames { request_id: request.request_id, first_leg_id: request.first_leg_id, original_image, target_image: request.target_image },
            immutable, admitted,
        ),
        _ => !admitted,
    }
}

pub open spec fn row_epoch_rule(epoch: i64, expected: Option<i64>) -> bool {
    expected == if epoch == 0 { None::<i64> } else { Some(epoch) }
}

pub open spec fn intent_write_rule(outcome: TransitionOutcome, written: IntentWrite) -> bool {
    match outcome {
        TransitionOutcome::Applied => written is Stored,
        TransitionOutcome::StaleFence => written is Conflict,
        TransitionOutcome::Superseded => written is Busy,
    }
}

pub open spec fn evidence_write_rule<V>(field: Option<V>, write: EvidenceWrite<V>) -> bool {
    match field {
        Some(value) => write == EvidenceWrite::Store(value),
        None => write is Remove,
    }
}

pub open spec fn carried_recovery_rule(status: SandboxStatus, carried: bool) -> bool {
    carried <==> status is Rotating
}

pub open spec fn open_followup_rule(
    status: SandboxStatus, pending: Option<&str>, operation: Option<MajorOpKind>, target: Result<Option<&str>, ()>,
) -> bool {
    if status is Active && pending is Some {
        if operation == Some(MajorOpKind::ReviveSandbox) { target == Ok::<Option<&str>, ()>(pending) } else { target is Err }
    } else {
        target == Ok::<Option<&str>, ()>(None)
    }
}

#[verifier::prophetic]
pub open spec fn active_update_rule<S, L, C, E: FnOnce(&S, &S) -> bool, F: FnOnce(&str) -> bool>(
    observed: &ObservedSandbox<'_, S, L, C>, expected: &S, request: ActiveRequest<'_>, same: E, immutable: F, admitted: bool,
) -> bool {
    let complete = observed.status is Active && observed.operation is None && observed.pending_credential is None
        && request.request_id@.len() > 0 && request.operation_id@.len() > 0 && request.owner_member@.len() > 0
        && request.admitted_at_ms > 0 && request.owner_epoch > 0;
    if admitted {
        complete
            && same.ensures((observed.sandbox, expected), true) && immutable.ensures((request.target_image,), true)
    } else {
        !complete
            || same.ensures((observed.sandbox, expected), false) || immutable.ensures((request.target_image,), false)
    }
}

pub open spec fn owner_epoch_rule(stored: StoredOwnerEpoch, requested: u64, current: bool) -> bool {
    current <==> match stored {
        StoredOwnerEpoch::Missing => requested == 1,
        StoredOwnerEpoch::Signed(epoch) => epoch > 0 && requested == epoch,
        StoredOwnerEpoch::Other => false,
    }
}

#[verifier::prophetic]
pub open spec fn original_runtime_rule<F: FnOnce(&str) -> bool>(
    runtime: Option<OriginalRuntime<'_>>, target_image: &str, immutable: F, admitted: bool,
) -> bool {
    match runtime {
        None => !admitted,
        Some(runtime) => {
            let numbered = runtime.runtime_id@.len() > 0
                && runtime.boot_id is Some && runtime.boot_id->0@.len() > 0
                && runtime.generation is Some && runtime.generation->0 > 0
                && runtime.image@ != target_image@;
            if admitted { numbered && immutable.ensures((runtime.image,), true) } else { !numbered || immutable.ensures((runtime.image,), false) }
        },
    }
}

/// The comparison with this recorded target has at most one result, with its answer or its error.
#[verifier::prophetic]
pub open spec fn one_comparison_of<'a, E, F: FnOnce(&'a str) -> Result<bool, E>>(stored_request: F, target: &'a str) -> bool {
    forall|one: Result<bool, E>, other: Result<bool, E>|
        #[trigger] stored_request.ensures((target,), one) && #[trigger] stored_request.ensures((target,), other) ==> one == other
}

#[verifier::prophetic]
pub open spec fn direct_or_followup_rule<'a, E, F: FnOnce(&'a str) -> Result<bool, E>>(
    recorded_target: Option<&'a str>, stored_request: F, admitted: Result<bool, E>,
) -> bool {
    match recorded_target {
        None => admitted == Ok::<bool, E>(true),
        Some(target) => stored_request.ensures((target,), admitted),
    }
}

#[verifier::prophetic]
pub open spec fn followup_continues_rule<E, O: FnOnce() -> Result<i64, E>>(
    intent: UpdateNames<'_>, first_leg_fence: i64, revive: PublishedRevive<'_>, request: ContinuedRequest<'_>,
    origin_fence: O, admitted: Result<bool, E>,
) -> bool {
    let own_revive_published = request.recorded_target@ == request.target_image@ && intent.target_image@ == request.target_image@
        && intent.original_image@ == request.running_image@
        && intent.request_id@ == request.request_id@
        && revive.kind is ReviveSandbox && revive.operation_id@ == intent.first_leg_id@
        && revive.committed_phase is Some && revive.committed_phase->0@ == "executing"@
        && revive.result_fence == Some(revive.fence)
        && request.operation_id@ == request.derived_operation_id@;
    if own_revive_published {
        match admitted {
            Err(error) => origin_fence.ensures((), Err(error)),
            Ok(admitted) => exists|fence: i64| #[trigger] origin_fence.ensures((), Ok(fence)) && admitted == (fence == first_leg_fence),
        }
    } else {
        admitted == Ok::<bool, E>(false)
    }
}

pub open spec fn kept_home_rule<R>(home: Option<KeptHome<'_, R>>, held: bool) -> bool {
    held <==> home is Some && !home->0.released && home->0.receipt is Some
        && home->0.claim_uid is Some && home->0.claim_uid->0@.len() > 0
        && home->0.claim_version is Some && home->0.claim_version->0@.len() > 0
}

pub open spec fn target_generation_rule(high_water: u64, original: Option<u64>, next: Option<u64>) -> bool {
    let first: int = match original { Some(generation) => generation as int, None => 0 };
    let used = if first > high_water { first } else { high_water as int };
    match next {
        Some(next) => next == used + 1,
        None => used == u64::MAX,
    }
}

pub open spec fn kept_request_rule<F>(
    recorded_target: Option<&str>, target_image: &str, kept: Option<KeptRequest<'_, F>>, step: KeptRequestStep,
) -> bool {
    let continues = recorded_target is Some && recorded_target->0@ == target_image@
        && kept is Some && kept->0.target_version@ == target_image@;
    let ended = kept->0.completed_at is Some || kept->0.failed_at is Some || kept->0.failure is Some;
    &&& (step is Keep) == !continues
    &&& (step is Refuse) == (continues && ended)
    &&& (step is Start) == (continues && !ended)
}

pub open spec fn admission_fence_rule(check: FenceCheck, fence: AdmissionFence) -> bool {
    match check {
        FenceCheck::Current => fence is Current,
        FenceCheck::StaleFence => fence is Stale,
        FenceCheck::Superseded => fence is Superseded,
    }
}

}
