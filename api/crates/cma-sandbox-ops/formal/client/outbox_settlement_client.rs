use cma_sandbox_domain::outbox_debt::{CredentialTarget, DebtResource};
use cma_sandbox_ops::outbox_settlement_rules::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub fn check_debt_envelope_rule() {
    let valid = debt_envelope("key", "key", "key", 7, 7, 0);
    assert(valid);
    let conflicting = debt_envelope("key", "other", "key", 7, 7, 0);
    assert(!conflicting); // checks debt_envelope_rule with outbox_settlement_client::check_debt_envelope_rule in outbox_settlement::debt_envelope_rule
}
pub fn check_debt_origin_lineage_rule(own: &DebtResource, child: &DebtResource, sandbox: &str, other: &str)
    requires (own matches DebtResource::Sandbox(id) && id.0@ == sandbox@), child is Workspace, sandbox@ != other@,
{
    let valid = debt_origin_lineage(own, sandbox, 7, 8);
    let foreign = debt_origin_lineage(own, other, 7, 8);
    let linked = debt_origin_lineage(child, other, 8, 8);
    let zero = debt_origin_lineage(own, sandbox, 0, 8);
    assert(valid && !foreign && linked && !zero); // checks debt_origin_lineage_rule with outbox_settlement_client::check_debt_origin_lineage_rule in outbox_settlement::debt_origin_lineage_rule
}
pub fn check_sealed_credential_roster_rule(
    owner: &str, expected_owner: &str, sandbox: &str, expected_sandbox: &str,
    captured: Vec<CredentialTarget>, expected: Vec<CredentialTarget>,
) {
    let ghost old_targets = captured@;
    let valid = sealed_credential_roster(owner, expected_owner, sandbox, expected_sandbox, captured, expected);
    assert(valid ==> owner@ == expected_owner@ && sandbox@ == expected_sandbox@);
    assert(valid ==> old_targets.len() > 0);
    assert(old_targets.len() == 0 ==> !valid);
    let empty = sealed_credential_roster("owner", "owner", "sandbox", "sandbox", Vec::new(), Vec::new());
    assert(!empty);
    proof {
        if exists |i: int, j: int| 0 <= i < j < old_targets.len()
            && #[trigger] old_targets[i] == #[trigger] old_targets[j]
        {
            let (i, j) = choose |i: int, j: int| 0 <= i < j < old_targets.len()
                && #[trigger] old_targets[i] == #[trigger] old_targets[j];
            assert(sealed_roster_values(old_targets)[i] == sealed_roster_value(old_targets[i]));
            assert(sealed_roster_values(old_targets)[j] == sealed_roster_value(old_targets[j]));
            assert(!valid); // checks sealed_credential_roster_rule with outbox_settlement_client::check_sealed_credential_roster_rule in outbox_settlement::sealed_credential_roster_rule
        }
    }
}
pub fn check_sealed_credential_entry_rule(connection: Option<&str>, time: Option<u64>, issuance: bool) {
    let result = sealed_credential_entry(connection, time, issuance);
    assert(result && connection.is_some() ==> issuance);
    assert(result && time.is_some() ==> time.unwrap() > 0);
    if let Some(reference) = connection {
        assert(result ==> 0 < reference.spec_bytes().len() <= 128); // checks sealed_credential_entry_rule with outbox_settlement_client::check_sealed_credential_entry_rule in outbox_settlement::sealed_credential_entry_rule
        assert(result ==> forall |i: int| 0 <= i < reference@.len() ==> !(#[trigger] reference@[i]).is_whitespace());
    }
    let absent = sealed_credential_entry(None, None, false);
    assert(absent);
    let incomplete = sealed_credential_entry(None, Some(5), false);
    assert(!incomplete);
}
pub fn check_sealed_issuance_provider_rule(
    operation: &str, provider: &str, digest: &str, recorded: &str,
    generation: u64,
) {
    let exact = sealed_issuance_provider(
        SealedIssuanceTarget::Mint { operation, provider, digest },
        operation, digest, 7,
    );
    assert(exact == Some(provider));
    let key = sealed_issuance_provider(SealedIssuanceTarget::Key(provider), recorded, digest, generation);
    assert(key == if 0 < generation <= i64::MAX as u64 { Some(provider) } else { None });
    let selected = sealed_issuance_provider(
        SealedIssuanceTarget::Mint { operation, provider, digest },
        recorded, digest, 7,
    );
    assert(operation@ != recorded@ ==> selected is None); // checks sealed_issuance_provider_rule with outbox_settlement_client::check_sealed_issuance_provider_rule in outbox_settlement::sealed_issuance_provider_rule
}
pub fn check_prepared_home_released_rule() {
    let completed = prepared_home_released(true, Some(true));
    assert(completed);
    let pending = prepared_home_released(true, Some(false));
    assert(!pending); // checks prepared_home_released_rule with outbox_settlement_client::check_prepared_home_released_rule in outbox_settlement::prepared_home_released_rule
}
pub fn check_slot_release_lineage_rule(same: bool, released: u64, admitted: u64, current: u64) {
    let result = slot_release_lineage(same, released, admitted, current);
    assert(result ==> admitted <= current);
    let prior = slot_release_lineage(false, 7, 8, 9);
    assert(prior);
    let foreign = slot_release_lineage(false, 8, 8, 9);
    assert(!foreign); // checks slot_release_lineage_rule with outbox_settlement_client::check_slot_release_lineage_rule in outbox_settlement::slot_release_lineage_rule
}
pub fn check_migrated_mint_payable_rule() {
    let payable = migrated_mint_payable(true, 0, false);
    assert(payable);
    let additional_key = migrated_mint_payable(true, 1, false);
    assert(!additional_key); // checks migrated_mint_payable_rule with outbox_settlement_client::check_migrated_mint_payable_rule in outbox_settlement::migrated_mint_payable_rule
}
pub fn check_retirement_reservation_fence_rule() {
    let within = retirement_reservation_fence(2, 4, 2);
    assert(within);
    let current = retirement_reservation_fence(2, 4, 4);
    assert(!current); // checks retirement_reservation_fence_rule with outbox_settlement_client::check_retirement_reservation_fence_rule in outbox_settlement::retirement_reservation_fence_rule
}
pub fn check_failed_home_dispatch_rule() {
    let captured = failed_home_dispatch(true, true, true, true, true);
    assert(captured);
    let incomplete = failed_home_dispatch(true, true, true, true, false);
    assert(!incomplete); // checks failed_home_dispatch_rule with outbox_settlement_client::check_failed_home_dispatch_rule in outbox_settlement::failed_home_dispatch_rule
}
}
