use cma_core_store::sandbox_transactions::operation_claim_rules::LostIssuance;
use cma_core_store::sandbox_transactions::operator_retirement_rules::CredentialOwner;
use cma_core_store::sandbox_transactions::takeover_guards::rules::{
    debt_settles_mint, first_credential_is_open, guard_waits_for_mint, is_positive, is_text, issuer_held_the_operation, mint_records_agree, unanswered_mint,
    no_credential_was_stored, one_comparison, sandbox_names_guard, settlement_is_complete, DebtIdentity, DebtSettlement,
    FirstCredential, LostMint, MintDebt, MintGuard, MintIssuer, MintState, SettledWork,
};
use vstd::prelude::*;

verus! {
    pub fn only_a_first_managed_key_can_be_lost(own: &str, other: &str, key: &u64)
        requires own@ != other@,
    {
        let first = FirstCredential::<u64, u64> { sandbox: own, claimed_sandbox: own, owner: CredentialOwner::Managed, generation: 0, current: None, pending: None };
        let open = first_credential_is_open(&first);
        let connected = first_credential_is_open(&FirstCredential { owner: CredentialOwner::ManagedConnection, ..first });
        let foreign = first_credential_is_open(&FirstCredential { claimed_sandbox: other, ..first });
        let provided = first_credential_is_open(&FirstCredential { owner: CredentialOwner::Provided, ..first });
        let bound = first_credential_is_open(&FirstCredential { owner: CredentialOwner::Binding, ..first });
        let rotated = first_credential_is_open(&FirstCredential { generation: 1, ..first });
        let issued = first_credential_is_open(&FirstCredential { current: Some(key), ..first });
        let pending = first_credential_is_open(&FirstCredential { pending: Some(key), ..first });
        assert(open && connected && !foreign && !provided && !bound && !rotated && !issued && !pending); // checks first_credential_rule with takeover_guards_client::only_a_first_managed_key_can_be_lost in takeover_guards::only_a_first_managed_key_can_be_lost
    }

    pub fn only_the_unanswered_issuance_of_this_operation_is_lost(own: &str, other: &str, fence: u64)
        requires own@ != other@, own@.len() > 0, 0 < fence < u64::MAX,
    {
            proof { reveal_strlit(""); }
        let mint = LostMint {
            sandbox: own, issued_sandbox: own, owner: own, issued_owner: own, operation: own, issued_operation: own, generation: 1,
            state: MintState::Unknown, prepared: Some((own, other)), holder: own, issued_fence: fence, admitted_fence: fence, claimed_fence: fence, member: own, lost: LostIssuance::Settled,
        };
        let taken = LostMint { lost: LostIssuance::Predecessor, claimed_fence: fence + 1, member: other, ..mint };
        let settled = unanswered_mint(&mint);
        let unprepared = unanswered_mint(&LostMint { prepared: None, ..mint });
        let accepted = unanswered_mint(&LostMint { state: MintState::Accepted, ..mint });
        let sandbox = unanswered_mint(&LostMint { issued_sandbox: other, ..mint });
        let owner = unanswered_mint(&LostMint { issued_owner: other, ..mint });
        let operation = unanswered_mint(&LostMint { issued_operation: other, ..mint });
        let second = unanswered_mint(&LostMint { generation: 2, ..mint });
        let older = unanswered_mint(&LostMint { issued_fence: fence - 1, ..mint });
        let unnamed = unanswered_mint(&LostMint { holder: "", ..mint });
        let predecessor = unanswered_mint(&taken);
        let same_claim = unanswered_mint(&LostMint { claimed_fence: fence, ..taken });
        let same_member = unanswered_mint(&LostMint { member: own, ..taken });
        assert(settled == Some((own, other)) && unprepared is None && accepted is None && sandbox is None && owner is None && operation is None && second is None && older is None && unnamed is None && predecessor == Some((own, other)) && same_claim is None && same_member is None); // checks lost_mint_rule with takeover_guards_client::only_the_unanswered_issuance_of_this_operation_is_lost in takeover_guards::only_the_unanswered_issuance_of_this_operation_is_lost
    }

    pub fn the_sandbox_names_its_guard(own: &str, other: &str)
        requires own@ != other@,
    {
        let named = sandbox_names_guard(Some(own), own);
        let foreign = sandbox_names_guard(Some(other), own);
        let missing = sandbox_names_guard(None, own);
        assert(named && !foreign && !missing); // checks named_guard_rule with takeover_guards_client::the_sandbox_names_its_guard in takeover_guards::the_sandbox_names_its_guard
    }

    pub fn only_a_waiting_guard_of_the_same_request_counts(own: &str, other: &str)
        requires own@ != other@,
    {
            proof { reveal_strlit("guard_pending"); reveal_strlit("pending"); }
        let guard = MintGuard { status: Some("guard_pending"), resolved: false, prepared: Some((own, own)), requested: (own, own) };
        let waits = guard_waits_for_mint(&guard);
        let active = guard_waits_for_mint(&MintGuard { status: Some("pending"), ..guard });
        let unknown = guard_waits_for_mint(&MintGuard { status: None, ..guard });
        let resolved = guard_waits_for_mint(&MintGuard { resolved: true, ..guard });
        let unprepared = guard_waits_for_mint(&MintGuard { prepared: None, ..guard });
        let provider = guard_waits_for_mint(&MintGuard { prepared: Some((other, own)), ..guard });
        let digest = guard_waits_for_mint(&MintGuard { prepared: Some((own, other)), ..guard });
        assert(waits && !active && !unknown && !resolved && !unprepared && !provider && !digest); // checks waiting_guard_rule with takeover_guards_client::only_a_waiting_guard_of_the_same_request_counts in takeover_guards::only_a_waiting_guard_of_the_same_request_counts
    }

    pub fn the_guard_was_reserved_within_the_operation(own: &str, other: &str)
        requires own@ != other@, own@.len() > 0,
    {
            proof { reveal_strlit(""); }
        let mint = MintIssuer { issuer: Some(own), fence: Some(5), holder: own, admitted_fence: 4, claimed_fence: 6, member: own, lost: LostIssuance::Settled };
        let taken = MintIssuer { lost: LostIssuance::Predecessor, member: other, ..mint };
        let held = issuer_held_the_operation(&mint);
        let last = issuer_held_the_operation(&MintIssuer { fence: Some(6), ..mint });
        let later = issuer_held_the_operation(&MintIssuer { fence: Some(7), ..mint });
        let older = issuer_held_the_operation(&MintIssuer { fence: Some(3), ..mint });
        let negative = issuer_held_the_operation(&MintIssuer { fence: Some(-1), admitted_fence: 0, ..mint });
        let unfenced = issuer_held_the_operation(&MintIssuer { fence: None, ..mint });
        let foreign = issuer_held_the_operation(&MintIssuer { issuer: Some(other), ..mint });
        let unnamed = issuer_held_the_operation(&MintIssuer { issuer: Some(""), holder: "", ..mint });
        let missing = issuer_held_the_operation(&MintIssuer { issuer: None, ..mint });
        let predecessor = issuer_held_the_operation(&taken);
        let same_member = issuer_held_the_operation(&MintIssuer { member: own, ..taken });
        let same_claim = issuer_held_the_operation(&MintIssuer { fence: Some(6), ..taken });
        assert(held && last && !later && !older && !negative && !unfenced && !foreign && !unnamed && !missing && predecessor && !same_member && !same_claim); // checks mint_issuer_rule with takeover_guards_client::the_guard_was_reserved_within_the_operation in takeover_guards::the_guard_was_reserved_within_the_operation
    }

    pub fn a_stored_credential_was_not_lost(row: &u64) {
        let lost = no_credential_was_stored::<u64>(None);
        let answered = no_credential_was_stored(Some(row));
        assert(lost && !answered); // checks unstored_credential_rule with takeover_guards_client::a_stored_credential_was_not_lost in takeover_guards::a_stored_credential_was_not_lost
    }

    pub fn only_the_exact_settled_debt_answers<D, G, F: Copy + FnOnce(&D, &D) -> bool, N: Copy + FnOnce(&G, &G) -> bool>(
        own: &str, other: &str, payload: &D, changed: &D, same: F, null: &G, guard: &G, same_guard: N,
    )
        requires
            own@ != other@,
            same.requires((payload, payload)), one_comparison(same, payload, payload), same.ensures((payload, payload), true),
            same.requires((changed, payload)), one_comparison(same, changed, payload), same.ensures((changed, payload), false),
            same_guard.requires((null, null)), one_comparison(same_guard, null, null), same_guard.ensures((null, null), true),
            same_guard.requires((guard, null)), one_comparison(same_guard, guard, null), same_guard.ensures((guard, null), false),
    {
            proof { reveal_strlit("credential_revoke"); reveal_strlit("sandbox"); reveal_strlit("settled"); reveal_strlit("pending"); }
        let debt = MintDebt { key: own, sandbox: own, owner: own, fence: 4, shard: 9, payload, source_guard: null };
        let row = DebtIdentity {
            id: Some(own), debt_key: Some(own), kind: Some("credential_revoke"), sandbox: Some(own), resource_kind: Some("sandbox"), resource: Some(own),
            owner: Some(own), status: Some("settled"), fence: Some(4), shard: Some(9), payload: Some(payload), source_guard: Some(null),
            has_resolution: false, has_prepared: false, has_successor: false, has_claim: false,
        };
        let settled = debt_settles_mint(&row, &debt, same, same_guard);
        let id = debt_settles_mint(&DebtIdentity { id: Some(other), ..row }, &debt, same, same_guard);
        let debt_key = debt_settles_mint(&DebtIdentity { debt_key: None, ..row }, &debt, same, same_guard);
        let kind = debt_settles_mint(&DebtIdentity { kind: Some("sandbox"), ..row }, &debt, same, same_guard);
        let sandbox = debt_settles_mint(&DebtIdentity { sandbox: Some(other), ..row }, &debt, same, same_guard);
        let resource_kind = debt_settles_mint(&DebtIdentity { resource_kind: Some("settled"), ..row }, &debt, same, same_guard);
        let resource = debt_settles_mint(&DebtIdentity { resource: Some(other), ..row }, &debt, same, same_guard);
        let owner = debt_settles_mint(&DebtIdentity { owner: Some(other), ..row }, &debt, same, same_guard);
        let status = debt_settles_mint(&DebtIdentity { status: Some("pending"), ..row }, &debt, same, same_guard);
        let fence = debt_settles_mint(&DebtIdentity { fence: Some(5), ..row }, &debt, same, same_guard);
        let shard = debt_settles_mint(&DebtIdentity { shard: None, ..row }, &debt, same, same_guard);
        let request = debt_settles_mint(&DebtIdentity { payload: Some(changed), ..row }, &debt, same, same_guard);
        let empty = debt_settles_mint(&DebtIdentity { payload: None, ..row }, &debt, same, same_guard);
        let guarded = debt_settles_mint(&DebtIdentity { source_guard: Some(guard), ..row }, &debt, same, same_guard);
        let unstated = debt_settles_mint(&DebtIdentity { source_guard: None, ..row }, &debt, same, same_guard);
        let resolved = debt_settles_mint(&DebtIdentity { has_resolution: true, ..row }, &debt, same, same_guard);
        let prepared = debt_settles_mint(&DebtIdentity { has_prepared: true, ..row }, &debt, same, same_guard);
        let succeeded = debt_settles_mint(&DebtIdentity { has_successor: true, ..row }, &debt, same, same_guard);
        let claimed = debt_settles_mint(&DebtIdentity { has_claim: true, ..row }, &debt, same, same_guard);
        assert(settled && !id && !debt_key && !kind && !sandbox && !resource_kind && !resource && !owner && !status && !fence && !shard && !request && !empty && !guarded && !unstated && !resolved && !prepared && !succeeded && !claimed); // checks settled_debt_rule with takeover_guards_client::only_the_exact_settled_debt_answers in takeover_guards::only_the_exact_settled_debt_answers
    }

    pub fn a_settlement_needs_its_evidence(own: &str, other: &str)
        requires own@ != other@, own@.len() > 0,
    {
            proof { reveal_strlit(""); }
        let settlement = DebtSettlement { fields: 2, at_ms: Some(7), evidence: Some((own, 256)) };
        let work = SettledWork { operation: Some(own), derived: own, issued: own, attempts: Some(1), created_at_ms: Some(1), next_attempt_at_ms: Some(1), settlement: Some(DebtSettlement { ..settlement }) };
        let complete = settlement_is_complete(&work);
        let unnamed = settlement_is_complete(&SettledWork { operation: Some(""), settlement: Some(DebtSettlement { ..settlement }), ..work });
        let foreign = settlement_is_complete(&SettledWork { derived: other, settlement: Some(DebtSettlement { ..settlement }), ..work });
        let untried = settlement_is_complete(&SettledWork { attempts: Some(0), settlement: Some(DebtSettlement { ..settlement }), ..work });
        let undated = settlement_is_complete(&SettledWork { created_at_ms: None, settlement: Some(DebtSettlement { ..settlement }), ..work });
        let unplanned = settlement_is_complete(&SettledWork { next_attempt_at_ms: Some(-1), settlement: Some(DebtSettlement { ..settlement }), ..work });
        let open = settlement_is_complete(&SettledWork { settlement: None, ..work });
        let wider = settlement_is_complete(&SettledWork { settlement: Some(DebtSettlement { fields: 3, ..settlement }), ..work });
        let timeless = settlement_is_complete(&SettledWork { settlement: Some(DebtSettlement { at_ms: Some(0), ..settlement }), ..work });
        let blank = settlement_is_complete(&SettledWork { settlement: Some(DebtSettlement { evidence: Some(("", 3)), ..settlement }), ..work });
        let long = settlement_is_complete(&SettledWork { settlement: Some(DebtSettlement { evidence: Some((own, 257)), ..settlement }), ..work });
        let bare = settlement_is_complete(&SettledWork { settlement: Some(DebtSettlement { evidence: None, ..settlement }), ..work });
        assert(complete && !unnamed && !foreign && !untried && !undated && !unplanned && !open && !wider && !timeless && !blank && !long && !bare); // checks settled_mint_work_rule with takeover_guards_client::a_settlement_needs_its_evidence in takeover_guards::a_settlement_needs_its_evidence
    }

    pub fn a_mint_needs_both_records() {
        let proved = mint_records_agree(true, || -> (second: bool) ensures second, { true });
        let unsettled = mint_records_agree(true, || -> (second: bool) ensures !second, { false });
        let unnamed = mint_records_agree(false, || -> (second: bool) ensures second, { true });
        assert(proved && !unsettled && !unnamed); // checks mint_records_rule with takeover_guards_client::a_mint_needs_both_records in takeover_guards::a_mint_needs_both_records
    }

    #[allow(unused_imports)]
    use cma_core_store::sandbox_transactions::takeover_guards::rules::*;

    /// The same inputs have one answer.
    proof fn debt_settles_mint_has_one_answer<D, G, Call2: FnOnce(&D, &D) -> bool, Call3: FnOnce(&G, &G) -> bool>(
        row: &DebtIdentity<'_, D, G>, debt: &MintDebt<'_, D, G>, same: Call2, same_guard: Call3, one: bool, other: bool,
    )
        requires
            row.payload matches Some(stored) ==> same.requires((stored, debt.payload)) && one_comparison(same, stored, debt.payload),
            row.source_guard matches Some(stored) ==> same_guard.requires((stored, debt.source_guard)) && one_comparison(same_guard, stored, debt.source_guard),
            settled_debt_rule(row, debt, same, same_guard, one),
            settled_debt_rule(row, debt, same, same_guard, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn mint_records_agree_has_one_answer<Call1: FnOnce() -> bool>(
        first: bool, second: Call1, one: bool, other: bool,
    )
        requires
            mint_records_answers(first, second),
            mint_records_rule(first, second, one),
            mint_records_rule(first, second, other),
        ensures
            one == other,
    {
    }

    pub fn only_the_expected_text_names_a_debt(own: &str, other: &str)
        requires other@ != own@,
    {
        let named = is_text(Some(own), own);
        let foreign = is_text(Some(other), own);
        let bare = is_text(None, own);
        assert(named && !foreign && !bare); // checks debt_text_rule with takeover_guards_client::only_the_expected_text_names_a_debt in takeover_guards::only_the_exact_settled_debt_answers
    }

    pub fn only_a_recorded_number_above_zero_counts() {
        let first = is_positive(Some(1));
        let zero = is_positive(Some(0));
        let below = is_positive(Some(-1));
        let bare = is_positive(None);
        assert(first && !zero && !below && !bare); // checks debt_number_rule with takeover_guards_client::only_a_recorded_number_above_zero_counts in takeover_guards::a_settlement_needs_its_evidence
    }
}
