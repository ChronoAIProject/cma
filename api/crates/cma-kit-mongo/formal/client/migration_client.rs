use cma_kit_mongo::lease_field_allowed;
use cma_kit_mongo::{
    client_options::application_pool_limits,
    diagnostics::follow_window_contains,
    isolation::{exact_database_scope, index_operation_targets_admitted},
    migrations::{checksum_matches, next_fence_matches},
    abort_custody_admitted, completion_state, duration_bucket, effect_count_valid, existing_namespace,
    lease_record_admitted, migration_position, scoped_collection, single_authenticated_account,
    require_one_match, Receipt,
};

verus! {

pub fn check_migration_position(ids: &[&str], target: &str) {
    let actual = migration_position(ids, target);
    if let Some(index) = actual {
        assert(index < ids@.len());
        assert(ids@[index as int]@ == target@);
    }
    let ids: &[&str] = &["one", "two", "one"];
    assert(ids@.len() == 3 && ids@[0]@ == "one"@ && ids@[1]@ == "two"@
        && ids@[2]@ == "one"@);
    let found = migration_position(ids, "one");
    let missing = migration_position(&[], "one");
    assert(found == Some(0usize) && missing is None); // checks migration_position_rule as migration-position with check_migration_position in migration_contract::registry_and_history_match_exact_material
}

pub fn check_checksum_match() {
    proof { reveal_strlit("a"); reveal_strlit("A"); }
    let exact = checksum_matches("a", "a");
    let wrong = checksum_matches("a", "A");
    assert(exact && !wrong); // checks checksum_matches_rule as migration-checksum with check_checksum_match in migration_contract::registry_and_history_match_exact_material
}

pub fn check_completion_state() {
    let malformed = completion_state(None, Receipt::Text);
    let pending = completion_state(Some(false), Receipt::Missing);
    let complete = completion_state(Some(true), Receipt::Text);
    let missing = completion_state(Some(true), Receipt::Missing);
    let premature = completion_state(Some(false), Receipt::Text);
    assert(malformed == Err("migration completion malformed") && pending == Ok(false) && complete == Ok(true) && missing == Err("migration completion receipt missing or premature") && premature == missing); // checks completion_state_rule as migration-checkpoint with check_completion_state in migration_contract::manifest_requires_the_right_receipt_at_the_right_phase
}

pub fn check_successor() {
    let next = next_fence_matches(7, 8);
    let old = next_fence_matches(7, 7);
    let skipped = next_fence_matches(7, 9);
    let overflow = next_fence_matches(i64::MAX, i64::MIN);
    assert(next && !old && !skipped && !overflow); // checks next_fence_matches_rule as migration-fence with check_successor in migration_contract::takeover_requires_an_exact_successor_fence
}

pub fn check_renewal_result() {
    let none = require_one_match(0, 7u8);
    let one = require_one_match(1, 7u8);
    let many = require_one_match(2, 9u8);
    assert(none == Err(7u8) && one == Ok(()) && many == Err(9u8)); // checks require_one_match_rule as migration-renewal with check_renewal_result in migration_contract::renewal_requires_one_owned_row_with_an_unexpired_lease
}

pub fn check_effect_count() {
    let absent = effect_count_valid(true, None, 3);
    let running = effect_count_valid(false, None, 3);
    let last = effect_count_valid(true, Some(3), 3);
    let drift = effect_count_valid(true, Some(4), 3);
    assert(!absent && running && last && !drift); // checks effect_count_rule as migration-effect-count with check_effect_count in migration_contract::status_refuses_invalid_completion_counts
}

pub fn check_bootstrap_retry() {
    let exists = existing_namespace(Some(48));
    let other = existing_namespace(Some(49));
    let absent = existing_namespace(None);
    assert(exists && !other && !absent); // checks existing_namespace_rule as migration-bootstrap with check_bootstrap_retry in migration_contract::bootstrap_accepts_only_the_namespace_exists_command_error
}

pub fn check_database_scope() {
    proof { reveal_strlit("fixture"); reveal_strlit("foreign"); }
    let same = exact_database_scope(2, Some("fixture"), "fixture");
    let foreign = exact_database_scope(2, Some("foreign"), "fixture");
    let extra = exact_database_scope(3, Some("fixture"), "fixture");
    assert(same && !foreign && !extra); // checks exact_database_scope_rule as isolated-database with check_database_scope in migration_contract::isolation_refuses_foreign_or_malformed_resources
}

pub fn check_index_operation_targets(requested: &[&str], allowed: &[&str], excluded: &str) {
    let general = index_operation_targets_admitted(requested, allowed, excluded);
    assert(general ==> requested@.len() > 0);
    proof { reveal_strlit("rows"); reveal_strlit("ledger"); reveal_strlit("foreign"); }
    let allowed: &[&str] = &["rows", "ledger"];
    let valid: &[&str] = &["rows"];
    let trailing_foreign: &[&str] = &["rows", "foreign"];
    let trailing_excluded: &[&str] = &["rows", "ledger"];
    assert(allowed@.len() == 2 && allowed@[0]@ == "rows"@ && allowed@[1]@ == "ledger"@);
    assert(valid@.len() == 1 && valid@[0]@ == "rows"@);
    assert(trailing_foreign@.len() == 2 && trailing_foreign@[1]@ == "foreign"@);
    assert(trailing_excluded@.len() == 2 && trailing_excluded@[1]@ == "ledger"@);
    assert forall |i: int| 0 <= i < valid@.len() implies
        #[trigger] valid@[i]@ != "ledger"@
            && exists |j: int| 0 <= j < allowed@.len() && #[trigger] allowed@[j]@ == valid@[i]@
    by {
        assert(i == 0);
        assert(allowed@[0]@ == valid@[i]@);
        assert(exists |j: int| 0 <= j < allowed@.len() && #[trigger] allowed@[j]@ == valid@[i]@);
    }
    assert forall |j: int| 0 <= j < allowed@.len() implies
        #[trigger] allowed@[j]@ != trailing_foreign@[1]@
    by {
        assert(j == 0 || j == 1);
    }
    let admitted = index_operation_targets_admitted(valid, allowed, "ledger");
    let empty = index_operation_targets_admitted(&[], allowed, "ledger");
    let refused_foreign = index_operation_targets_admitted(trailing_foreign, allowed, "ledger");
    let refused_excluded = index_operation_targets_admitted(trailing_excluded, allowed, "ledger");
    assert(admitted && !empty && !refused_foreign && !refused_excluded); // checks index_operation_targets_rule as index-operation-targets with check_index_operation_targets in isolation::index_operation_targets_require_nonempty_allowed_collections
}

pub fn check_application_pool() {
    let defaults = application_pool_limits(None, None);
    let small = application_pool_limits(Some(12), None);
    let explicit = application_pool_limits(Some(4), Some(9));
    assert(defaults == (64u32, 24u32) && small == (12u32, 12u32) && explicit == (4u32, 9u32)); // checks application_pool_rule as driver-pool with check_application_pool in migration_contract::driver_pool_preserves_explicit_sizes
}

pub fn check_duration_bucket() {
    let below = duration_bucket(24_999_999);
    let boundary = duration_bucket(25_000_000);
    let next = duration_bucket(25_000_001);
    let tail = duration_bucket(5_000_000_001);
    assert(below == 3 && boundary == 3 && next == 4 && tail == 10); // checks duration_bucket_rule as diagnostic-bucket with check_duration_bucket in migration_contract::diagnostics_preserve_the_inclusive_time_edges
}

pub fn check_follow_window() {
    let disabled = follow_window_contains(0, 0);
    let last = follow_window_contains(25, 25);
    let expired = follow_window_contains(25, 26);
    assert(!disabled && last && !expired); // checks follow_window_rule as diagnostic-window with check_follow_window in migration_contract::diagnostics_preserve_the_inclusive_time_edges
}

}

verus! {

pub fn check_migration_lease_shape() {
    let valid = lease_record_admitted(Some(1), Some("lease"), Some(0), true, true, true);
    let negative = lease_record_admitted(Some(1), Some("lease"), Some(-1), true, true, true);
    let wrong_dates = lease_record_admitted(Some(1), Some("lease"), Some(0), true, false, true);
    let extra_field = lease_record_admitted(Some(1), Some("lease"), Some(0), true, true, false);
    assert(valid && !negative && !wrong_dates && !extra_field); // checks lease_record_rule as migration-lease-shape with check_migration_lease_shape in migration_contract::migration_preflight_refuses_invalid_lease_and_barrier_before_bootstrap
}

pub fn check_migration_abort_custody() {
    proof {
        reveal_strlit("pending");
        reveal_strlit("draining");
        reveal_strlit("settled");
        reveal_strlit("other");
    }
    let pending = abort_custody_admitted(Some((40, true)), Some(1), Some("pending"));
    let draining = abort_custody_admitted(Some((40, true)), Some(1), Some("draining"));
    let settled = abort_custody_admitted(Some((40, true)), Some(1), Some("settled"));
    let refusal = abort_custody_admitted(Some((40, true)), Some(1), Some("other"));
    let zero_fence = abort_custody_admitted(Some((40, true)), Some(0), Some("pending"));
    let too_short = abort_custody_admitted(Some((39, true)), Some(1), Some("pending"));
    let wrong_prefix = abort_custody_admitted(Some((40, false)), Some(1), Some("pending"));
    assert(pending && draining && settled && !refusal && !zero_fence && !too_short && !wrong_prefix); // checks abort_custody_rule as migration-abort-custody with check_migration_abort_custody in migration_contract::migration_preflight_refuses_invalid_lease_and_barrier_before_bootstrap
}

} // verus!

verus! {

pub fn check_single_authenticated_account(count: usize) {
    let actual = single_authenticated_account(count);
    let zero = single_authenticated_account(0);
    let one = single_authenticated_account(1);
    let two = single_authenticated_account(2);
    assert(actual == (count == 1) && !zero && one && !two); // checks authenticated_account_rule as isolated-account with check_single_authenticated_account in isolation::isolated_grants_project_only_admitted_collections
}

pub fn check_scoped_collection() {
    proof { reveal_strlit("fixture"); reveal_strlit("foreign"); }
    let rows = scoped_collection(2, Some("fixture"), "fixture", Some("rows"));
    let empty = scoped_collection(2, Some("fixture"), "fixture", Some(""));
    let foreign = scoped_collection(2, Some("foreign"), "fixture", Some("rows"));
    let extra = scoped_collection(3, Some("fixture"), "fixture", Some("rows"));
    let missing = scoped_collection(2, Some("fixture"), "fixture", None);
    assert(rows == Some("rows") && empty == Some("") && foreign is None && extra is None && missing is None); // checks scoped_collection_rule as isolated-collection with check_scoped_collection in isolation::isolated_grants_project_only_admitted_collections
}

} // verus!

use cma_kit_mongo::{claim_abort_registration, ordinary_barrier_allows, require_reconciliation_time};
use cma_kit_mongo::{completion_authority, completion_receipt, settlement_phase};

verus! {

pub fn check_settlement_phase(dispatched: bool) {
    let phase = settlement_phase(dispatched);
    let pending = settlement_phase(false);
    let draining = settlement_phase(true);
    assert(phase@ == (if dispatched { "draining"@ } else { "pending"@ }) && pending@ == "pending"@ && draining@ == "draining"@); // checks settlement_phase_rule as migration-settlement-phase with check_settlement_phase in migration_contract::settlement_checks_dispatch_and_preserves_the_failed_receipt
}

pub fn check_completion_authority() {
    proof { reveal_strlit("settled"); reveal_strlit("pending"); }
    let absent = completion_authority(None, None);
    let settled = completion_authority(None, Some(Some("settled")));
    let pending = completion_authority(None, Some(Some("pending")));
    let malformed = completion_authority(None, Some(None));
    let explicit = completion_authority(Some("draining"), Some(Some("pending")));
    assert(absent == Ok(None) && settled == Ok(None) && pending == Err("destructive index operation is unsettled; stop its client and reconcile server effects before reviewed forward recovery") && malformed == pending && explicit == Ok(Some("draining"))); // checks completion_authority_rule as migration-completion-authority with check_completion_authority in migration_contract::settlement_checks_dispatch_and_preserves_the_failed_receipt
}

pub fn check_completion_receipt() {
    let done = completion_receipt(Ok(7));
    let refused = completion_receipt(Err("declined"));
    assert(done.status@ == "completed"@ && done.changed == Some(7i64) && done.reason is None && refused.status@ == "failed"@ && refused.changed is None && refused.reason == Some("declined")); // checks completion_receipt_rule as migration-completion-receipt with check_completion_receipt in migration_contract::settlement_checks_dispatch_and_preserves_the_failed_receipt
}

} // verus!

verus! {

pub fn check_ordinary_barrier() {
    proof { reveal_strlit("settled"); reveal_strlit("pending"); reveal_strlit("draining"); }
    let absent = ordinary_barrier_allows(None);
    let settled = ordinary_barrier_allows(Some(Some("settled")));
    let pending = ordinary_barrier_allows(Some(Some("pending")));
    let draining = ordinary_barrier_allows(Some(Some("draining")));
    let malformed = ordinary_barrier_allows(Some(None));
    assert(absent && settled && !pending && !draining && !malformed); // checks ordinary_barrier_rule as migration-ordinary-barrier with check_ordinary_barrier in migration_contract::abort_claim_registers_only_the_exact_successor_in_its_transaction
}

pub fn check_abort_registration() {
    let ordinary = claim_abort_registration(None, 8);
    let successor = claim_abort_registration(Some(7), 8);
    let stale = claim_abort_registration(Some(6), 8);
    let wrap = claim_abort_registration(Some(i64::MAX), i64::MIN);
    assert(ordinary == Ok(false) && successor == Ok(true) && stale == Err("abort predecessor changed; reconcile before retry") && wrap == stale); // checks abort_registration_rule as migration-abort-registration with check_abort_registration in migration_contract::abort_claim_registers_only_the_exact_successor_in_its_transaction
}

} // verus!

verus! {

pub fn check_reconciliation_time(seconds: u32, increment: u32) {
    let observed = require_reconciliation_time(Some((seconds, increment)));
    let missing = require_reconciliation_time::<(u32, u32)>(None);
    assert(observed == Ok((seconds, increment)) && missing == Err("migration commit has no reconciliation time")); // checks reconciliation_time_rule as migration-reconciliation-time with check_reconciliation_time in migration_contract::uncertain_completion_reconciles_only_at_the_recorded_snapshot
}

} // verus!

use cma_kit_mongo::{abort_barrier_envelope_admitted, manifest_field_allowed, manifest_identity_admitted, read_attempt_outcome};

verus! {

pub fn check_manifest_field(field: &str) {
    proof {
        reveal_strlit("_id");
        reveal_strlit("schema");
        reveal_strlit("kind");
        reveal_strlit("migration");
        reveal_strlit("checksum");
        reveal_strlit("completed");
        reveal_strlit("completion_attempt");
        reveal_strlit("unexpected");
    }
    let allowed = manifest_field_allowed(field);
    let receipt = manifest_field_allowed("completion_attempt");
    let unexpected = manifest_field_allowed("unexpected");
    assert(allowed == (field@ == "_id"@ || field@ == "schema"@ || field@ == "kind"@ || field@ == "migration"@ || field@ == "checksum"@ || field@ == "completed"@ || field@ == "completion_attempt"@) && receipt && !unexpected); // checks manifest_field_rule as migration-manifest-field with check_manifest_field in migration_contract::manifest_checks_identity_and_shape_before_completion
}

pub fn check_manifest_identity(migration: &str, checksum: &str, only_manifest_fields: bool) {
    proof {
        reveal_strlit("first");
        reveal_strlit("second");
        reveal_strlit("digest");
        reveal_strlit("Digest");
    }
    let actual = manifest_identity_admitted(
        Some(1), Some("manifest"), Some(migration), Some(checksum),
        "first", "digest", only_manifest_fields,
    );
    let accepted = manifest_identity_admitted(
        Some(1), Some("manifest"), Some("first"), Some("digest"), "first", "digest", true,
    );
    let foreign = manifest_identity_admitted(
        Some(1), Some("manifest"), Some("second"), Some("digest"), "first", "digest", true,
    );
    let drift = manifest_identity_admitted(
        Some(1), Some("manifest"), Some("first"), Some("Digest"), "first", "digest", true,
    );
    let extra = manifest_identity_admitted(
        Some(1), Some("manifest"), Some("first"), Some("digest"), "first", "digest", false,
    );
    assert(actual == (migration@ == "first"@ && checksum@ == "digest"@ && only_manifest_fields) && accepted && !foreign && !drift && !extra); // checks manifest_identity_rule as migration-manifest-identity with check_manifest_identity in migration_contract::manifest_checks_identity_and_shape_before_completion
}

pub fn check_attempt_outcome(name: &str) {
    proof {
        reveal_strlit("running");
        reveal_strlit("completed");
        reveal_strlit("failed");
        reveal_strlit("Completed");
    }
    let actual = read_attempt_outcome(Some(name));
    let running = read_attempt_outcome(Some("running"));
    let completed = read_attempt_outcome(Some("completed"));
    let failed = read_attempt_outcome(Some("failed"));
    let malformed = read_attempt_outcome(None);
    let unknown = read_attempt_outcome(Some("Completed"));
    assert((actual is Ok) == (name@ == "running"@ || name@ == "completed"@ || name@ == "failed"@) && (actual is Ok ==> actual == Ok((name, name@ == "completed"@))) && running == Ok(("running", false)) && completed == Ok(("completed", true)) && failed == Ok(("failed", false)) && malformed == Err("migration outcome malformed") && unknown == Err("migration outcome unknown")); // checks attempt_outcome_rule as migration-attempt-outcome with check_attempt_outcome in migration_contract::status_classifies_attempt_outcomes_before_followup_reads
}

} // verus!

verus! {

pub fn check_lease_field(field: &str) {
    proof {
        reveal_strlit("_id");
        reveal_strlit("schema");
        reveal_strlit("kind");
        reveal_strlit("fence");
        reveal_strlit("holder");
        reveal_strlit("expires_at");
        reveal_strlit("acquired_at");
        reveal_strlit("completed");
    }
    let actual = lease_field_allowed(field);
    let acquisition = lease_field_allowed("acquired_at");
    let manifest_field = lease_field_allowed("completed");
    assert(actual == (field@ == "_id"@ || field@ == "schema"@ || field@ == "kind"@ || field@ == "fence"@ || field@ == "holder"@ || field@ == "expires_at"@ || field@ == "acquired_at"@) && acquisition && !manifest_field); // checks lease_field_rule as migration-lease-field with check_lease_field in migration_contract::migration_preflight_refuses_invalid_lease_and_barrier_before_bootstrap
}

pub fn check_abort_barrier_envelope(fields: usize, schema: Option<i64>) {
    proof {
        reveal_strlit("runner");
        reveal_strlit("destructive_ddl");
        reveal_strlit("index_abort");
        reveal_strlit("lease");
    }
    let actual = abort_barrier_envelope_admitted(fields, Some("destructive_ddl"), schema, Some("index_abort"));
    let exact = abort_barrier_envelope_admitted(8, Some("destructive_ddl"), Some(1), Some("index_abort"));
    let extended = abort_barrier_envelope_admitted(9, Some("destructive_ddl"), Some(1), Some("index_abort"));
    let wrong_key = abort_barrier_envelope_admitted(8, Some("runner"), Some(1), Some("index_abort"));
    let wrong_kind = abort_barrier_envelope_admitted(8, Some("destructive_ddl"), Some(1), Some("lease"));
    assert(actual == (fields == 8 && schema == Some(1i64)) && exact && !extended && !wrong_key && !wrong_kind); // checks abort_barrier_envelope_rule as migration-abort-envelope with check_abort_barrier_envelope in migration_contract::migration_preflight_refuses_invalid_lease_and_barrier_before_bootstrap
}

} // verus!
