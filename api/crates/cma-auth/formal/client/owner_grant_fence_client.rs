use cma_auth::owner_grant_fence::*;
use vstd::prelude::*;

verus! {

pub fn check_owner_standing() {
    let live = owner_grant_standing::<u8>(Ok(false));
    let erasing = owner_grant_standing::<u8>(Ok(true));
    let failed = owner_grant_standing::<u8>(Err(3));
    assert(live == Ok(true) && erasing == Ok(false) && failed == Err(3)); // checks owner_grant_standing_rule with check_owner_standing in owner_grant_fence::owner_grant_standing_checks_erasure_and_preserves_errors
}

pub fn check_owner_credential(token: &str) {
    let expired = Some(OwnerGrantCredential { access_token: token, remaining_nanos: Some(0) });
    let matches = owner_grant_credential_matches(&expired, token);
    assert(!matches); // checks owner_grant_credential_rule with check_owner_credential in owner_grant_fence::owner_grant_opening_requires_owner_and_nonblank_live_custody
}

pub fn check_owner_opening(state: &OwnerGrantObservation, owner: &str, token: &str) {
    let opened = open_owner_grant(owner, state, token);
    assert(state.subject@ != owner@ ==> opened is None); // checks owner_grant_open_rule with check_owner_opening in owner_grant_fence::owner_grant_opening_requires_owner_and_nonblank_live_custody
    assert(opened matches Some(fence) ==> fence.incarnation == state.incarnation && fence.generation == state.generation);
}

pub fn check_owner_publication(fence: &OwnerGrantFence, after: &OwnerGrantObservation) {
    let published = publish_owner_grant(fence, Some(after), Some(4u8));
    assert(after.generation != fence.generation ==> published is None); // checks owner_grant_publication_rule with check_owner_publication in owner_grant_fence::owner_grant_publication_requires_same_incarnation_and_generation
    assert(published is Some ==> published == Some((4u8, fence.generation)));
}

}
