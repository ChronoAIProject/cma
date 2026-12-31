use cma_sandbox_domain::home_custody::{
    cleanup_claim_matches, home_storage_reference_matches, native_claim_visible,
    retained_home_attachment, NativeClaimIdentity, NativeClaimState,
};
use vstd::prelude::*;

verus! {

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
