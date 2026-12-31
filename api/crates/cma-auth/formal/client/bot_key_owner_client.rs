use cma_auth::bot_key_rules::provider_bot_owner_matches;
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

}
