use cma_sandbox_ops::credential_owner_tokens::*;
use vstd::prelude::*;

verus! {
pub fn check_retained_owner_api_rule(authority: Option<&[u8]>) {
    let selected = retained_owner_api(authority);
    let ghost exact = match authority {
        Some(bytes) => bytes@.len() >= 10
            && (forall |i: int| 0 <= i < 10 ==> #[trigger] bytes@[i] == b"owner-api:"@[i]),
        None => false,
    };
    let original = retained_owner_api(Some(b"owner-api:"));
    let partial = retained_owner_api(Some(b"owner-api"));
    assert(selected == exact && original && !partial); // checks retained_owner_api_rule with credential_owner_tokens_client::check_retained_owner_api_rule in credential_material::owner_token_scope_uses_the_original_service_and_connection
}

pub fn check_retirement_service_replacement_rule(service: &str, selected: Option<(&str, &str)>) {
    let replacement = retirement_service_replacement(service, selected);
    let matching = retirement_service_replacement("selection", Some(("selection", "connection-id")));
    let other = retirement_service_replacement("secondary", Some(("selection", "connection-id")));
    let ghost expected = match selected {
        Some((name, id)) if service@ == name@ => Some(id),
        _ => None,
    };
    assert(replacement == expected && matching == Some("connection-id") && other.is_none()); // checks retirement_service_replacement_rule with credential_owner_tokens_client::check_retirement_service_replacement_rule in credential_material::owner_token_scope_uses_the_original_service_and_connection
}

pub fn check_retirement_scope_entry_rule(service: &[u8]) {
    let result = retirement_scope_entry(service);
    let concrete = retirement_scope_entry(b"scope");
    let empty = retirement_scope_entry(b"");
    assert(result.0 as int == service@.len() && result.1 == service && concrete.0 == 5 && concrete.1@ == b"scope"@ && empty.0 == 0); // checks retirement_scope_entry_rule with credential_owner_tokens_client::check_retirement_scope_entry_rule in credential_material::owner_token_scope_uses_the_original_service_and_connection
}

pub fn check_retirement_owner_for_baseline_rule<T>(available: bool, owner: T) {
    let ghost original = owner;
    let selected = retirement_owner_for_baseline(available, owner);
    let supported = retirement_owner_for_baseline(true, 83_u64);
    let disabled = retirement_owner_for_baseline(false, 37_u64);
    let ghost exact = if available { Some(original) } else { None };
    assert(selected == exact && supported == Some(83_u64) && disabled.is_none()); // checks retirement_owner_for_baseline_rule with credential_owner_tokens_client::check_retirement_owner_for_baseline_rule in credential_material::owner_token_scope_uses_the_original_service_and_connection
}
}
