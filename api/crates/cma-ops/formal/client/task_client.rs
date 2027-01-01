use cma_ops::*;
use vstd::prelude::*;

verus! {

pub fn check_scan_pages(pages: usize) {
    let next = next_scan_page(pages);
    if let Some(next) = next {
        assert(pages < 4096 && next <= 4096);
    }
    let first = next_scan_page(0);
    let last = next_scan_page(4095);
    let exhausted = next_scan_page(4096);
    assert(first == Some(1usize) && last == Some(4096usize) && exhausted is None); // checks scan_page_rule as scan-pages with check_scan_pages in scanner_refuses_the_page_after_4096_without_reading_it
}

pub fn check_page_size(count: usize) {
    let allowed = page_size_allowed(count);
    assert(allowed ==> count <= 20);
    let last = page_size_allowed(20);
    let oversized = page_size_allowed(21);
    assert(last && !oversized); // checks page_size_rule as page-size with check_page_size in orphan_page_checks_precede_every_catalog_write
}

pub fn check_continuation() {
    use vstd::laws_eq::obeys_deep_eq;
    use vstd::std_specs::hash::lemma_hash_set_insert_ensures_if_obeys_deep_eq;

    let mut history = scan_empty_history();
    let repeated_token = "r".to_owned();
    let ghost previous = history;
    let ghost inserted_token = repeated_token;
    let inserted = history.insert(repeated_token);
    proof {
        reveal(obeys_deep_eq);
        assert(obeys_deep_eq::<String>());
        lemma_hash_set_insert_ensures_if_obeys_deep_eq(&previous, &history, inserted_token, inserted);
        reveal_strlit("r");
        reveal_strlit("x");
        reveal_strlit("\u{85}");
        reveal_strlit("");
        reveal_with_fuel(vstd::utf8::encode_utf8, 2);
    }
    let fresh = continuation_allowed(&history, &"x".to_owned());
    let replayed = continuation_allowed(&history, &"r".to_owned());
    let control = continuation_allowed(&history, &"\u{85}".to_owned());
    let empty = continuation_allowed(&history, &"".to_owned());
    assert(fresh && !replayed && !control && !empty); // checks token_rule as continuation with check_continuation in orphan_tokens_bind_to_history_before_catalog_writes
}

pub fn check_effect_budget(remaining: Option<u128>, budget: u128) {
    let result = require_lease_budget(remaining, budget, 7u64);
    assert(result is Ok ==> remaining is Some);
    if let Some(available) = remaining {
        assert(result is Ok ==> available > budget);
    }
    let exact = require_lease_budget(Some(25_000_000_000), 25_000_000_000, 7u64);
    let plus_one = require_lease_budget(Some(25_000_000_001), 25_000_000_000, 8u64);
    let expired = require_lease_budget(None, 25_000_000_000, 9u64);
    assert(exact == Err(7u64) && plus_one == Ok(()) && expired == Err(9u64)); // checks effect_budget_rule as effect-budget with check_effect_budget in expiry_boundary::expiry_worker_checks_authority_before_each_effect
}

pub fn check_expiry_command(enabled: bool, provider: Option<u64>) {
    let action = expiry_command(enabled, provider);
    if let ExpiryCommand::Claim { provider: selected, admit_new } = action {
        assert(provider == Some(selected));
        assert(admit_new ==> enabled);
    }
    let idle = expiry_command(false, None::<u64>);
    let missing = expiry_command(true, None::<u64>);
    let recovery = expiry_command(false, Some(7u64));
    let admission = expiry_command(true, Some(9u64));
    assert(idle is Idle && missing is MissingProvider); // checks expiry_command_rule as expiry-command with check_expiry_command in expiry_boundary::expiry_worker_checks_authority_before_each_effect
    assert(recovery == ExpiryCommand::Claim { provider: 7u64, admit_new: false });
    assert(admission == ExpiryCommand::Claim { provider: 9u64, admit_new: true });
}

pub fn check_token_length(bytes: usize) {
    let allowed = token_length_allowed(bytes);
    assert(allowed ==> 1 <= bytes <= 4096);
    let empty = token_length_allowed(0);
    let largest = token_length_allowed(4096);
    let oversized = token_length_allowed(4097);
    assert(!empty && largest && !oversized); // checks token_length_rule as token-length with check_token_length in orphan_page_checks_precede_every_catalog_write
}

pub fn check_worker_registration(enabled: bool, provider: Option<u64>, deployment: &str, incarnation: u128) {
    let registration = worker_registration(enabled, provider, deployment, incarnation);
    assert(registration is Ready ==> (!enabled || provider is Some) && incarnation != 0);

    let both_missing = worker_registration(true, None::<u64>, "", 0);
    assert(both_missing is MissingProvider); // checks worker_registration_rule as worker-registration with check_worker_registration in expiry_boundary::registration_requires_the_provider_before_the_worker_identity
    let blank = worker_registration(true, Some(7u64), "\u{2003}", 1);
    let nil = worker_registration(false, None::<u64>, "worker", 0);
    let ready = worker_registration(false, None::<u64>, " worker ", 0x8000_0000_0000_0000_0000_0000_0000_0000);
    proof {
        reveal_strlit("\u{2003}");
        reveal_strlit(" worker ");
        assert(" worker "@[1] == 'w');
    }
    assert(blank is InvalidIncarnation && nil is InvalidIncarnation && ready is Ready);
}

pub fn check_index_batch(entries: usize) {
    let allowed = index_batch_allowed(entries);
    assert(allowed ==> entries > 0 && entries <= 64);
    let empty = index_batch_allowed(0);
    let full = index_batch_allowed(64);
    let oversized = index_batch_allowed(65);
    assert(!empty && full && !oversized); // checks index_batch_rule as index-batch with check_index_batch in mongo_boundary::index_read_kills_open_cursor_before_refusing_inventory
}

pub fn check_index_name(bytes: usize, control: bool) {
    let allowed = index_name_allowed(bytes, control);
    assert(allowed ==> !control && bytes > 0 && bytes <= 128);
    let full = index_name_allowed(128, false);
    let oversized = index_name_allowed(129, false);
    let control = index_name_allowed(1, true);
    let empty = index_name_allowed(0, false);
    assert(full && !oversized && !control && !empty); // checks index_name_rule as index-name with check_index_name in index_boundary::index_requires_one_ordered_full_match_and_a_bounded_name
}

pub fn check_catalog_collection(collections: &[&str], requested: &str) {
    let selected = catalog_scope_contains(collections, requested);
    assert(selected ==> collections@.len() > 0);
    let listed_scope: &[&str] = &["backups"];
    let empty_scope: &[&str] = &[];
    assert(listed_scope@.len() == 1 && listed_scope@[0]@ == "backups"@);
    assert(empty_scope@.len() == 0);
    let listed = catalog_scope_contains(listed_scope, "backups");
    let unlisted = catalog_scope_contains(empty_scope, "backups");
    assert(listed && !unlisted); // checks catalog_collection_rule as catalog-collection with check_catalog_collection in catalog_boundary::catalog_export_accepts_only_its_read_grants
}

pub fn check_catalog_action(collections: &[&str], collection: &str, action: &str) {
    let allowed = catalog_action_allowed(collections, collection, action);
    assert(allowed && collection@.len() > 0 ==> action@ == "find"@ || action@ == "listIndexes"@);
    proof {
        reveal_strlit("");
        reveal_strlit("backups");
        reveal_strlit("find");
        reveal_strlit("listCollections");
    }
    let read_scope: &[&str] = &["backups"];
    assert(read_scope@.len() == 1 && read_scope@[0]@ == "backups"@);
    let metadata = catalog_action_allowed(&[], "", "listCollections");
    let read = catalog_action_allowed(read_scope, "backups", "find");
    let refused = catalog_action_allowed(&[], "", "find");
    assert(metadata && read && !refused); // checks catalog_action_rule as catalog-action with check_catalog_action in catalog_boundary::catalog_export_accepts_only_its_read_grants
}

pub fn check_orphan_scan_source(enabled: bool, supplied: Option<u64>) {
    let selected = orphan_scan_source(enabled, supplied);
    assert(selected is Some ==> enabled && selected == supplied);
    let disabled = orphan_scan_source(false, Some(7u64));
    let ready = orphan_scan_source(true, Some(8u64));
    assert(disabled is None && ready == Some(8u64)); // checks orphan_scan_rule as orphan-scan-source with check_orphan_scan_source in expiry_boundary::expiry_worker_checks_authority_before_each_effect
}

pub fn check_backup_absence(absent: bool, refusal: u64) {
    let result = require_backup_absence(absent, refusal);
    assert(result is Ok ==> absent);
    let confirmed = require_backup_absence(true, 7u64);
    let present = require_backup_absence(false, 8u64);
    assert(confirmed == Ok(()) && present == Err(8u64)); // checks backup_absence_rule as backup-absence with check_backup_absence in expiry_boundary::expiry_worker_checks_authority_before_each_effect
}

pub fn check_closed_index_cursor(id: i64) {
    let closed = closed_index_cursor(id);
    assert(closed ==> id == 0);
    let empty = closed_index_cursor(0);
    let open = closed_index_cursor(1);
    let negative = closed_index_cursor(-1);
    assert(empty && !open && !negative); // checks closed_index_cursor_rule as closed-index-cursor with check_closed_index_cursor in mongo_boundary::index_read_kills_open_cursor_before_refusing_inventory
}

pub fn check_complete_index_options(second: bool, sparse: Option<bool>, hidden: Option<bool>, valid_unique: bool, unreviewed: bool) {
    let qualifies = complete_index_options(second, sparse, hidden, valid_unique, unreviewed);
    assert(qualifies ==> !second && !unreviewed && sparse == Some(false) && hidden == Some(false));
    let options = complete_index_options(false, Some(false), Some(false), true, false);
    let ambiguous = complete_index_options(true, Some(false), Some(false), true, false);
    let invalid_sparse = complete_index_options(false, None, Some(false), true, false);
    let unknown = complete_index_options(false, Some(false), Some(false), true, true);
    assert(options && !ambiguous && !invalid_sparse && !unknown); // checks complete_index_rule as complete-index with check_complete_index_options in index_boundary::index_requires_one_ordered_full_match_and_a_bounded_name
}

pub fn check_orphan_identity() {
    use vstd::laws_eq::obeys_deep_eq;
    use vstd::std_specs::hash::lemma_hash_set_insert_ensures_if_obeys_deep_eq;

    let empty = scan_empty_history();
    let mut seen = scan_empty_history();
    let token = "known".to_owned();
    let ghost previous = seen;
    let ghost inserted_token = token;
    let inserted = seen.insert(token);
    proof {
        reveal(obeys_deep_eq);
        assert(obeys_deep_eq::<String>());
        lemma_hash_set_insert_ensures_if_obeys_deep_eq(&previous, &seen, inserted_token, inserted);
        reveal_strlit("known");
    }
    let id = "known".to_owned();
    let new = orphan_identity_is_new(&empty, &empty, &id);
    let cross_page = orphan_identity_is_new(&seen, &empty, &id);
    let same_page = orphan_identity_is_new(&empty, &seen, &id);
    let both = orphan_identity_is_new(&seen, &seen, &id);
    assert(new && !cross_page && !same_page && !both); // checks orphan_identity_rule as orphan-identity with check_orphan_identity in orphan_page_checks_precede_every_catalog_write
}

pub fn check_catalog_grant(collection: bool) {
    let actions = catalog_grant_actions(collection);
    assert(actions.second is Some ==> collection && actions.first@ == "find"@);
    let grant = catalog_grant_actions(true);
    let metadata = catalog_grant_actions(false);
    assert(grant.first@ == "find"@ && metadata.first@ == "listCollections"@ && metadata.second is None); // checks catalog_grant_rule as catalog-grant with check_catalog_grant in catalog_boundary::catalog_export_accepts_only_its_read_grants
}

pub fn check_index_field(field: &str) {
    let allowed = index_field_allowed(field);
    assert(allowed ==> field@ != "partialFilterExpression"@);
    proof {
        reveal_strlit("partialFilterExpression");
        reveal_strlit("v");
        reveal_strlit("ns");
        reveal_strlit("name");
        reveal_strlit("key");
        reveal_strlit("unique");
        reveal_strlit("sparse");
        reveal_strlit("hidden");
        reveal_strlit("background");
    }
    let background = index_field_allowed("background");
    let partial = index_field_allowed("partialFilterExpression");
    assert(background && !partial); // checks index_field_rule as index-field with check_index_field in index_boundary::index_requires_one_ordered_full_match_and_a_bounded_name
}

pub fn check_restart_inventory(kind: InventoryErrorKind) {
    let reset = restart_inventory(kind);
    assert(reset ==> kind is Conflict || kind is Invalid);
    let conflict = restart_inventory(InventoryErrorKind::Conflict);
    let invalid = restart_inventory(InventoryErrorKind::Invalid);
    let transient = restart_inventory(InventoryErrorKind::Other);
    assert(conflict && invalid && !transient); // checks inventory_reset_rule as inventory-reset with check_restart_inventory in orphan_listing_failures_preserve_the_original_cursor_policy
}

} // verus!
