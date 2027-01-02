use cma_runtime_wire::home_request_equality::volume_request_equal;
use cma_runtime_wire::home_volume::HomeVolumeRequest;
use cma_sandbox_contract::home_receipt::names_native_home;
use cma_sandbox_contract::home_validation::*;
use cma_sandbox_contract::native_authority::{claim_field_eq, ClaimField};
use vstd::prelude::*;

verus! {

pub fn check_home_validation(
    request_ok: bool, sandbox: (&str, &str), receipt_ok: bool, storage: &[u8],
    has_receipt: bool, native_error: Option<u64>, has_pool: bool, cleaned: bool,
    assigned: Option<&[u8]>, released: bool,
) {
    let request = || -> (answer: bool) ensures answer == request_ok, { request_ok };
    let receipt = || -> (answer: bool) ensures answer == receipt_ok, { receipt_ok };
    let native = || -> (answer: Option<u64>) ensures answer == native_error, { native_error };
    proof {
        assert(home_one_answer(request)) by { assert(request.ensures((), request_ok)); }
        assert(home_one_answer(receipt)) by { assert(receipt.ensures((), receipt_ok)); }
        assert(home_one_answer(native)) by { assert(native.ensures((), native_error)); }
    }
    let result = validate_home_record(
        request, sandbox,
        if has_receipt { Some(HomeReceiptCheck { validate: receipt, storage }) } else { None },
        if has_pool { Some(NativeHomeCheck { validate: native, cleaned, assigned }) } else { None },
        released,
    );
    let ghost matching_sandbox = sandbox.0@ == sandbox.1@;
    let ghost receipt_valid = !has_receipt || receipt_ok;
    let ghost before_pool = request_ok && matching_sandbox && receipt_valid;
    let ghost after_pool = before_pool && (!has_pool || native_error is None);
    let ghost release_holds = has_pool && released && !cleaned;
    let ghost storage_holds = has_pool && has_receipt
        && !(assigned is Some && names_native_home(assigned->0@, storage@));
    let ghost exact = {
        &&& (result is Ok <==> after_pool && !release_holds && !storage_holds)
        &&& (result == Err(HomeValidationRefusal::Request) <==> !request_ok)
        &&& (result == Err(HomeValidationRefusal::Sandbox) <==> request_ok && !matching_sandbox)
        &&& (result == Err(HomeValidationRefusal::Receipt) <==> request_ok && matching_sandbox && !receipt_valid)
        &&& match result {
            Err(HomeValidationRefusal::Native(error)) => before_pool && has_pool && native_error == Some(error),
            _ => !(before_pool && has_pool && native_error is Some),
        }
        &&& (result == Err(HomeValidationRefusal::Release) <==> after_pool && release_holds)
        &&& (result == Err(HomeValidationRefusal::Storage) <==> after_pool && !release_holds && storage_holds)
    };
    assert(exact); // checks home_validation_rule with home_validation_client::check_home_validation in boundary::home_validation::home_checks_refuse_in_order_and_pass_original_native_error
}

pub fn check_native_home_validation(
    requested: &HomeVolumeRequest, actual: &HomeVolumeRequest,
    request_ok: bool, cleanup_ok: bool, cleaned: bool,
    current: Vec<ClaimField<'_>>, retained: Option<NativeClaimCheck<'_>>,
    saved: Option<(Vec<ClaimField<'_>>, Option<NativeClaimIdentity<'_>>)>,
) {
    let request = || -> (answer: bool) ensures answer == request_ok, { request_ok };
    let validate = || -> (answer: bool) ensures answer == cleanup_ok, { cleanup_ok };
    proof {
        assert(home_one_answer(request)) by { assert(request.ensures((), request_ok)); }
        assert(home_one_answer(validate)) by { assert(validate.ensures((), cleanup_ok)); }
    }
    let ghost before = current@;
    let ghost claim = retained;
    let ghost cleanup = saved;
    let result = validate_native_home_record(
        request, current, (actual, requested), retained,
        match saved {
            Some((request_fields, claim)) => Some(NativeCleanupCheck { validate, request_fields, claim }),
            None => None,
        }, cleaned,
    );

    let ghost home_equal = volume_request_equal(actual, requested);
    let ghost claim_request = claim is None || {
        let fields = claim->0.request_fields@;
        fields.len() == before.len()
            && forall|i: int| 0 <= i < before.len() ==> claim_field_eq(#[trigger] fields[i], before[i])
    };
    let ghost claim_identity = claim is None || {
        let claim = claim->0;
        claim.identity.name@.len() > 0 && claim.identity.uid@.len() > 0
            && claim.resource_version@.len() > 0
            && !(claim.identity.assigned is Some && claim.identity.assigned->0@.len() == 0)
    };
    let ghost cleanup_valid = cleanup is None || cleanup_ok;
    let ghost cleanup_request = cleanup is None || {
        let fields = (cleanup->0).0@;
        fields.len() == before.len()
            && forall|i: int| 0 <= i < before.len() ==> claim_field_eq(#[trigger] fields[i], before[i])
    };
    let ghost cleanup_claim = cleanup is None || claim is None || {
        let kept = claim->0.identity;
        let actual = (cleanup->0).1;
        actual is Some && actual->0.name@ == kept.name@ && actual->0.uid@ == kept.uid@
            && !(kept.assigned is Some &&
                (actual->0.assigned is None || actual->0.assigned->0@ != kept.assigned->0@))
    };
    let ghost may_be_cleaned = cleanup is Some || !cleaned;
    let ghost after_home = request_ok && home_equal;
    let ghost after_claim = after_home && claim_request && claim_identity;
    let ghost after_cleanup = after_claim && cleanup_valid && cleanup_request && cleanup_claim;
    let ghost exact = {
        &&& (result is Ok <==> after_cleanup && may_be_cleaned)
        &&& (result == Err(NativeHomeRefusal::Request) <==> !request_ok)
        &&& (result == Err(NativeHomeRefusal::Home) <==> request_ok && !home_equal)
        &&& (result == Err(NativeHomeRefusal::ClaimRequest) <==> after_home && !claim_request)
        &&& (result == Err(NativeHomeRefusal::ClaimIdentity) <==> after_home && claim_request && !claim_identity)
        &&& (result == Err(NativeHomeRefusal::Cleanup) <==> after_claim && !cleanup_valid)
        &&& (result == Err(NativeHomeRefusal::CleanupRequest) <==> after_claim && cleanup_valid && !cleanup_request)
        &&& (result == Err(NativeHomeRefusal::CleanupClaim) <==> after_claim && cleanup_valid && cleanup_request && !cleanup_claim)
        &&& (result == Err(NativeHomeRefusal::MissingCleanup) <==> after_cleanup && !may_be_cleaned)
    };
    assert(exact); // checks native_home_validation_rule with home_validation_client::check_native_home_validation in boundary::home_validation::native_checks_keep_request_and_claim_authority
}

pub fn check_retirement_home_cleanup(
    request: &u64, claim: &u32, name: Option<&str>, sandbox_uid: &str, pvc_uid: &str,
) {
    let missing = retirement_home_cleanup::<u64, u32>(None);
    let result = retirement_home_cleanup(Some(RetirementHomeOrigin {
        request, claim, assigned: name, sandbox_uid, pvc_uid,
    }));
    let ghost exact = {
        &&& missing is Err && missing->Err_0 is MissingOrigin
        &&& ((result matches Err(RetirementHomeRefusal::MissingName)) <==> name is None)
        &&& (name is Some ==> (result is Ok
            && result->Ok_0.request == request && result->Ok_0.claim == claim
            && result->Ok_0.name@ == name->0@
            && result->Ok_0.sandbox_uid@ == sandbox_uid@
            && result->Ok_0.pvc_uid@ == pvc_uid@))
    };
    assert(exact); // checks retirement_home_cleanup_rule with home_validation_client::check_retirement_home_cleanup in boundary::home_validation::retirement_selection_preserves_original_request_claim_and_member
}

pub proof fn validate_home_record_has_one_answer<E, Q: FnOnce() -> bool, T: FnOnce() -> bool,
    N: FnOnce() -> Option<E>>(
    request: Q, sandbox: (&str, &str), receipt: Option<HomeReceiptCheck<'_, T>>,
    native: Option<NativeHomeCheck<'_, N>>, released: bool,
    first: Result<(), HomeValidationRefusal<E>>, second: Result<(), HomeValidationRefusal<E>>,
)
    requires
        home_checks_have_one_answer(request, receipt, native),
        home_validation_rule(request, sandbox, receipt, native, released, first),
        home_validation_rule(request, sandbox, receipt, native, released, second),
    ensures first == second,
{
    if request.ensures((), true) && sandbox.0@ == sandbox.1@
        && (receipt is None || receipt->0.validate.ensures((), true))
        && native is Some && !native->0.validate.ensures((), None)
    {
        let check = native->0.validate;
        let first_error = choose|error: E| check.ensures((), Some(error))
            && first == Err(HomeValidationRefusal::Native(error));
        let second_error = choose|error: E| check.ensures((), Some(error))
            && second == Err(HomeValidationRefusal::Native(error));
        home_check_has_one_result(check, Some(first_error), Some(second_error));
        assert(first == Err(HomeValidationRefusal::Native(first_error)));
        assert(second == Err(HomeValidationRefusal::Native(second_error)));
    }
}

pub proof fn validate_native_home_record_has_one_answer<Q: FnOnce() -> bool, V: FnOnce() -> bool>(
    request: Q, current: Vec<ClaimField<'_>>, homes: (&HomeVolumeRequest, &HomeVolumeRequest),
    claim: Option<NativeClaimCheck<'_>>, cleanup: Option<NativeCleanupCheck<'_, V>>, cleaned: bool,
    first: Result<(), NativeHomeRefusal>, second: Result<(), NativeHomeRefusal>,
)
    requires
        native_checks_have_one_answer(request, cleanup),
        native_home_validation_rule(request, current, homes, claim, cleanup, cleaned, first),
        native_home_validation_rule(request, current, homes, claim, cleanup, cleaned, second),
    ensures first == second,
{
}

pub proof fn home_check_refuses_two_answers<A, F: FnOnce() -> A>(check: F, first: A, second: A)
    requires first != second, check.ensures((), first), check.ensures((), second),
    ensures !home_one_answer(check),
{
}

pub proof fn home_check_has_one_result<A, F: FnOnce() -> A>(check: F, first: A, second: A)
    requires home_one_answer(check), check.ensures((), first), check.ensures((), second),
    ensures first == second,
{
}

}
