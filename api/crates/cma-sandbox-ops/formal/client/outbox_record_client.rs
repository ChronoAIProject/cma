use cma_sandbox_domain::outbox_debt::DebtResource;
use cma_sandbox_ops::outbox_claim_metadata::outbox_claim_member_rule;
use cma_sandbox_ops::outbox_record_rules::*;
use cma_sandbox_ops::outbox_row_state_rules::OutboxRowClass;
use cma_types::{CompensationDebtKind, OutboxStatus};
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
pub fn check_mint_guard_payload(own: &DebtResource, workspace: &DebtResource)
    requires own is Sandbox, workspace is Workspace,
{
    proof { different_texts(); }
    let guard = mint_guard_payload(own, 1, "own", "own");
    let other_key = mint_guard_payload(own, 1, "other", "own");
    let more_fields = mint_guard_payload(own, 2, "own", "own");
    let child = mint_guard_payload(workspace, 1, "own", "own");
    assert(guard && !other_key && !more_fields && !child); // checks mint_guard_payload_rule with outbox_record_client::check_mint_guard_payload in outbox_record::a_mint_guard_stores_only_its_derived_key
}
pub fn check_mint_guard_identity(own: &DebtResource, workspace: &DebtResource)
    requires own is Sandbox, workspace is Workspace,
{
    proof { different_texts(); }
    let guard = mint_guard_identity(own, ("own", "own"), ("own", "own"));
    let other_debt = mint_guard_identity(own, ("other", "own"), ("own", "own"));
    let other_mint = mint_guard_identity(own, ("own", "own"), ("other", "own"));
    let child = mint_guard_identity(workspace, ("own", "own"), ("own", "own"));
    assert(guard && !other_debt && !other_mint && !child); // checks mint_guard_identity_rule with outbox_record_client::check_mint_guard_identity in outbox_record::both_keys_of_a_guard_come_from_its_origin
}
pub fn check_resource_is_sandbox(own: &DebtResource, workspace: &DebtResource, agent: &DebtResource)
    requires own is Sandbox, workspace is Workspace, agent is Agent,
{
    let sandbox = resource_is_sandbox(own);
    let first = resource_is_sandbox(workspace);
    let second = resource_is_sandbox(agent);
    assert(sandbox && !first && !second); // checks resource_is_sandbox_rule with outbox_record_client::check_resource_is_sandbox in outbox_record::only_a_sandbox_resource_is_a_sandbox
}
pub fn check_retirement_resource_kind(own: &DebtResource, workspace: &DebtResource, agent: &DebtResource)
    requires own is Sandbox, workspace is Workspace, agent is Agent,
{
    let first = retirement_resource_kind(own);
    let second = retirement_resource_kind(workspace);
    let third = retirement_resource_kind(agent);
    assert(first is Sandbox && second is Workspace && third is Agent); // checks retirement_resource_kind_rule with outbox_record_client::check_retirement_resource_kind in outbox_record::a_retirement_keeps_the_kind_of_its_resource
}
pub fn check_stored_resource(one: String, two: String, three: String, four: String) {
    proof {
        reveal_strlit("sandbox"); reveal_strlit("workspace"); reveal_strlit("agent"); reveal_strlit("home");
        assert("sandbox"@.len() == 7 && "workspace"@.len() == 9 && "agent"@.len() == 5 && "home"@.len() == 4);
    }
    let sandbox = stored_resource("sandbox", one);
    let workspace = stored_resource("workspace", two);
    let agent = stored_resource("agent", three);
    let other = stored_resource("home", four);
    assert(sandbox matches Some(DebtResource::Sandbox(id)) && id.0@ == one@);
    assert(agent matches Some(DebtResource::Agent(id)) && id.0@ == three@ && other is None);
    assert(workspace matches Some(DebtResource::Workspace(id)) && id.0@ == two@); // checks stored_resource_rule with outbox_record_client::check_stored_resource in outbox_record::a_stored_resource_is_read_back_under_its_tag
}
pub fn check_stored_debt_kind() {
    proof {
        reveal_strlit("credential_revoke"); reveal_strlit("channel_unbind"); reveal_strlit("home_storage_release"); reveal_strlit("pool_claim_cleanup"); reveal_strlit("other");
        assert("credential_revoke"@.len() == 17 && "channel_unbind"@.len() == 14 && "home_storage_release"@.len() == 20 && "pool_claim_cleanup"@.len() == 18 && "other"@.len() == 5);
    }
    let credential = stored_debt_kind("credential_revoke");
    let channel = stored_debt_kind("channel_unbind");
    let home = stored_debt_kind("home_storage_release");
    let pool = stored_debt_kind("pool_claim_cleanup");
    let other = stored_debt_kind("other");
    assert(credential == Some(CompensationDebtKind::CredentialRevoke) && channel == Some(CompensationDebtKind::ChannelUnbind) && home == Some(CompensationDebtKind::HomeStorageRelease) && pool == Some(CompensationDebtKind::PoolClaimCleanup) && other is None); // checks stored_debt_kind_rule with outbox_record_client::check_stored_debt_kind in outbox_record::each_debt_kind_is_read_back_from_its_label
}
pub fn check_debt_phase() {
    let guard = debt_phase(OutboxStatus::GuardPending);
    let pending = debt_phase(OutboxStatus::Pending);
    let settled = debt_phase(OutboxStatus::Settled);
    let dead = debt_phase(OutboxStatus::DeadLetter);
    assert(guard is GuardPending && pending is Pending && settled is Settled && dead is DeadLetter); // checks debt_phase_rule with outbox_record_client::check_debt_phase in outbox_record::each_status_and_row_class_keeps_its_meaning
}
pub fn check_debt_class() {
    let guard = debt_class(OutboxRowClass::MintGuard);
    let credential = debt_class(OutboxRowClass::CredentialRevoke);
    let pool = debt_class(OutboxRowClass::PoolClaimCleanup);
    let other = debt_class(OutboxRowClass::Other);
    assert(guard is MintGuard && credential is CredentialRevoke && pool is PoolClaimCleanup && other is Other); // checks debt_class_rule with outbox_record_client::check_debt_class in outbox_record::each_status_and_row_class_keeps_its_meaning
}
pub fn check_recorded_in_any() {
    let none = recorded_in_any(false, false, false);
    let first = recorded_in_any(true, false, false);
    let second = recorded_in_any(false, true, false);
    let third = recorded_in_any(false, false, true);
    assert(!none && first && second && third); // checks recorded_in_any_rule with outbox_record_client::check_recorded_in_any in outbox_record::one_of_three_places_is_enough
}
pub fn check_repeated_identity() {
    proof { different_texts(); }
    let (own, other, absent, damaged) = (RecordedText::Text("own"), RecordedText::Text("other"), RecordedText::Absent, RecordedText::Damaged);
    let same = repeated_identity(own, absent, own);
    let ends = repeated_identity(own, absent, other);
    let later = repeated_identity(absent, own, other);
    let sooner = repeated_identity(own, other, damaged);
    let unread = repeated_identity(own, own, damaged);
    assert(same is Agreed && ends is Different && later is Different && sooner is Different && unread is Damaged); // checks repeated_identity_rule with outbox_record_client::check_repeated_identity in outbox_record::every_copy_of_an_identity_agrees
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
