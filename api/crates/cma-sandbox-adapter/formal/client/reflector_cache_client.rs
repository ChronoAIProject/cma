use cma_sandbox_adapter::reflector_cache_policy::*;
use vstd::prelude::*;

verus! {

pub fn reflector_selection_requires_both_live_definitions() {
    let live = reflector_cache_live(false, false);
    let pool = reflector_cache_live(true, false);
    let template = reflector_cache_live(false, true);
    assert(live && !pool && !template); // checks reflector_cache_live_rule with reflector_cache::reflector_selection_requires_both_live_definitions in reflector_cache::reflector_cache_distinguishes_live_from_witnessed_absence
}

pub fn reflector_sync_requires_all_three_watches() {
    let all = reflector_cache_synced(true, true, true);
    let pool = reflector_cache_synced(false, true, true);
    let template = reflector_cache_synced(true, false, true);
    let policy = reflector_cache_synced(true, true, false);
    assert(all && !pool && !template && !policy); // checks reflector_cache_synced_rule with reflector_cache::reflector_sync_requires_all_three_watches in reflector_cache::reflector_cache_distinguishes_live_from_witnessed_absence
}

pub fn reflector_absence_requires_the_complete_watch() {
    let absent = reflector_cache_absence(true, false);
    let present = reflector_cache_absence(true, true);
    let unsynced = reflector_cache_absence(false, false);
    assert(absent && !present && !unsynced); // checks reflector_cache_absence_rule with reflector_cache::reflector_absence_requires_the_complete_watch in reflector_cache::reflector_cache_distinguishes_live_from_witnessed_absence
}

pub fn deleting_template_uid_is_optional_only_when_not_expected() {
    proof { reveal_strlit("original"); reveal_strlit("different"); }
    let exact = reflector_cache_deleting_uid(Some("original"), Some("original"));
    let foreign = reflector_cache_deleting_uid(Some("original"), Some("different"));
    let any = reflector_cache_deleting_uid(Some("original"), None);
    let absent = reflector_cache_deleting_uid(None, None);
    assert(exact && any && !foreign && !absent); // checks reflector_cache_deleting_uid_rule with reflector_cache::deleting_template_uid_is_optional_only_when_not_expected in reflector_cache::reflector_cache_distinguishes_live_from_witnessed_absence
}

pub fn witnessed_removal_needs_exact_uid_and_current_absence() {
    proof { reveal_strlit("original"); reveal_strlit("replacement"); }
    let exact = reflector_cache_removed_uid(false, Some("original"), Some("original"));
    let other = reflector_cache_removed_uid(false, Some("original"), Some("replacement"));
    let now_present = reflector_cache_removed_uid(true, Some("original"), Some("original"));
    let no_authority = reflector_cache_removed_uid(false, Some("original"), None);
    let no_witness = reflector_cache_removed_uid(false, None, Some("original"));
    assert(exact && !other && !now_present && !no_authority && !no_witness); // checks reflector_cache_removed_uid_rule with reflector_cache::witnessed_removal_needs_exact_uid_and_current_absence in reflector_cache::reflector_cache_distinguishes_live_from_witnessed_absence
}

pub fn warm_selection_requires_observed_replica_capacity() {
    let warm = reflector_cache_ready_spare(true, 1, 1);
    let cold = reflector_cache_ready_spare(true, 0, 1);
    let no_spare = reflector_cache_ready_spare(true, 1, 0);
    let unobserved = reflector_cache_ready_spare(false, 1, 1);
    assert(warm && !cold && !no_spare && !unobserved); // checks reflector_cache_ready_spare_rule with reflector_cache::warm_selection_requires_observed_replica_capacity in reflector_cache::warm_pool_requires_all_observed_replica_evidence
}

pub fn restart_destination_binds_each_kind_and_label() {
    proof { reveal_strlit("sandboxwarmpool"); reveal_strlit("sandboxtemplate"); reveal_strlit("networkpolicy"); }
    let pool = reflector_restart_destination(WatchKind::WarmPool);
    let template = reflector_restart_destination(WatchKind::Template);
    let netpol = reflector_restart_destination(WatchKind::NetworkPolicy);
    assert(pool.0 == 0 && pool.1@ == "sandboxwarmpool"@ && template.0 == 1 && template.1@ == "sandboxtemplate"@ && netpol.0 == 2 && netpol.1@ == "networkpolicy"@); // checks reflector_restart_destination_rule with reflector_cache::restart_destination_binds_each_kind_and_label in reflector_cache::reflector_sync_and_restart_routes_are_exact
}

pub fn cache_sync_distinguishes_unknown_miss_and_hit() {
    let unknown = reflector_synced_lookup(false, Some(7u8));
    let miss = reflector_synced_lookup(true, None::<u8>);
    let hit = reflector_synced_lookup(true, Some(7u8));
    assert(unknown.is_none() && miss == Some(None) && hit == Some(Some(7u8))); // checks reflector_synced_lookup_rule with reflector_cache::cache_sync_distinguishes_unknown_miss_and_hit in reflector_cache::reflector_sync_and_restart_routes_are_exact
}

}
