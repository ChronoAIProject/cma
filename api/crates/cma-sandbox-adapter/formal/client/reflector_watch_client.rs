use cma_sandbox_adapter::reflector_watch_policy::*;
use vstd::prelude::*;

verus! {

pub fn reflector_evicts_only_for_a_new_name_at_capacity() {
    let fits = reflector_remove_evict(255, false);
    let at = reflector_remove_evict(256, false);
    let same = reflector_remove_evict(256, true);
    assert(!fits && at && !same); // checks reflector_remove_evict_rule with reflector_watch::reflector_evicts_only_for_a_new_name_at_capacity in reflector_watch::reflector_keeps_only_exact_witnessed_removals
}

pub fn reflector_delay_doubles_up_to_ten_seconds() {
    let first = reflector_backoff(250);
    let below = reflector_backoff(4_999);
    let exact = reflector_backoff(5_000);
    let bound = reflector_backoff(10_000);
    assert(first == 500 && below == 9_998 && exact == 10_000 && bound == 10_000); // checks reflector_backoff_rule with reflector_watch::reflector_delay_doubles_up_to_ten_seconds in reflector_watch::reflector_restart_rules_keep_exact_boundaries
}

pub fn reflector_relists_for_exactly_410() {
    let gone = reflector_resource_version_expired(410);
    let lower = reflector_resource_version_expired(409);
    let retry = reflector_resource_version_expired(429);
    assert(gone && !lower && !retry); // checks reflector_resource_version_expired_rule with reflector_watch::reflector_relists_for_exactly_410 in reflector_watch::reflector_restart_rules_keep_exact_boundaries
}

pub fn reflector_keeps_the_original_nonempty_bookmark() {
    proof { reveal_strlit("opaque"); reveal_strlit(""); }
    let nonempty = reflector_accept_watch_version(Some("opaque"));
    let empty = reflector_accept_watch_version(Some(""));
    let missing = reflector_accept_watch_version(None);
    assert(nonempty == Some("opaque") && empty.is_none() && missing.is_none()); // checks reflector_accept_watch_version_rule with reflector_watch::reflector_keeps_the_original_nonempty_bookmark in reflector_watch::reflector_restart_rules_keep_exact_boundaries
}

pub fn reflector_cache_requires_both_exact_scope_fields() {
    proof { reveal_strlit("namespace"); reveal_strlit("deployment"); reveal_strlit("other"); }
    let exact = reflector_pool_scope("namespace", "deployment", Some("namespace"), Some("deployment"));
    let foreign_namespace = reflector_pool_scope("namespace", "deployment", Some("other"), Some("deployment"));
    let foreign_deployment = reflector_pool_scope("namespace", "deployment", Some("namespace"), Some("other"));
    let missing = reflector_pool_scope("namespace", "deployment", None, None);
    assert(exact && !foreign_namespace && !foreign_deployment && !missing); // checks reflector_pool_scope_rule with reflector_watch::reflector_cache_requires_both_exact_scope_fields in reflector_watch::reflector_pool_scope_keeps_the_original_template
}

pub fn removal_witness_keeps_the_prior_uid_or_legacy_missing_uid() {
    let reappeared = reflector_removal(true, Some(Some(7u8)));
    let removed = reflector_removal(false, Some(Some(7u8)));
    let missing = reflector_removal(false, Some(None::<u8>));
    let unknown = reflector_removal(false, None::<Option<u8>>);
    assert(reappeared is Clear && matches!(removed, RemovalWitness::Record(7)) && missing is RecordMissingUid && unknown is Keep); // checks reflector_removal_rule with reflector_watch::removal_witness_keeps_the_prior_uid_or_legacy_missing_uid in reflector_watch::reflector_keeps_only_exact_witnessed_removals
}

}
