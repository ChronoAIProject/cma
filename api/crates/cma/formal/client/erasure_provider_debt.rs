use cma::store::account_erasure::provider_debt_rules::*;
use vstd::prelude::*;

verus! {

fn every_envelope_field_changes_native_debt_routing() {
    let migrated = debt_route("credential_revoke", false, false, false);
    let verify = debt_route("home_storage_release", false, false, false);
    let by_kind = debt_route("credential_revoke", true, false, false);
    let by_resource = debt_route("credential_revoke", false, true, false);
    let by_operation = debt_route("credential_revoke", false, false, true);
    let other_native = debt_route("home_storage_release", false, false, true);
    assert(migrated is MigratedCredential && verify is VerifyMigratedIdentity && by_kind is NativeCredential && by_resource is NativeCredential && by_operation is NativeCredential && other_native is WalkNative); // checks provider_debt_route_rule with every_envelope_field_changes_native_debt_routing in store::account_erasure::executor::providers::tests::native_credential_debt_requires_a_sole_mint_guard_and_valid_nested_keys
}

fn only_a_single_mint_field_is_a_native_guard() {
    let guard = native_payload(1, true);
    let extra = native_payload(2, true);
    let other = native_payload(1, false);
    assert(guard is MintGuard && extra is Targets && other is Targets); // checks provider_debt_payload_rule with only_a_single_mint_field_is_a_native_guard in store::account_erasure::executor::providers::tests::native_credential_debt_requires_a_sole_mint_guard_and_valid_nested_keys
}

fn malformed_named_keys_cannot_be_treated_as_subtrees() {
    let key = debt_field("provider_key_id", Some("original-key"));
    let missing_key = debt_field("provider_key_id", None);
    let missing_mint = debt_field("mint_op_id", None);
    let unrelated = debt_field("nested", None);
    assert((key matches DebtField::Target(DebtTarget::Key(value)) && value@ == "original-key"@) && missing_key is Invalid && missing_mint is Invalid && unrelated is Descend); // checks provider_debt_field_rule with malformed_named_keys_cannot_be_treated_as_subtrees in store::account_erasure::executor::providers::tests::native_credential_debt_requires_a_sole_mint_guard_and_valid_nested_keys
}

fn debt_identifiers_keep_the_original_text_on_success() {
    let literal = debt_identity(" mint-preserved ", true, false);
    let blank = debt_identity(" ", false, false);
    let control = debt_identity("bad-control", true, true);
    assert((literal matches Some(value) && value@ == " mint-preserved "@) && blank.is_none() && control.is_none()); // checks provider_debt_identity_rule with debt_identifiers_keep_the_original_text_on_success in store::account_erasure::executor::providers::tests::native_credential_debt_requires_a_sole_mint_guard_and_valid_nested_keys
}

fn native_debt_retains_the_last_key_and_holds_on_last_corruption() {
    let clean: &[Option<DebtTarget<'_>>] = &[
        Some(DebtTarget::Mint("mint-first")),
        Some(DebtTarget::Key("key-last")),
    ];
    let broken: &[Option<DebtTarget<'_>>] = &[Some(DebtTarget::Mint("mint-first")), None];
    let empty: &[Option<DebtTarget<'_>>] = &[];
    let accepted = native_targets(clean);
    let rejected = native_targets(broken);
    let absent = native_targets(empty);
    assert(accepted.complete && accepted.prefix@ =~= seq![DebtTarget::Mint("mint-first"), DebtTarget::Key("key-last")] && !rejected.complete && rejected.prefix@ =~= seq![DebtTarget::Mint("mint-first")] && !absent.complete && absent.prefix@.len() == 0); // checks provider_debt_native_targets_rule with native_debt_retains_the_last_key_and_holds_on_last_corruption in store::account_erasure::executor::providers::tests::credential_debt_requires_every_native_writer_target_to_decode
}

fn migrated_custody_keeps_existing_and_new_missing_evidence() {
    let foreign_type = migrated_credential(Some(DebtTarget::Key("known-key")), false, false);
    let from_debt = migrated_credential(Some(DebtTarget::Mint("mint-kept")), false, true);
    let from_prior = migrated_credential(None, true, false);
    let clear = migrated_credential(None, false, false);
    assert(foreign_type is Invalid && (from_debt matches MigratedCredential::Continue { mint: Some(id), missing_proof: true } && id@ == "mint-kept"@) && (from_prior matches MigratedCredential::Continue { mint: None, missing_proof: true }) && (clear matches MigratedCredential::Continue { mint: None, missing_proof: false })); // checks provider_debt_migrated_rule with migrated_custody_keeps_existing_and_new_missing_evidence in store::account_erasure::executor::providers::tests::migrated_credential_debt_keeps_unobserved_issuance_and_rejects_empty_evidence
}

}
