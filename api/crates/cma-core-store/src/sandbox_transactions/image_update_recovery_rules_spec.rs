verus! {

/// The late check or read has at most one result, with its value or its error.
#[verifier::prophetic]
pub open spec fn one_late<T, F: FnOnce() -> T>(late: F) -> bool {
    forall|one: T, other: T| #[trigger] late.ensures((), one) && #[trigger] late.ensures((), other) ==> one == other
}

/// The comparison of these two values has at most one answer.
#[verifier::prophetic]
pub open spec fn one_comparison<A, F: FnOnce(A, A) -> bool>(same: F, left: A, right: A) -> bool {
    !(same.ensures((left, right), true) && same.ensures((left, right), false))
}

pub open spec fn quiescence_admitted_rule(
    operation: &QuiescenceOperation<'_>, sandbox_id: &str, incumbent_fence: Option<u64>, admitted: bool,
) -> bool {
    admitted <==> operation.kind is UpdateSandboxImage && operation.phase is Executing
        && operation.sandbox_id@ == sandbox_id@ && incumbent_fence == Some(operation.origin_fence)
}

pub open spec fn unpublished_claim_rule(
    kind: MajorOpKind, target: &QuiescenceTarget, sandbox_id: &str, claim: Option<&ProviderObjectVersion>,
) -> bool {
    let named = match *target {
        QuiescenceTarget::Allocation { allocation_id, claim: Some(version), controller: None } =>
            if kind is UpdateSandboxImage && allocation_id@ == sandbox_id@ { Some(version) } else { None },
        _ => None,
    };
    match claim {
        Some(claim) => named == Some(*claim),
        None => named is None,
    }
}

pub open spec fn text_of(text: Option<&str>) -> Option<Seq<char>> {
    match text { Some(text) => Some(text@), None => None }
}

pub open spec fn unpublished_source_named<R>(
    source: &UnpublishedSource<'_, R>, operation_id: &str, claim: &ProviderObjectVersion,
) -> bool {
    &&& source.recovery_operation@ == operation_id@
    &&& !source.has_runtime
    &&& claim.uid@ != ""@ && claim.resource_version@ != ""@
    &&& source.claim.uid@ == claim.uid@ && source.claim_version@ == claim.resource_version@
    &&& source.authority.uid@ == claim.uid@
    &&& source.authority.name@ == source.claim.name@
    &&& text_of(source.authority.sandbox_name) == text_of(source.claim.sandbox_name)
}

#[verifier::prophetic]
pub open spec fn unpublished_source_rule<
    R, V: FnOnce() -> bool, K: FnOnce() -> bool, Q: FnOnce(&R, &R) -> bool, H: FnOnce() -> bool,
>(
    source: Option<&UnpublishedSource<'_, R>>, operation_id: &str, claim: &ProviderObjectVersion,
    valid: V, keeps_original: K, same_request: Q, same_home: H, admitted: bool,
) -> bool {
    match source {
        None => !admitted,
        Some(source) => if admitted {
            unpublished_source_named(source, operation_id, claim)
                && same_request.ensures((source.claim.request, source.authority.request), true)
                && valid.ensures((), true) && keeps_original.ensures((), true) && same_home.ensures((), true)
        } else {
            !unpublished_source_named(source, operation_id, claim)
                || same_request.ensures((source.claim.request, source.authority.request), false)
                || valid.ensures((), false) || keeps_original.ensures((), false) || same_home.ensures((), false)
        },
    }
}

#[verifier::prophetic]
pub open spec fn return_original_rule<T, E, F: FnOnce() -> Result<T, E>>(
    original_generation: Option<u64>, read: F, returned: Result<T, ReturnRefusal<E>>,
) -> bool {
    match original_generation {
        None => returned == Err::<T, ReturnRefusal<E>>(ReturnRefusal::LostOriginal),
        Some(_) => match returned {
            Ok(leg) => read.ensures((), Ok(leg)),
            Err(ReturnRefusal::Unread(error)) => read.ensures((), Err(error)),
            Err(ReturnRefusal::LostOriginal) => false,
        },
    }
}

pub open spec fn returns_image_rule(kind: MajorOpKind, phase: OpExecPhase, returns: bool) -> bool {
    returns <==> kind is UpdateSandboxImage && phase is FencingRollback
}

pub open spec fn anchor_deadline_rule(now_ms: i64, lease_deadline_at_ms: i64, deadline: Option<i64>) -> bool {
    let leg = now_ms + 60_000;
    let reserved = lease_deadline_at_ms - 15_000;
    let budget = if reserved < 1 { 1 } else { reserved };
    if now_ms <= 0 || lease_deadline_at_ms <= 0 || leg > i64::MAX {
        deadline is None
    } else {
        deadline is Some && deadline->0 as int == if budget < leg { budget } else { leg }
    }
}

#[verifier::prophetic]
pub open spec fn image_return_rule<F: FnOnce() -> bool>(
    kind: MajorOpKind, phase: OpExecPhase, target_ended: F, admitted: bool,
) -> bool {
    if returns_image_rule(kind, phase, true) { target_ended.ensures((), admitted) } else { !admitted }
}

/// The proof of the ended target has one result, and only in the rollback that returns the image.
#[verifier::prophetic]
pub open spec fn image_return_answers<F: FnOnce() -> bool>(kind: MajorOpKind, phase: OpExecPhase, target_ended: F) -> bool {
    returns_image_rule(kind, phase, true) ==> crate::rules::answers_one_result(target_ended)
}

} // verus!
