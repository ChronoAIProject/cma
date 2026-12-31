use cma_sandbox_domain::home_custody::{
    cleanup_claim_matches, home_storage_reference_matches, native_claim_identity_complete,
    native_claim_visible, native_cleanup_recorded,
    retained_home_attachment, validate_home_sandbox, validate_native_home_storage,
    NativeClaimIdentity, NativeClaimState,
};
use cma_sandbox_domain::SandboxModelError;
use vstd::prelude::*;

verus! {

pub fn check_home_sandbox(stored: &str, requested: &str) {
    let result = validate_home_sandbox(stored, requested);
    let matched = validate_home_sandbox("sandbox-a", "sandbox-a");
    let foreign = validate_home_sandbox("sandbox-a", "sandbox-b");
    assert(matched == Ok(()) && foreign == Err(SandboxModelError::InvalidValue { field: "sandbox.home" })); // checks home_sandbox_rule with home_custody_client::check_home_sandbox in home_custody::native_home_validation_preserves_scope_and_cleanup
    assert((result is Ok) == (stored@ == requested@));
}

pub fn check_native_home_storage() {
    let retained = validate_native_home_storage(false, false, None, None);
    let released = validate_native_home_storage(true, false, None, None);
    let cleaned = validate_native_home_storage(true, true, None, None);
    let unassigned = validate_native_home_storage(false, false, None, Some(b"home-x"));
    let invalid: Result<(), SandboxModelError> = Err(SandboxModelError::InvalidValue { field: "sandbox.home" });
    assert(retained == Ok(()) && released == invalid && cleaned == Ok(()) && unassigned == invalid); // checks native_home_storage_rule with home_custody_client::check_native_home_storage in home_custody::native_home_validation_preserves_scope_and_cleanup
}

pub fn check_retained_home_attachment(request: &u64, receipt: &u32, released: bool) {
    let original = retained_home_attachment(released, request, Some(receipt));
    let admitted = retained_home_attachment(false, &17u64, Some(&19u32));
    let refused = retained_home_attachment(true, &17u64, Some(&19u32));
    let missing = retained_home_attachment::<_, u32>(false, &17u64, None);
    assert(refused is None && admitted == Some((&17u64, &19u32)) && missing is None); // checks retained_home_attachment_rule with home_custody_client::check_retained_home_attachment in home_custody::attachment_requires_an_unreleased_home_and_a_retained_receipt
    assert(original == if released { None } else { Some((request, receipt)) });
}

pub fn check_native_claim_visibility(released: bool, cleaned: bool, cleanup_started: bool) {
    let visible = native_claim_visible(released, Some(NativeClaimState { cleaned, cleanup_started }));
    assert(visible ==> !cleanup_started); // checks native_claim_visible_rule with home_custody_client::check_native_claim_visibility in home_custody::native_claim_custody_uses_the_original_storage_identity
    assert(visible == (!released && !cleaned && !cleanup_started));
    let ready = native_claim_visible(false, None);
    assert(ready);
    let released = native_claim_visible(true, None);
    assert(!released);
}

pub fn check_native_claim_complete() {
    proof { reveal_strlit("name"); }
    proof { reveal_strlit("uid"); }
    proof { reveal_strlit("rv"); }
    proof { reveal_strlit("box"); }
    proof { reveal_strlit(""); }
    let complete = native_claim_identity_complete("name", "uid", "rv", Some("box"));
    let unassigned = native_claim_identity_complete("name", "uid", "rv", None);
    let missing_version = native_claim_identity_complete("name", "uid", "", Some("box"));
    let empty_assignment = native_claim_identity_complete("name", "uid", "rv", Some(""));
    assert(complete && unassigned && !missing_version && !empty_assignment); // checks native_claim_complete_rule with home_custody_client::check_native_claim_complete in home_custody::native_claim_and_cleanup_need_the_original_records
}

pub fn check_native_cleanup_recorded() {
    let pending = native_cleanup_recorded::<u8>(false, None);
    let cleaned = native_cleanup_recorded(true, Some(&7u8));
    let missing = native_cleanup_recorded::<u8>(true, None);
    assert(pending && cleaned && !missing); // checks native_cleanup_recorded_rule with home_custody_client::check_native_cleanup_recorded in home_custody::native_claim_and_cleanup_need_the_original_records
}

pub fn check_cleanup_identity(original: &str, next: &str) {
    let recorded = NativeClaimIdentity { name: "claim", uid: original, sandbox_name: Some("box") };
    let observed = NativeClaimIdentity { name: "claim", uid: next, sandbox_name: Some("box") };
    let exact = cleanup_claim_matches(Some(recorded), Some(observed));
    assert(exact ==> original@ == next@); // checks cleanup_claim_matches_rule with home_custody_client::check_cleanup_identity in home_custody::native_claim_custody_uses_the_original_storage_identity
    assert(exact == (original@ == next@));
    let unassigned = NativeClaimIdentity { name: "claim", uid: "uid", sandbox_name: None };
    let assigned = NativeClaimIdentity { name: "claim", uid: "uid", sandbox_name: Some("box") };
    let added = cleanup_claim_matches(Some(unassigned), Some(assigned));
    assert(added);
    let lost = cleanup_claim_matches(
        Some(NativeClaimIdentity { name: "claim", uid: "uid", sandbox_name: Some("box") }),
        Some(NativeClaimIdentity { name: "claim", uid: "uid", sandbox_name: None }),
    );
    assert(!lost);
}

pub fn check_home_storage_reference(name: &[u8], storage: &[u8]) {
    let exact = home_storage_reference_matches(Some(name), storage);
    assert(exact ==> forall |i: int| 0 <= i < name@.len() ==> #[trigger] name@[i] == storage@[i + 5]); // checks home_storage_reference_rule with home_custody_client::check_home_storage_reference in home_custody::native_claim_custody_uses_the_original_storage_identity
    assert(exact ==> storage@.len() == name@.len() + 5
        && storage@.take(5) =~= seq![b'h', b'o', b'm', b'e', b'-']);
    let name: &[u8] = &[b'x'];
    let right: &[u8] = &[b'h', b'o', b'm', b'e', b'-', b'x'];
    let wrong: &[u8] = &[b'h', b'o', b'm', b'e', b'-', b'y'];
    assert(right@ =~= seq![b'h', b'o', b'm', b'e', b'-', b'x']);
    assert(wrong@ =~= seq![b'h', b'o', b'm', b'e', b'-', b'y']);
    assert(name@ =~= seq![b'x']);
    assert(right@.take(5) =~= seq![b'h', b'o', b'm', b'e', b'-']);
    assert(forall |i: int| 0 <= i < name@.len() ==> #[trigger] name@[i] == right@[i + 5]);
    let accepted = home_storage_reference_matches(Some(name), right);
    let refused = home_storage_reference_matches(Some(name), wrong);
    assert(accepted);
    assert(!refused);
}

}
