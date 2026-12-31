use cma_auth::bot_key_rules::*;
use cma_types::{resource_access::ResourceOwner, SubjectId};
use vstd::prelude::*;

verus! {

pub fn check_provider_bot_owner(subject: &SubjectId) {
    let personal_owner = ResourceOwner::Person { subject: SubjectId(subject.0.clone()) };
    let org_owner = ResourceOwner::Organization { subject: SubjectId(subject.0.clone()) };
    let organization = subject.as_str();
    let personal = provider_bot_owner_matches(&personal_owner, Some("personal"), None, Some(false));
    let own = provider_bot_owner_matches(&org_owner, Some("org"), Some(organization), Some(true));
    let legacy = provider_bot_owner_matches(&org_owner, Some("org"), Some(organization), None);
    let denied = provider_bot_owner_matches(&org_owner, Some("org"), Some(organization), Some(false));
    let absent = provider_bot_owner_matches(&org_owner, Some("org"), None, Some(true));
    let wrong_kind = provider_bot_owner_matches(&org_owner, Some("personal"), Some(organization), Some(true));
    proof {
        reveal_strlit("personal");
        reveal_strlit("org");
    }
    assert(personal && own && legacy && !denied && !absent && !wrong_kind); // checks provider_bot_owner_rule with check_provider_bot_owner in bot_key_owner::provider_bot_key_preserves_personal_and_organization_provenance
}

pub fn check_exact_provider_organization(owner: &ResourceOwner, observed: &str) {
    let allowed = provider_bot_owner_matches(owner, Some("org"), Some(observed), Some(true));
    assert(allowed ==> (owner matches ResourceOwner::Organization { subject }
        && subject.0@ == observed@));
}


pub fn check_bot_listing(requested: usize, length: usize, total: Option<usize>) {
    let accepted = bot_service_listing(requested, length, total);
    let empty = bot_service_listing(0, 1, Some(1));
    let complete = bot_service_listing(1, 1000, Some(1000));
    let over = bot_service_listing(1, 1001, None);
    let partial = bot_service_listing(1, 5, Some(6));
    assert((accepted ==> requested > 0 && length <= 1000)
        && !empty && complete && !over && !partial); // checks bot_service_listing_rule with check_bot_listing in bot_key_owner::bot_service_requires_an_exact_complete_listing
}

pub fn check_bot_match(subject: SubjectId) {
    let owner = ResourceOwner::Person { subject };
    let row = BotServiceView {
        id: "api", slug: Some("service"), active: true, kind: Some("personal"),
        organization: None, allowed: None,
    };
    let id = bot_service_matches(&owner, "api", &row);
    let slug = bot_service_matches(&owner, "service", &row);
    let other = bot_service_matches(&owner, "other", &row);
    proof {
        reveal_strlit("api");
        reveal_strlit("service");
        reveal_strlit("other");
    }
    assert(id && slug && !other); // checks bot_service_matches_rule with check_bot_match in bot_key_owner::bot_service_requires_an_exact_complete_listing
}

pub fn check_bot_service_selection(owner: &ResourceOwner, requested: &str, rows: &[BotServiceView]) {
    let found = bot_service_selection(owner, requested, rows);
    let absent = bot_service_selection(owner, requested, &[]);
    assert((found matches Some(id) ==>
        exists|i: int| 0 <= i < rows@.len() && #[trigger] rows@[i].id@ == id@
            && rows@[i].active) && absent is None); // checks bot_service_selection_rule with check_bot_service_selection in bot_key_owner::bot_service_requires_an_exact_complete_listing
}


pub fn check_grant_id(bytes: &[u8]) {
    let accepted = provider_grant_identifier(bytes);
    let absent = provider_grant_identifier(&[]);
    let zero = provider_grant_identifier(&[b'0', b'_']);
    let nonzero = provider_grant_identifier(&[b'0', b'F']);
    assert((accepted ==> bytes@.len() > 0) && !absent && !zero && nonzero); // checks provider_grant_identifier_rule with check_grant_id in bot_key_owner::normalized_provider_ids_require_nonzero_hex_and_unique_text
}

pub fn check_grant_duplicate(id: &str, observed: &str) {
    let allowed = provider_grant_id_unseen(id, &[observed]);
    let first = provider_grant_id_unseen("original", &[]);
    let duplicate = provider_grant_id_unseen("original", &["original"]);
    let distinct = provider_grant_id_unseen("original", &["other"]);
    proof {
        reveal_strlit("original");
        reveal_strlit("other");
    }
    assert((allowed <==> id@ != observed@) && first && !duplicate && distinct); // checks provider_grant_id_unseen_rule with check_grant_duplicate in bot_key_owner::normalized_provider_ids_require_nonzero_hex_and_unique_text
}

}
