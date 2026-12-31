use cma_core_store::credential_issuance::rules::*;
use cma_core_store::credential_issuance::IssuanceState;
use vstd::prelude::*;

verus! {

fn check_credential_issuance_record() {
    let prepared = IssuanceRecord {
        operation_valid: true,
        generation: 1,
        holder_named: true,
        fence: 1,
        evidence: IssuanceEvidence::Prepared { provider: true, request: true },
        state: IssuanceState::Accepted,
        granted_at_ms: Some(1),
        created_valid: true,
        next_check_valid: true,
    };
    let accepted = credential_issuance_usable(prepared);
    let unnamed = credential_issuance_usable(IssuanceRecord { holder_named: false, ..prepared });
    let ungranted = credential_issuance_usable(IssuanceRecord { granted_at_ms: Some(0), ..prepared });
    let unobserved = credential_issuance_usable(IssuanceRecord {
        evidence: IssuanceEvidence::LegacyUnobserved, state: IssuanceState::Unknown, granted_at_ms: None, ..prepared
    });
    let settled = credential_issuance_usable(IssuanceRecord {
        evidence: IssuanceEvidence::LegacyUnobserved, granted_at_ms: None, ..prepared
    });
    assert(accepted && !unnamed && !ungranted && unobserved && !settled); // checks credential_issuance_record_rule with check_credential_issuance_record in credential_issuance::only_a_complete_issuance_is_usable
}

fn check_credential_issuance_row() {
    proof! { reveal_strlit("sbx_one"); reveal_strlit("sbx_two"); }
    let own = credential_issuance_row_matches(Some(1), Some("sbx_one"), "sbx_one");
    let foreign = credential_issuance_row_matches(Some(1), Some("sbx_two"), "sbx_one");
    let newer = credential_issuance_row_matches(Some(2), Some("sbx_one"), "sbx_one");
    let unnamed = credential_issuance_row_matches(Some(1), None, "sbx_one");
    assert("sbx_one"@[4] != "sbx_two"@[4]);
    assert(own && !foreign && !newer && !unnamed); // checks credential_issuance_row_rule with check_credential_issuance_row in credential_issuance::a_row_must_have_the_known_schema_and_its_own_sandbox
}

fn check_credential_issuance_presence() {
    let stored = credential_issuance_presence(true, None);
    let open = credential_issuance_presence(false, None);
    let never = credential_issuance_presence(false, Some(false));
    let lost = credential_issuance_presence(false, Some(true));
    assert(stored == IssuancePresence::Stored && open == IssuancePresence::CheckMarker && never == IssuancePresence::NeverIssued && lost == IssuancePresence::Lost); // checks credential_issuance_presence_rule with check_credential_issuance_presence in credential_issuance::a_missing_issuance_behind_a_marker_is_lost
}

fn check_credential_issuance_receipt() {
    let matching = credential_issuance_receipt_accepted(IssuanceState::Unknown, Some(true));
    let foreign = credential_issuance_receipt_accepted(IssuanceState::Unknown, Some(false));
    let unobserved = credential_issuance_receipt_accepted(IssuanceState::Unknown, None);
    let settled = credential_issuance_receipt_accepted(IssuanceState::Accepted, Some(true));
    assert(matching && !foreign && !unobserved && !settled); // checks credential_issuance_receipt_rule with check_credential_issuance_receipt in credential_issuance::a_receipt_must_match_an_unresolved_request
}

fn check_legacy_issuance_promotion() {
    let leased = LegacyIssuancePromotion { had_protocol: false, has_protocol: true, leased: true, attempts: 0, managed: true };
    let claimed = legacy_issuance_promoted(leased);
    let tried = legacy_issuance_promoted(LegacyIssuancePromotion { leased: false, attempts: 1, ..leased });
    let untouched = legacy_issuance_promoted(LegacyIssuancePromotion { leased: false, ..leased });
    let provided = legacy_issuance_promoted(LegacyIssuancePromotion { managed: false, ..leased });
    let earlier = legacy_issuance_promoted(LegacyIssuancePromotion { had_protocol: true, ..leased });
    assert(claimed && tried && !untouched && !provided && !earlier); // checks legacy_issuance_promotion_rule with check_legacy_issuance_promotion in credential_issuance::only_started_managed_work_is_preserved
}

fn check_legacy_issuance_lineage() {
    proof! { reveal_strlit("a"); reveal_strlit("b"); }
    let same = legacy_issuance_same_lineage("a", "b", "a", "b");
    let sandbox = legacy_issuance_same_lineage("a", "b", "b", "b");
    let owner = legacy_issuance_same_lineage("a", "b", "a", "a");
    assert("a"@[0] != "b"@[0]);
    assert(same && !sandbox && !owner); // checks legacy_issuance_lineage_rule with check_legacy_issuance_lineage in credential_issuance::a_lineage_is_one_sandbox_and_one_owner
}

fn check_legacy_issuance_mint() {
    proof! {
        reveal_strlit("mint_initial_credential");
        reveal_strlit("mint_rotated_credential");
        reveal_strlit("run_lifecycle_operation");
        reveal_strlit("revive");
        reveal_strlit("credential_delivery");
        reveal_strlit("publish_active");
    }
    let initial = legacy_issuance_may_have_minted(Some("mint_initial_credential"), None, None, false);
    let revive = legacy_issuance_may_have_minted(Some("run_lifecycle_operation"), Some("revive"), Some("credential_delivery"), true);
    let unneeded = legacy_issuance_may_have_minted(Some("run_lifecycle_operation"), Some("revive"), Some("credential_delivery"), false);
    let published = legacy_issuance_may_have_minted(Some("run_lifecycle_operation"), Some("revive"), Some("publish_active"), true);
    let unnamed = legacy_issuance_may_have_minted(None, Some("revive"), Some("credential_delivery"), true);
    assert("run_lifecycle_operation"@[0] != "mint_initial_credential"@[0]);
    assert("run_lifecycle_operation"@[0] != "mint_rotated_credential"@[0]);
    assert("publish_active"@[0] != "credential_delivery"@[0]);
    assert(initial && revive && !unneeded && !published && !unnamed); // checks legacy_issuance_mint_rule with check_legacy_issuance_mint in credential_issuance::only_a_step_that_could_send_a_mint_is_kept
}

fn check_legacy_issuance_marker(matched: u64) {
    let marked = legacy_issuance_marked(matched);
    assert(marked == (matched == 1)); // checks legacy_issuance_marker_rule with check_legacy_issuance_marker in credential_issuance::exactly_one_sandbox_is_marked
}

}
