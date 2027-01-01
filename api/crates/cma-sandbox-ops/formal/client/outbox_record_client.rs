use cma_sandbox_ops::outbox_claim_metadata::outbox_claim_member_rule;
use cma_sandbox_ops::outbox_record_rules::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
proof fn different_texts()
    ensures "other"@ != "own"@
{
    reveal_strlit("other");
    reveal_strlit("own");
    assert("other"@.len() != "own"@.len());
}
pub fn check_original_home_dispatch(operation: &str) {
    proof { different_texts(); }
    let own = HomeRequestFacts { valid: true, scoped: true, native: false, sandbox: "own" };
    let kept = original_home_dispatch(own, "own", (4, operation), (4, operation), 1);
    let earlier = original_home_dispatch(own, "own", (3, "other"), (4, "own"), 1);
    let foreign = original_home_dispatch(own, "other", (4, operation), (4, operation), 1);
    let taken_over = original_home_dispatch(own, "own", (4, "other"), (4, "own"), 1);
    let native = original_home_dispatch(HomeRequestFacts { native: true, ..own }, "own", (4, operation), (4, operation), 1);
    assert(kept && earlier && !foreign && !taken_over && !native); // checks original_home_dispatch_rule with outbox_record_client::check_original_home_dispatch in outbox_record::only_the_original_dispatch_of_the_own_sandbox_counts
}
pub fn check_confirmed_home_target(name: &str, uid: &str) {
    proof { different_texts(); }
    let native = ConfirmedHomeEvidence::Native { valid: true, member: Some(name), member_uid: uid };
    let ordinary = ConfirmedHomeEvidence::Ordinary { reference: name, generation: uid };
    let first = confirmed_home_target("own", "own", true, (name, uid), native);
    let second = confirmed_home_target("own", "own", true, (name, uid), ordinary);
    let foreign = confirmed_home_target("other", "own", true, (name, uid), ordinary);
    let replaced = confirmed_home_target("own", "own", true, ("own", "own"), ConfirmedHomeEvidence::Ordinary { reference: "own", generation: "other" });
    let nameless = confirmed_home_target("own", "own", true, (name, uid), ConfirmedHomeEvidence::Native { valid: true, member: None, member_uid: uid });
    assert(first && second && !foreign && !replaced && !nameless); // checks confirmed_home_target_rule with outbox_record_client::check_confirmed_home_target in outbox_record::a_confirmed_home_names_its_recorded_allocation
}
pub fn check_home_reservation_target() {
    proof { different_texts(); }
    let unclaimed = home_reservation_target("own", "own", true, None);
    let claimed = home_reservation_target("own", "own", true, Some(true));
    let broken = home_reservation_target("own", "own", true, Some(false));
    let foreign = home_reservation_target("other", "own", true, None);
    assert(unclaimed && claimed && !broken && !foreign); // checks home_reservation_target_rule with outbox_record_client::check_home_reservation_target in outbox_record::a_reservation_belongs_to_its_sandbox
}
pub fn check_home_reservation_finality(evidence_id: &str)
    requires evidence_id.spec_bytes().len() <= 256
{
    let finished = home_reservation_finality(evidence_id, true, Some(true), true);
    let shrunk = home_reservation_finality(evidence_id, true, Some(true), false);
    let broken = home_reservation_finality(evidence_id, true, Some(false), true);
    assert(finished && !shrunk && !broken); // checks home_reservation_finality_rule with outbox_record_client::check_home_reservation_finality in outbox_record::a_reservation_ends_only_by_extending_its_cleanup
}
pub fn check_home_target_finality(evidence_id: &str)
    requires evidence_id.spec_bytes().len() <= 256
{
    proof { different_texts(); }
    let deleted = HomeProof::Dispatched { valid: true, original: true, operation: "own", receipt_id: Some(evidence_id) };
    let own = home_target_finality(true, evidence_id, true, "own", deleted);
    let other_debt = home_target_finality(true, evidence_id, true, "other", deleted);
    let no_receipt = home_target_finality(true, evidence_id, true, "own", HomeProof::Dispatched { valid: true, original: true, operation: "own", receipt_id: None });
    let other_target = home_target_finality(false, evidence_id, true, "own", HomeProof::Confirmed);
    let other_kind = home_target_finality(true, evidence_id, true, "own", HomeProof::Mismatched);
    assert(own && !other_debt && !no_receipt && !other_target && !other_kind); // checks home_target_finality_rule with outbox_record_client::check_home_target_finality in outbox_record::a_home_of_a_group_ends_only_with_its_own_proof
}
pub fn check_mint_guard_payload() {
    proof { different_texts(); }
    let guard = mint_guard_payload(true, 1, "own", "own");
    let other_key = mint_guard_payload(true, 1, "other", "own");
    let more_fields = mint_guard_payload(true, 2, "own", "own");
    let child = mint_guard_payload(false, 1, "own", "own");
    assert(guard && !other_key && !more_fields && !child); // checks mint_guard_payload_rule with outbox_record_client::check_mint_guard_payload in outbox_record::a_mint_guard_stores_only_its_derived_key
}
pub fn check_mint_guard_identity() {
    proof { different_texts(); }
    let guard = mint_guard_identity(true, ("own", "own"), ("own", "own"));
    let other_debt = mint_guard_identity(true, ("other", "own"), ("own", "own"));
    let other_mint = mint_guard_identity(true, ("own", "own"), ("other", "own"));
    assert(guard && !other_debt && !other_mint); // checks mint_guard_identity_rule with outbox_record_client::check_mint_guard_identity in outbox_record::both_keys_of_a_guard_come_from_its_origin
}
pub fn check_historical_home_recorded() {
    let nothing = historical_home_recorded(false, false, false);
    let reserved = historical_home_recorded(false, false, true);
    let running = historical_home_recorded(false, true, false);
    assert(!nothing && reserved && running); // checks historical_home_recorded_rule with outbox_record_client::check_historical_home_recorded in outbox_record::a_migrated_home_needs_one_recorded_allocation
}
pub fn check_historical_generation() {
    let none = historical_generation(0);
    let first = historical_generation(1);
    let negative = historical_generation(-1);
    assert(!none && first && !negative); // checks historical_generation_rule with outbox_record_client::check_historical_generation in outbox_record::a_recorded_generation_starts_at_one
}
pub fn check_historical_field_recorded() {
    let stored = historical_field_recorded(true, false, true);
    let empty_scope = historical_field_recorded(true, true, true);
    let scope = historical_field_recorded(true, true, false);
    let absent = historical_field_recorded(false, false, false);
    assert(stored && !empty_scope && scope && !absent); // checks historical_field_recorded_rule with outbox_record_client::check_historical_field_recorded in outbox_record::only_an_empty_scope_counts_as_absent
}
pub fn check_historical_home_is_complete() {
    let reference = historical_home_is_complete(false, false, false, false);
    let pool = historical_home_is_complete(false, false, true, false);
    let authority = historical_home_is_complete(false, false, false, true);
    assert(!reference && pool && authority); // checks historical_home_is_complete_rule with outbox_record_client::check_historical_home_is_complete in outbox_record::any_full_evidence_asks_for_the_complete_check
}
pub fn check_reference_only_receipt() {
    let reference = reference_only_receipt(false, false, false);
    let native = reference_only_receipt(true, false, false);
    let authority = reference_only_receipt(false, false, true);
    assert(reference && !native && !authority); // checks reference_only_receipt_rule with outbox_record_client::check_reference_only_receipt in outbox_record::only_an_ordinary_bare_receipt_skips_the_check
}
pub fn check_historical_pool_identity(generation: u64)
    requires generation > 0
{
    let bare = HistoricalPool { home: true, policy: true, generation, cleanup: None, claim: None, cleanup_claim: None, claims_agree: None };
    let recorded = historical_pool_identity(bare);
    let unstarted = historical_pool_identity(HistoricalPool { generation: 0, ..bare });
    let other_claim = historical_pool_identity(HistoricalPool { claims_agree: Some(false), ..bare });
    let other_cleanup = historical_pool_identity(HistoricalPool { cleanup: Some(false), ..bare });
    let broken_claim = historical_pool_identity(HistoricalPool { claim: Some((true, false)), ..bare });
    assert(recorded && !unstarted && !other_claim && !other_cleanup && !broken_claim); // checks historical_pool_identity_rule with outbox_record_client::check_historical_pool_identity in outbox_record::a_recorded_pool_contradicts_nothing
}
pub fn check_historical_receipt_claims() {
    let unclaimed = historical_receipt_claims(true, None, None);
    let other_request = historical_receipt_claims(false, None, None);
    let other_cleanup = historical_receipt_claims(true, Some(true), Some(false));
    assert(unclaimed && !other_request && !other_cleanup); // checks historical_receipt_claims_rule with outbox_record_client::check_historical_receipt_claims in outbox_record::every_recorded_claim_is_the_receipts_claim
}
pub fn check_same_generation(requested: i64)
    requires requested < 100
{
    let same = same_generation(requested, requested);
    let later = same_generation(requested + 1, requested);
    assert(same && !later); // checks same_generation_rule with outbox_record_client::check_same_generation in outbox_record::a_runtime_keeps_the_requested_generation
}
pub fn check_native_origin_is_valid() {
    let valid = native_origin_is_valid(true, true, true);
    let no_claim = native_origin_is_valid(false, true, true);
    let no_attachment = native_origin_is_valid(true, true, false);
    assert(valid && !no_claim && !no_attachment); // checks native_origin_is_valid_rule with outbox_record_client::check_native_origin_is_valid in outbox_record::a_native_origin_needs_all_three_answers
}
pub fn check_identities_valid(named: &str, malformed: &str)
    requires
        outbox_claim_member_rule(named, true),
        outbox_claim_member_rule(malformed, false),
{
    let named_only = [named];
    let malformed_only = [malformed];
    let malformed_last = [named, malformed];
    let first = identities_valid(&named_only);
    let second = identities_valid(&malformed_only);
    let third = identities_valid(&malformed_last);
    proof {
        assert(named_only@[0] == named);
        assert(malformed_only@[0] == malformed);
        assert(malformed_last@[1] == malformed);
    }
    assert(first && !second && !third); // checks identities_valid_rule with outbox_record_client::check_identities_valid in outbox_record::one_malformed_identity_refuses_the_record
}
pub fn check_home_group_finality() {
    let every = [true, true];
    let last_open = [true, false];
    let none: [bool; 0] = [];
    let closed = home_group_finality(2, &every);
    let missing = home_group_finality(3, &every);
    let open = home_group_finality(2, &last_open);
    let empty = home_group_finality(0, &none);
    proof { assert(!last_open@[1]); }
    assert(closed && !missing && !open && !empty); // checks home_group_finality_rule with outbox_record_client::check_home_group_finality in outbox_record::a_group_needs_one_final_proof_for_each_home
}
pub fn check_not_refused() {
    let absent = not_refused(None);
    let agreed = not_refused(Some(true));
    let refused = not_refused(Some(false));
    assert(absent && agreed && !refused); // checks not_refused_rule with outbox_record_client::check_not_refused in outbox_record::an_absent_comparison_refuses_nothing
}
}
