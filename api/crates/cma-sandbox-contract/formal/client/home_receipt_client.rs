use cma_runtime_wire::agent_sandbox::model::dns_label_rule;
use cma_runtime_wire::home_volume::volume_identifier_rule;
use cma_sandbox_contract::home_receipt::{
    assigned_sandbox_name, home_receipt_decision, home_receipt_has_one_answer, home_receipt_rule,
    home_storage_reference_matches, names_native_home, native_receipt_result, receipt_names_allocation,
    home_receipt_decision_with, ExpectedHomeDigest, HomeAllocation, HomeReceiptCheckError,
    HomeReceiptIdentity, HomeReceiptRefusal, NativeHomeIdentity, observed_receipt_has_one_answer,
    observed_receipt_rule, raw_receipt_inputs, receipt_digest_matches,
};
use vstd::prelude::*;

verus! {

pub fn check_home_receipt(
    volume: &str, digest: &str, reference: &str, generation: &str, expected: (&str, &str), requested: u64,
    claimed: u64, pvc: &str, name: Option<&str>, native_layout: bool,
) {
    let original = |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right };
    let unread = |left: u64, right: u64| -> (same: bool) requires false, { true };
    let ghost receipt = HomeReceiptIdentity {
        volume_id: volume, request_sha256: digest, storage_reference: reference, storage_generation: generation,
    };
    let ghost allocation = HomeAllocation {
        request: requested, volume_id: expected.0, request_sha256: expected.1, native: native_layout,
    };
    let ghost native = NativeHomeIdentity { home: claimed, pvc_uid: pvc, sandbox_name: name };
    let bound = home_receipt_decision(
        HomeReceiptIdentity { volume_id: volume, request_sha256: digest, storage_reference: reference, storage_generation: generation },
        HomeAllocation { request: requested, volume_id: expected.0, request_sha256: expected.1, native: native_layout },
        Some(NativeHomeIdentity { home: claimed, pvc_uid: pvc, sandbox_name: name }),
        original,
    );
    let plain = home_receipt_decision(
        HomeReceiptIdentity { volume_id: volume, request_sha256: digest, storage_reference: reference, storage_generation: generation },
        HomeAllocation { request: requested, volume_id: expected.0, request_sha256: expected.1, native: native_layout },
        None,
        unread,
    );
    let legacy = home_receipt_decision(
        HomeReceiptIdentity { volume_id: volume, request_sha256: digest, storage_reference: reference, storage_generation: generation },
        HomeAllocation { request: requested, volume_id: expected.0, request_sha256: expected.1, native: false },
        Some(NativeHomeIdentity { home: claimed, pvc_uid: pvc, sandbox_name: name }),
        unread,
    );
    let ghost named = receipt_names_allocation(receipt, allocation);
    let ghost exact = (!named ==> bound == Err(HomeReceiptRefusal::Allocation) && plain == bound)
        && (named && native_layout ==> bound == native_receipt_result(receipt, native, claimed == requested)
            && plain == Err(HomeReceiptRefusal::MissingAuthority))
        && (named && !native_layout ==> bound == Err(HomeReceiptRefusal::LegacyAuthority) && plain == Ok(()))
        && (named ==> legacy == Err(HomeReceiptRefusal::LegacyAuthority));
    assert(exact); // checks home_receipt_rule with home_receipt_client::check_home_receipt in boundary::home_receipt::a_receipt_names_its_own_volume_and_claim
    let vague = |left: u64, right: u64| -> (same: bool) ensures true, { true };
    proof {
        assert(vague.ensures((claimed, requested), true) && vague.ensures((claimed, requested), false));
        assert(named && native_layout ==> !home_receipt_has_one_answer(receipt, allocation, Some(native), vague));
    }
}

pub fn check_raw_receipt_inputs(digest: &str) {
    let (input, reference) = raw_receipt_inputs(digest, true, false);
    let ghost exact = input == ExpectedHomeDigest::Supplied(digest) && reference is None;
    assert(exact); // checks raw_receipt_inputs_rule with home_receipt_client::check_raw_receipt_inputs in boundary::home_receipt::a_receipt_names_its_own_volume_and_claim
}

pub fn check_observed_home_receipt(reference: &str, generation: &str, wrong_generation: &str)
    requires
        volume_identifier_rule(reference),
        volume_identifier_rule(generation),
        generation@ != wrong_generation@,
{
    proof {
        reveal_strlit("digest");
        reveal_strlit("other");
    }
    let receipt = HomeReceiptIdentity {
        volume_id: "volume", request_sha256: "digest", storage_reference: reference,
        storage_generation: generation,
    };
    let correct = NativeHomeIdentity { home: 12u64, pvc_uid: generation, sandbox_name: Some("worker") };
    let wrong = NativeHomeIdentity { home: 12u64, pvc_uid: wrong_generation, sandbox_name: Some("worker") };
    let compare = |left: u64, right: u64| -> (same: bool) ensures same == (left == right), { left == right };
    let yes = || -> (digest: String) ensures digest@ == "digest"@, { "digest".to_string() };
    let no = || -> (digest: String) ensures digest@ == "other"@, { "other".to_string() };
    let unread = || -> (answer: Result<String, u64>) requires false, { Err(0) };
    let fail = || -> (answer: Result<String, u64>) ensures answer == Err(81u64), { Err(81) };
    let good_digest = "digest".to_string();
    let bad_digest = "other".to_string();
    proof {
        assert(yes.ensures((), good_digest));
        assert(no.ensures((), bad_digest));
        assert(compare.ensures((12u64, 12u64), true));
        assert(fail.ensures((), Err(81u64)));
        assert(good_digest@ == receipt.request_sha256@);
        assert(bad_digest@ != receipt.request_sha256@);
        assert(!receipt_digest_matches(receipt, ExpectedHomeDigest::Deferred(yes), false)) by {
            assert forall|expected: String| #[trigger] yes.ensures((), expected) implies
                expected@ == receipt.request_sha256@ by {}
        }
        assert(exists|expected: String| #[trigger] yes.ensures((), expected)
            && receipt.request_sha256@ == expected@) by {
            assert(yes.ensures((), good_digest));
        }
        assert forall|expected: String| #[trigger] no.ensures((), expected) implies
            expected@ != receipt.request_sha256@ by {}
        assert(!receipt_digest_matches(receipt, ExpectedHomeDigest::Deferred(no), true));
        assert(exists|expected: String| #[trigger] no.ensures((), expected)
            && receipt.request_sha256@ != expected@) by {
            assert(no.ensures((), bad_digest));
        }
        let ghost mismatch = ExpectedHomeDigest::Deferred(no);
        match mismatch {
            ExpectedHomeDigest::Deferred(read) => {
                assert(read.ensures((), bad_digest));
                assert(false == (receipt.request_sha256@ == bad_digest@));
                assert(exists|expected: String| #[trigger] read.ensures((), expected)
                    && false == (receipt.request_sha256@ == expected@)) by {
                    assert(read.ensures((), bad_digest));
                }
            }
            ExpectedHomeDigest::Supplied(_) => assert(false),
        }
        assert(receipt_digest_matches(receipt, mismatch, false));
    }
    let ghost record = receipt;
    let ghost claim = correct;
    let error = home_receipt_decision_with(receipt, 12u64, "volume", true, Some(correct),
        ExpectedHomeDigest::Deferred(yes), compare, Some(fail));
    let uid_mismatch = home_receipt_decision_with(
        HomeReceiptIdentity { volume_id: "volume", request_sha256: "digest", storage_reference: reference, storage_generation: generation },
        12u64, "volume", true, Some(wrong), ExpectedHomeDigest::Deferred(yes), compare, Some(unread));
    let digest_mismatch = home_receipt_decision_with(
        HomeReceiptIdentity { volume_id: "volume", request_sha256: "digest", storage_reference: reference, storage_generation: generation },
        12u64, "volume", true, Some(NativeHomeIdentity { home: 12u64, pvc_uid: generation, sandbox_name: Some("worker") }),
        ExpectedHomeDigest::Deferred(no), compare, Some(unread));
    let ghost exact = error == Err(HomeReceiptCheckError::Provider(81u64))
        && uid_mismatch == Err(HomeReceiptCheckError::Refused(HomeReceiptRefusal::Authority))
        && digest_mismatch == Err(HomeReceiptCheckError::Refused(HomeReceiptRefusal::Allocation));
    assert(exact); // checks observed_receipt_rule with home_receipt_client::check_observed_home_receipt in boundary::home_volume::native_home_attachment_keeps_the_original_receipt_and_provider_error
    let vague = || -> (result: Result<String, u64>) ensures true, { Err(9) };
    proof {
        assert(vague.ensures((), Err(9u64)) && vague.ensures((), Err(8u64)));
        assert(!observed_receipt_has_one_answer(record, 12u64, "volume", true, Some(claim),
            ExpectedHomeDigest::Deferred(yes), compare, Some(vague)));
    }
}

proof fn observed_home_receipt_results_agree<H, E, D, F, R>(
    receipt: HomeReceiptIdentity<'_>, requested: H, volume_id: &str, native_layout: bool,
    native: Option<NativeHomeIdentity<'_, H>>, digest: ExpectedHomeDigest<'_, D>,
    same_home: F, reference: Option<R>, first: Result<(), HomeReceiptCheckError<E>>,
    second: Result<(), HomeReceiptCheckError<E>>,
)
where D: FnOnce() -> String, F: FnOnce(H, H) -> bool, R: FnOnce() -> Result<String, E>,
    requires
        observed_receipt_has_one_answer(receipt, requested, volume_id, native_layout, native, digest, same_home, reference),
        observed_receipt_rule(receipt, requested, volume_id, native_layout, native, digest, same_home, reference, first),
        observed_receipt_rule(receipt, requested, volume_id, native_layout, native, digest, same_home, reference, second),
    ensures first == second,
{
}

pub fn check_assigned_sandbox(name: &str) {
    let absent = assigned_sandbox_name(None);
    let assigned = assigned_sandbox_name(Some(name));
    let ghost valid = dns_label_rule(vstd::utf8::encode_utf8(name@));
    let ghost exact = absent is None && (valid ==> assigned == Some(name)) && (!valid ==> assigned is None);
    assert(exact); // checks assigned_sandbox_rule with home_receipt_client::check_assigned_sandbox in boundary::home_receipt::only_a_named_sandbox_is_assigned
}

pub fn check_home_storage_reference(name: &[u8], storage: &[u8]) {
    let absent = home_storage_reference_matches(None, storage);
    let matches = home_storage_reference_matches(Some(name), storage);
    let ghost exact = !absent && matches == names_native_home(name@, storage@);
    assert(exact); // checks home_storage_reference_rule with home_receipt_client::check_home_storage_reference in boundary::home_receipt::a_storage_reference_is_the_prefixed_sandbox_name
}

proof fn home_receipt_results_agree<H, F: FnOnce(H, H) -> bool>(
    receipt: HomeReceiptIdentity<'_>, allocation: HomeAllocation<'_, H>,
    native: Option<NativeHomeIdentity<'_, H>>, same_home: F,
    first: Result<(), HomeReceiptRefusal>, second: Result<(), HomeReceiptRefusal>,
)
    requires
        home_receipt_has_one_answer(receipt, allocation, native, same_home),
        home_receipt_rule(receipt, allocation, native, same_home, first),
        home_receipt_rule(receipt, allocation, native, same_home, second),
    ensures first == second,
{
}

}
