use cma_core_store::agent_access_requests::owner_authority::{owner_authority_allows, OwnerCredential};
use vstd::prelude::*;

verus! {

pub fn check_owner_authority() {
    proof { reveal_strlit("owner"); }
    let personal = OwnerCredential::Personal("owner");
    let accepted = owner_authority_allows(1, None, false, false, personal);
    let delegated = owner_authority_allows(1, Some(0), false, false, personal);
    let replay = owner_authority_allows(1, None, true, false, personal);
    let control = owner_authority_allows(1, None, false, true, personal);
    let revoked = owner_authority_allows(0, None, false, false, personal);
    let api_id = [b'a'; 64];
    let accepted_api = owner_authority_allows(
        1, None, false, false, OwnerCredential::Api { id: &api_id, expiry: Some(1) },
    );
    let expired = owner_authority_allows(
        1, None, false, false, OwnerCredential::Api { id: &api_id, expiry: Some(0) },
    );
    assert(accepted && !delegated && !replay && !control && !revoked && accepted_api && !expired); // checks owner_authority_matches with agent_access_owner_authority_client::check_owner_authority in agent_access_owner_authority::owner_authority_preserves_policy_and_retained_credential_grammar
}

}
