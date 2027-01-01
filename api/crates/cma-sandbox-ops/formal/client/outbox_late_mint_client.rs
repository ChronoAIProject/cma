use cma_sandbox_ops::outbox_credential_rules::CredentialFailure;
use cma_sandbox_ops::outbox_late_mint_rules::*;
use cma_sandbox_ops::outbox_late_mint_state::*;
use cma_sandbox_ops::outbox_rules::AttemptError;
use cma_types::content_digest::order::ordered_permutation;
use vstd::prelude::*;

verus! {

pub fn check_late_mint_target_evidence_rule(target: &LateMintWatchTargetState) {
    let evidence = target.evidence();
    assert(!(target.status is Active) || evidence is Open); // checks late_mint_target_evidence_rule with outbox_late_mint_client::check_late_mint_target_evidence_rule in late_mint_patrol::patrol_requires_every_target_to_close
}

pub fn check_late_mint_target_closed_rule(target: &LateMintWatchTargetState) {
    let closed = target.is_closed();
    let observed = target.observed_key_ids.len();
    assert(!closed || observed == 0); // checks late_mint_target_closed_rule with outbox_late_mint_client::check_late_mint_target_closed_rule in late_mint_patrol::patrol_requires_every_target_to_close
    assert(!closed || !(target.status is Active));
}

pub fn check_patrol_configured_settlement_rule() {
    let direct = CredentialSettlement::from_receipts(false);
    assert(direct is DirectRevocation); // checks patrol_configured_settlement_rule with outbox_late_mint_client::check_patrol_configured_settlement_rule in late_mint_patrol::patrol_pass_only_reads_direct_watches
    let receipts = CredentialSettlement::from_receipts(true);
    assert(receipts is Receipts);
}

pub fn check_patrol_direct_effects_rule(effects: &u8) {
    let receipts = patrol_direct_effects(Some((CredentialSettlement::Receipts, effects)));
    assert(receipts is None); // checks patrol_direct_effects_rule with outbox_late_mint_client::check_patrol_direct_effects_rule in late_mint_patrol::patrol_pass_only_reads_direct_watches
    let direct = patrol_direct_effects(Some((CredentialSettlement::DirectRevocation, effects)));
    assert(direct == Some(effects));
}

pub fn check_late_mint_budget_rule() {
    let tiny = late_mint_budget(0, 1, 370);
    assert(tiny is Configured); // checks late_mint_budget_rule with outbox_late_mint_client::check_late_mint_budget_rule in late_mint_patrol::patrol_preserves_exact_clock_edges
    let exact = late_mint_budget(0, 1, 1_000_000);
    assert(exact == PatrolBudget::LeaseMillis(1));
    let expired = late_mint_budget(10, 9, 1_000_000);
    assert(expired == PatrolBudget::LeaseMillis(0));
}

pub fn check_late_mint_delay_rule() {
    let supplied = late_mint_delay(Some(1), 0);
    assert(supplied == 1); // checks late_mint_delay_rule with outbox_late_mint_client::check_late_mint_delay_rule in late_mint_patrol::patrol_preserves_exact_clock_edges
    let configured = late_mint_delay(None, 0);
    assert(configured == 15_000);
}

pub fn check_late_mint_closure_rule(targets: &[LateMintWatchTargetState]) {
    let closure = late_mint_closure(targets);
    assert(!(closure is Open) ==> forall|i: int| 0 <= i < targets@.len() ==> !((#[trigger] targets@[i]).status is Active)); // checks late_mint_closure_rule with outbox_late_mint_client::check_late_mint_closure_rule in late_mint_patrol::patrol_requires_every_target_to_close
    let empty = late_mint_closure(&[]);
    assert(empty is Exhausted);
}

pub fn check_late_mint_publication_rule() {
    let pending = late_mint_publication(PatrolProgress::GrantUnavailable, 100, 0, 90);
    assert(pending == PatrolPublication::RescheduleGrant { due: 101 }); // checks late_mint_publication_rule with outbox_late_mint_client::check_late_mint_publication_rule in late_mint_patrol::patrol_preserves_exact_clock_edges
    let terminal = late_mint_publication(PatrolProgress::Scanned { closure: PatrolClosure::Revoked, pre_read: 120 }, 100, 0, 90);
    assert(terminal == PatrolPublication::Revoked { at: 120 });
    let lost = late_mint_publication(PatrolProgress::CustodyLost, 100, 0, 90);
    assert(lost is Hold);
}

pub fn check_patrol_target_admission_rule() {
    proof! {
        reveal_strlit("provider");
        reveal_strlit("mint");
        reveal_strlit(".");
    }
    let inactive = patrol_target_admission(LateMintTargetStatus::Revoked, "provider", "provider", "mint");
    assert(inactive is Skip); // checks patrol_target_admission_rule with outbox_late_mint_client::check_patrol_target_admission_rule in late_mint_patrol::patrol_preserves_exact_key_selection
    let path = patrol_target_admission(LateMintTargetStatus::Active, "provider", "provider", ".");
    assert(path is Refuse);
}

pub fn check_patrol_inventory_keys_rule() {
    let rows = [("mint", "key-a")];
    let keys = patrol_inventory_keys(rows.as_slice(), "mint");
    assert(keys@.len() != 0); // checks patrol_inventory_keys_rule with outbox_late_mint_client::check_patrol_inventory_keys_rule in late_mint_patrol::patrol_preserves_exact_key_selection
    let absent = patrol_inventory_keys(&[], "mint");
    assert(absent@.len() == 0);
}

pub fn check_patrol_keys_changed_rule(keys: &[String]) {
    let stable = patrol_keys_changed(keys, keys);
    assert(!stable); // checks patrol_keys_changed_rule with outbox_late_mint_client::check_patrol_keys_changed_rule in late_mint_patrol::patrol_preserves_exact_key_selection
    let absent = patrol_keys_changed(&[], keys);
    assert(absent == (keys@.len() != 0));
}

pub fn check_patrol_observed_target_rule() {
    let expired = patrol_observed_target(0, 0, 55, 55);
    assert(expired is Exhausted); // checks patrol_observed_target_rule with outbox_late_mint_client::check_patrol_observed_target_rule in late_mint_patrol::patrol_preserves_exact_clock_edges
    let active = patrol_observed_target(1, 1, 55, 55);
    assert(active is Revoke);
    let revoked = patrol_observed_target(0, 1, 55, 55);
    assert(revoked is Revoked);
}

pub fn check_patrol_confirmed_revocation_rule() {
    let failed = patrol_confirmed_revocation(0, true);
    assert(!failed); // checks patrol_confirmed_revocation_rule with outbox_late_mint_client::check_patrol_confirmed_revocation_rule in late_mint_patrol::patrol_preserves_exact_key_selection
    let confirmed = patrol_confirmed_revocation(0, false);
    assert(confirmed);
}

pub fn check_patrol_fault_rule() {
    let lost = patrol_fault(WatchStepError::CustodyLost, 17u8);
    assert(lost.0 is CustodyLost && lost.1 is None); // checks patrol_fault_rule with outbox_late_mint_client::check_patrol_fault_rule in late_mint_patrol::patrol_preserves_exact_clock_edges
    let renewal = patrol_fault(WatchStepError::GrantUnavailable, 17u8);
    assert(renewal.0 is GrantUnavailable && renewal.1 == Some(17));
    let provider = patrol_fault(WatchStepError::Transient(18u8), 17);
    assert(provider.0 is StepFailed && provider.1 == Some(18));
}

pub fn check_patrol_credential_failure_rule() {
    let retry = patrol_credential_failure(CredentialFailure::Retry(AttemptError::ReauthorizationRequired));
    assert(retry is GrantUnavailable); // checks patrol_credential_failure_rule with outbox_late_mint_client::check_patrol_credential_failure_rule in late_mint_patrol::patrol_preserves_credential_failure_and_tag
    let permanent = patrol_credential_failure(CredentialFailure::Permanent(AttemptError::ReauthorizationRequired));
    assert(permanent == WatchStepError::Transient(AttemptError::ReauthorizationRequired));
    let custody = patrol_credential_failure(CredentialFailure::CustodyLost);
    assert(custody is CustodyLost);
}

pub fn check_outbox_attempt_error_tag_rule() {
    let tag = AttemptError::AuthorityMismatch.as_str();
    assert(tag@ == "authority_mismatch"@); // checks outbox_attempt_error_tag_rule with outbox_late_mint_client::check_outbox_attempt_error_tag_rule in late_mint_patrol::patrol_preserves_credential_failure_and_tag
}

pub fn check_patrol_normalized_keys_rule(key: &str) {
    let empty = patrol_normalized_keys(Vec::new());
    assert(empty@.len() == 0); // checks patrol_normalized_keys_rule with outbox_late_mint_client::check_patrol_normalized_keys_rule in late_mint_patrol::patrol_normalizes_all_observed_and_revoked_keys
    let mut singleton = Vec::new();
    singleton.push((key, ()));
    let ghost original = singleton@;
    let unique = patrol_normalized_keys(singleton);
    proof! {
        let sorted = choose|sorted: Seq<(&str, ())>| ordered_permutation(original, sorted)
            && unique@ == patrol_key_runs(sorted, sorted.len() as int);
        assert(sorted.len() == 1);
        reveal_with_fuel(patrol_key_runs, 2);
        assert(unique@.len() == 1);
    }
}

}
