use crate::home_receipt::names_native_home;
use crate::native_authority::claim_field_eq;
use cma_runtime_wire::home_request_equality::volume_request_equal;

verus! {

#[verifier::prophetic]
pub open spec fn home_one_answer<A, F: FnOnce() -> A>(check: F) -> bool {
    &&& check.requires(())
    &&& exists|answer: A| check.ensures((), answer)
    &&& forall|first: A, second: A|
        #[trigger] check.ensures((), first) && #[trigger] check.ensures((), second) ==> first == second
}

#[verifier::prophetic]
pub open spec fn home_checks_have_one_answer<E, Q: FnOnce() -> bool, T: FnOnce() -> bool,
    N: FnOnce() -> Option<E>>(
    request: Q, receipt: Option<HomeReceiptCheck<'_, T>>, native: Option<NativeHomeCheck<'_, N>>,
) -> bool {
    &&& home_one_answer(request)
    &&& (receipt is Some ==> home_one_answer(receipt->0.validate))
    &&& (native is Some ==> home_one_answer(native->0.validate))
}

pub open spec fn exact_native_storage(
    assigned: Option<&[u8]>, storage: &[u8],
) -> bool {
    assigned is Some && names_native_home(assigned->0@, storage@)
}

#[verifier::prophetic]
pub open spec fn home_validation_rule<E, Q: FnOnce() -> bool, T: FnOnce() -> bool,
    N: FnOnce() -> Option<E>>(
    request: Q, sandbox: (&str, &str), receipt: Option<HomeReceiptCheck<'_, T>>,
    native: Option<NativeHomeCheck<'_, N>>, released: bool,
    result: Result<(), HomeValidationRefusal<E>>,
) -> bool {
    if !request.ensures((), true) {
        result == Err(HomeValidationRefusal::Request)
    } else if sandbox.0@ != sandbox.1@ {
        result == Err(HomeValidationRefusal::Sandbox)
    } else if receipt is Some && !receipt->0.validate.ensures((), true) {
        result == Err(HomeValidationRefusal::Receipt)
    } else if native is Some {
        let pool = native->0;
        if !pool.validate.ensures((), None) {
            exists|error: E| #[trigger] pool.validate.ensures((), Some(error))
                && result == Err(HomeValidationRefusal::Native(error))
        } else if released && !pool.cleaned {
            result == Err(HomeValidationRefusal::Release)
        } else if receipt is Some && !exact_native_storage(pool.assigned, receipt->0.storage) {
            result == Err(HomeValidationRefusal::Storage)
        } else {
            result == Ok(())
        }
    } else {
        result == Ok(())
    }
}

pub open spec fn complete_retained_claim(claim: NativeClaimCheck<'_>) -> bool {
    &&& claim.identity.name@.len() != 0
    &&& claim.identity.uid@.len() != 0
    &&& claim.resource_version@.len() != 0
    &&& (claim.identity.assigned is Some ==> claim.identity.assigned->0@.len() != 0)
}

pub open spec fn cleanup_preserves_claim(
    retained: Option<NativeClaimCheck<'_>>, observed: Option<NativeClaimIdentity<'_>>,
) -> bool {
    retained is Some ==> {
        &&& observed is Some
        &&& observed->0.name@ == retained->0.identity.name@
        &&& observed->0.uid@ == retained->0.identity.uid@
        &&& (retained->0.identity.assigned is Some ==>
            observed->0.assigned is Some
            && observed->0.assigned->0@ == retained->0.identity.assigned->0@)
    }
}

#[verifier::prophetic]
pub open spec fn native_checks_have_one_answer<Q: FnOnce() -> bool, V: FnOnce() -> bool>(
    request: Q, cleanup: Option<NativeCleanupCheck<'_, V>>,
) -> bool {
    &&& home_one_answer(request)
    &&& (cleanup is Some ==> home_one_answer(cleanup->0.validate))
}

pub open spec fn retained_request_fields_equal(left: Seq<ClaimField<'_>>, right: Seq<ClaimField<'_>>) -> bool {
    &&& left.len() == right.len()
    &&& forall|i: int| 0 <= i < left.len() ==> claim_field_eq(#[trigger] left[i], right[i])
}

#[verifier::prophetic]
pub open spec fn native_home_validation_rule<Q: FnOnce() -> bool, V: FnOnce() -> bool>(
    request: Q, current: Vec<ClaimField<'_>>, homes: (&HomeVolumeRequest, &HomeVolumeRequest),
    claim: Option<NativeClaimCheck<'_>>, cleanup: Option<NativeCleanupCheck<'_, V>>, cleaned: bool,
    result: Result<(), NativeHomeRefusal>,
) -> bool {
    let request_matches = claim is None || retained_request_fields_equal(claim->0.request_fields@, current@);
    let cleanup_matches = cleanup is None || retained_request_fields_equal(cleanup->0.request_fields@, current@);
    if !request.ensures((), true) {
        result == Err(NativeHomeRefusal::Request)
    } else if !volume_request_equal(homes.0, homes.1) {
        result == Err(NativeHomeRefusal::Home)
    } else if !request_matches {
        result == Err(NativeHomeRefusal::ClaimRequest)
    } else if claim is Some && !complete_retained_claim(claim->0) {
        result == Err(NativeHomeRefusal::ClaimIdentity)
    } else if cleanup is Some && !cleanup->0.validate.ensures((), true) {
        result == Err(NativeHomeRefusal::Cleanup)
    } else if !cleanup_matches {
        result == Err(NativeHomeRefusal::CleanupRequest)
    } else if cleanup is Some && !cleanup_preserves_claim(claim, cleanup->0.claim) {
        result == Err(NativeHomeRefusal::CleanupClaim)
    } else if cleanup is None && cleaned {
        result == Err(NativeHomeRefusal::MissingCleanup)
    } else {
        result == Ok(())
    }
}

pub open spec fn retirement_home_cleanup_rule<R, C>(
    origin: Option<RetirementHomeOrigin<'_, R, C>>,
    result: Result<RetirementHomeCleanup<'_, R, C>, RetirementHomeRefusal>,
) -> bool {
    match origin {
        None => result == Err(RetirementHomeRefusal::MissingOrigin),
        Some(origin) => if origin.assigned is None {
            result == Err(RetirementHomeRefusal::MissingName)
        } else {
            &&& result is Ok
            &&& result->Ok_0.request == origin.request
            &&& result->Ok_0.claim == origin.claim
            &&& result->Ok_0.name@ == origin.assigned->0@
            &&& result->Ok_0.sandbox_uid@ == origin.sandbox_uid@
            &&& result->Ok_0.pvc_uid@ == origin.pvc_uid@
        },
    }
}

}
