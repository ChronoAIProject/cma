use cma_sandbox_domain::binding::profile::{
    effective_binding_queue_lifetime, retained_configuration_digest, valid_queue_lifetime,
    SessionAffinity,
};
use vstd::prelude::*;

verus! {

pub fn check_binding_default_affinity(affinity: SessionAffinity) {
    let default = affinity.is_default();
    assert(default ==> affinity is Conversation); // checks binding_default_affinity_rule with binding_profile_client::check_binding_default_affinity in binding_profile::retained_profile_helpers_keep_exact_default_and_limits
    let conversation = SessionAffinity::Conversation.is_default();
    let sender = SessionAffinity::SourceUser.is_default();
    assert(conversation && !sender);
}

pub fn check_binding_queue_lifetime(value: Option<u32>) {
    let allowed = valid_queue_lifetime(value);
    assert(allowed && value is Some ==> 1 <= value->0 <= 86400); // checks binding_queue_lifetime_rule with binding_profile_client::check_binding_queue_lifetime in binding_profile::retained_profile_helpers_keep_exact_default_and_limits
    let max = valid_queue_lifetime(Some(86400));
    let excessive = valid_queue_lifetime(Some(86401));
    let unset = valid_queue_lifetime(None);
    assert(max && unset && !excessive);
}

pub fn check_binding_effective_queue(value: u32) {
    let retained = effective_binding_queue_lifetime(Some(value));
    assert(retained == value); // checks binding_effective_queue_rule with binding_profile_client::check_binding_effective_queue in binding_profile::retained_profile_helpers_keep_exact_default_and_limits
    let inherited = effective_binding_queue_lifetime(None);
    let zero = effective_binding_queue_lifetime(Some(0));
    assert(inherited == 300 && zero == 0);
}

pub fn check_binding_configuration_digest(new: &str, old: &str) {
    let used = retained_configuration_digest(Some(new), old);
    assert(used@ == new@); // checks binding_configuration_digest_rule with binding_profile_client::check_binding_configuration_digest in binding_profile::retained_profile_helpers_keep_exact_default_and_limits
    let historical = retained_configuration_digest(None, "legacy");
    let explicit = retained_configuration_digest(Some(""), "legacy");
    assert(historical@ == "legacy"@ && explicit@ == ""@);
}

}
