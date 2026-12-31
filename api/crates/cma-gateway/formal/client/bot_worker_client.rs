use cma_gateway::bot_worker_rules::*;
use cma_gateway::provider_readback::{channel_credentials_match, rotation_readback, RotationReadback};
use vstd::prelude::*;

verus! {

pub fn check_bot_renewal(eligible: bool, now: u64, expiry: u64) {
    let computed = bot_renewal_due(eligible, now, Some(expiry));
    let edge = bot_renewal_due(true, 100, Some(259_300));
    let later = bot_renewal_due(true, 100, Some(259_301));
    let expired = bot_renewal_due(true, u64::MAX, Some(u64::MAX));
    let absent = bot_renewal_due(true, 100, None);
    let ghost exact = computed == (eligible && (expiry as int) - (now as int) <= 259_200);
    assert(exact && edge && !later && expired && !absent); // checks bot_renewal_rule with worker_cases::check_bot_renewal in bot_worker::scheduled_rotation_includes_the_three_day_boundary_and_requires_expiry
}

pub fn check_bot_recovery(conflict: bool, pending: bool, creating: bool) {
    let action = bot_recovery(conflict, pending, creating);
    let fenced = bot_recovery(true, false, true);
    let kept = bot_recovery(false, true, true);
    let cleanup = bot_recovery(false, false, true);
    let retry = bot_recovery(false, false, false);
    let ghost exact = (action is Preserve) == (conflict || pending);
    let ghost deferred = match cleanup {
        BotRecovery::CleanupCreation { step, defer_seconds } => step@ == "cleanup_pending"@ && defer_seconds == 120,
        _ => false,
    };
    let ghost repeats = match retry {
        BotRecovery::Retry { step } => step@ == "dependency_retry"@,
        _ => false,
    };
    assert(exact && (fenced is Preserve) && (kept is Preserve) && deferred && repeats); // checks bot_recovery_rule with worker_cases::check_bot_recovery in bot_worker::effect_store_failures::reservation_and_settlement_unknowns_never_start_compensating_effects
}

pub fn check_revoke_old_bot_key(id: &str) {
    let unknown = revoke_old_bot_key("unretained", Some("agent"), Some("route"), Some("active"));
    let agent = revoke_old_bot_key(id, Some(id), None, None);
    let route = revoke_old_bot_key(id, None, Some(id), None);
    let active = revoke_old_bot_key(id, None, None, Some(id));
    proof {
        reveal_strlit("unretained");
        reveal_strlit("agent");
        reveal_strlit("route");
        reveal_strlit("active");
    }
    assert(unknown && !agent && !route && !active); // checks revoke_old_bot_key_rule with worker_cases::check_revoke_old_bot_key in bot_worker::disabled_rotation::disabled_renewal_preserves_only_the_bound_key_until_enable_reconciles_it
}

pub fn check_earlier_route_expiry(agent: u64, route: u64) {
    let selected = earlier_route_expiry(agent, route);
    let earlier = earlier_route_expiry(120, 119);
    let tied = earlier_route_expiry(120, 120);
    let ghost exact = selected == (agent > route);
    assert(exact && earlier && !tied); // checks earlier_route_expiry_rule with worker_cases::check_earlier_route_expiry in bot_worker::minted_credentials_retain_the_first_expiring_key
}

pub fn check_replacement_generation(current: u64) {
    let value = replacement_generation(current);
    let top = replacement_generation(u64::MAX - 1);
    let exhausted = replacement_generation(u64::MAX);
    let ghost advanced = match value {
        Some(next) => next as int == current as int + 1,
        None => current == u64::MAX,
    };
    assert(advanced && top == Some(u64::MAX) && exhausted is None); // checks replacement_generation_rule with worker_cases::check_replacement_generation in bot_worker::rotation_recovers_lost_replies_without_revoking_retained_keys
}

pub fn check_reconcile_bot_route(delivery: bool, connection: bool) {
    let actual = reconcile_bot_route(delivery, connection);
    let relay = reconcile_bot_route(true, false);
    let connected = reconcile_bot_route(true, true);
    let disabled = reconcile_bot_route(false, false);
    assert((actual == (delivery && !connection)) && relay && !connected && !disabled); // checks reconcile_bot_route_rule with worker_cases::check_reconcile_bot_route in bot_worker::disabled_rotation::disabled_renewal_preserves_only_the_bound_key_until_enable_reconciles_it
}

pub fn check_created_channel(expected: &str, received: &str, same_keys: bool) {
    let actual = created_channel_matches(expected, received, same_keys);
    let exact = created_channel_matches("record", "record", true);
    let foreign = created_channel_matches("record", "foreign", true);
    let wrong_keys = created_channel_matches("record", "record", false);
    proof { reveal_strlit("record"); reveal_strlit("foreign"); }
    let ghost meaning = actual == (same_keys && expected@ == received@);
    assert(meaning && exact && !foreign && !wrong_keys); // checks created_channel_rule with worker_cases::check_created_channel in bot_worker::creation_refuses_foreign_channel_and_unrequested_attached_routes
}

pub fn check_created_routes(expected: &str, actual: &[String]) {
    let observed = created_routes_match(true, Some(expected), actual);
    let missing = created_routes_match(true, Some("route"), &[]);
    let empty = created_routes_match(true, None, &[]);
    let route = ["route".to_owned()];
    let exact = created_routes_match(true, Some("route"), &route);
    let wrong_keys = created_routes_match(false, Some("route"), &route);
    let ghost meaning = observed == (actual.len() == 1 && actual@[0]@ == expected@);
    assert(meaning && !missing && empty && exact && !wrong_keys); // checks created_routes_rule with worker_cases::check_created_routes in bot_worker::creation_refuses_foreign_channel_and_unrequested_attached_routes
}

pub fn check_channel_credentials(
    agent: Option<&str>, route: Option<&str>, observed_agent: &str, observed_route: &str,
) {
    let actual = channel_credentials_match(agent, route, observed_agent, observed_route);
    let current = channel_credentials_match(Some("agent"), Some("route"), "agent", "route");
    let connected = channel_credentials_match(Some("agent"), None, "agent", "");
    let other_agent = channel_credentials_match(Some("agent"), Some("route"), "Agent", "route");
    let other_route = channel_credentials_match(Some("agent"), Some("route"), "agent", "route ");
    let unexpected_route = channel_credentials_match(Some("agent"), None, "agent", "route");
    let missing_agent = channel_credentials_match(None, None, "", "");
    proof {
        reveal_strlit("agent");
        reveal_strlit("Agent");
        reveal_strlit("route");
        reveal_strlit("route ");
        reveal_strlit("");
    }
    let ghost correct_agent = match agent {
        Some(hash) => hash@ == observed_agent@,
        None => false,
    };
    let ghost correct_route = match route {
        Some(key) => key@ == observed_route@,
        None => observed_route@.len() == 0,
    };
    assert((actual == (correct_agent && correct_route)) && current && connected && !other_agent && !other_route && !unexpected_route && !missing_agent); // checks channel_credentials_rule with worker_cases::check_channel_credentials in bot_worker::channel_credential_readback_requires_exact_retained_fields
}


pub fn check_cleanup_route_key(mut discovered: Vec<String>, retained: Option<&str>) {
    let ghost before = discovered@;
    append_cleanup_route_key(&mut discovered, retained);
    let ghost after = discovered@;
    let ghost ordered = before.len() <= after.len()
        && (forall |index: int| 0 <= index < before.len() ==> after[index] == before[index]);
    let ghost exact = match retained {
        Some(key) if !(exists |index: int| 0 <= index < before.len() && before[index]@ == key@) =>
            after.len() == before.len() + 1 && after[before.len() as int]@ == key@,
        _ => after == before,
    };

    let mut keys = vec!["listed".to_owned()];
    append_cleanup_route_key(&mut keys, Some("retained"));
    let ghost appended = keys@.len() == 2 && keys@[0]@ == "listed"@ && keys@[1]@ == "retained"@;
    append_cleanup_route_key(&mut keys, Some("retained"));
    append_cleanup_route_key(&mut keys, None);
    proof { reveal_strlit("listed"); reveal_strlit("retained"); }
    let ghost kept = keys@.len() == 2 && keys@[0]@ == "listed"@ && keys@[1]@ == "retained"@;
    assert(ordered && exact && appended && kept); // checks cleanup_route_key_rule with worker_cases::check_cleanup_route_key in bot_worker::cleanup_sends_discovered_then_missing_retained_route_keys
}

pub fn check_rotation_readback(
    replacement: (Option<&str>, Option<&str>),
    retained: (Option<&str>, Option<&str>),
    observed_agent: &str,
    observed_route: &str,
) {
    let actual = rotation_readback(replacement, retained, observed_agent, observed_route);
    let credentials = (Some("agent"), Some("route"));
    let current_only = rotation_readback((None, None), credentials, "agent", "route");
    let replacement_only = rotation_readback(credentials, (None, None), "agent", "route");
    let both = rotation_readback(credentials, credentials, "agent", "route");
    let foreign = rotation_readback(credentials, credentials, "agent", "other-route");
    proof {
        reveal_strlit("route");
        reveal_strlit("other-route");
    }
    let ghost replacement_agent = match replacement.0 {
        Some(hash) => hash@ == observed_agent@,
        None => false,
    };
    let ghost replacement_route = match replacement.1 {
        Some(key) => key@ == observed_route@,
        None => observed_route@.len() == 0,
    };
    let ghost retained_agent = match retained.0 {
        Some(hash) => hash@ == observed_agent@,
        None => false,
    };
    let ghost retained_route = match retained.1 {
        Some(key) => key@ == observed_route@,
        None => observed_route@.len() == 0,
    };
    let ghost replacement_matches = replacement_agent && replacement_route;
    let ghost retained_matches = retained_agent && retained_route;
    let ghost exact = match actual {
        RotationReadback::FinishReplacement => replacement_matches,
        RotationReadback::ContinueFromRetained => !replacement_matches && retained_matches,
        RotationReadback::Foreign => !replacement_matches && !retained_matches,
    };
    assert(exact && both is FinishReplacement && replacement_only is FinishReplacement && current_only is ContinueFromRetained && foreign is Foreign); // checks rotation_readback_rule with worker_cases::check_rotation_readback in bot_worker::rotation_prefers_a_matching_replacement_and_refuses_a_foreign_channel
}

}
