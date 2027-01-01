use cma_core_store::retired_credentials::rules::*;
use vstd::prelude::*;

verus! {

fn check_credential_issuance_mint() {
    let uuid = credential_issuance_mint_matches(Some(true), false);
    let digest = credential_issuance_mint_matches(None, true);
    let broken = credential_issuance_mint_matches(Some(false), false);
    let plain = credential_issuance_mint_matches(None, false);
    assert(uuid && digest && !broken && !plain); // checks credential_issuance_mint_rule with check_credential_issuance_mint in retired_credentials::mint_is_a_prefixed_uuid_or_a_digest
}

fn check_retired_credential_id() {
    proof {
        reveal_strlit("sbx");
        reveal_strlit(":");
        reveal_strlit("key");
        reveal_strlit("sbx:key");
    }
    let id = retired_credential_id("sbx", "key");
    assert(id@ =~= "sbx:key"@); // checks retired_credential_id_rule with check_retired_credential_id in retired_credentials::row_id_joins_sandbox_and_suffix
}

fn check_retired_credential_lookup(sandbox: &str, key: &str) {
    let sealed = retired_credential_lookup(sandbox, key, Some(7));
    let open = retired_credential_lookup(sandbox, key, None);
    assert(sealed == (RetiredCredentialLookup::KeyOrGeneration { sandbox, key, generation: 7 }) && open == (RetiredCredentialLookup::Key { sandbox, key })); // checks retired_credential_lookup_rule with check_retired_credential_lookup in retired_credentials::sealed_generation_is_found_under_another_key
}

fn check_retired_credential_row(sandbox: &str, owner: &str, id: &str, other: &str)
    requires
        other@ != owner@,
        other@ != id@,
        other@ != sandbox@,
{
    let own = retired_credential_row_matches(&RetiredCredentialRow { schema: 1, sandbox, owner, id, key_valid: true }, sandbox, owner, id);
    let old = retired_credential_row_matches(&RetiredCredentialRow { schema: 0, sandbox, owner, id, key_valid: true }, sandbox, owner, id);
    let place = retired_credential_row_matches(&RetiredCredentialRow { schema: 1, sandbox: other, owner, id, key_valid: true }, sandbox, owner, id);
    let person = retired_credential_row_matches(&RetiredCredentialRow { schema: 1, sandbox, owner: other, id, key_valid: true }, sandbox, owner, id);
    let renamed = retired_credential_row_matches(&RetiredCredentialRow { schema: 1, sandbox, owner, id: other, key_valid: true }, sandbox, owner, id);
    let key = retired_credential_row_matches(&RetiredCredentialRow { schema: 1, sandbox, owner, id, key_valid: false }, sandbox, owner, id);
    assert(own && !old && !place && !person && !renamed && !key); // checks retired_credential_row_rule with check_retired_credential_row in retired_credentials::row_belongs_to_the_exact_sandbox_and_owner
}

fn check_retired_credential_generation() {
    let first = retired_credential_generation(1);
    let zero = retired_credential_generation(0);
    let negative = retired_credential_generation(-1);
    assert(first == Some(1u64) && zero is None && negative is None); // checks retired_credential_generation_rule with check_retired_credential_generation in retired_credentials::stored_generation_is_positive
}

fn check_retired_credential_source() {
    let plain = retired_credential_source_allowed(true, None);
    let routed = retired_credential_source_allowed(true, Some(true));
    let broken = retired_credential_source_allowed(true, Some(false));
    let supplied = retired_credential_source_allowed(false, None);
    assert(plain && routed && !broken && !supplied); // checks retired_credential_source_rule with check_retired_credential_source in retired_credentials::only_a_managed_source_with_a_valid_route_is_retired
}

fn check_retired_credential_row_allowed(sandbox: &str, owner: &str, id: &str, other: &str)
    requires other@ != owner@,
{
    let own = RetiredCredentialRow { schema: 1, sandbox, owner, id, key_valid: true };
    let foreign = RetiredCredentialRow { owner: other, ..own };
    let managed = retired_credential_row_allowed(&own, sandbox, owner, id, true, None);
    let missing = retired_credential_row_allowed(&foreign, sandbox, owner, id, true, None);
    let supplied = retired_credential_row_allowed(&own, sandbox, owner, id, false, None);
    let route = retired_credential_row_allowed(&own, sandbox, owner, id, true, Some(false));
    assert(managed && !missing && !supplied && !route); // checks retired_credential_row_allowed_rule with check_retired_credential_row_allowed in retired_credentials::only_a_managed_source_with_a_valid_route_is_retired
}

fn check_retired_credential_connection(service: &str, other: &str)
    requires
        other@ != service@,
{
    let open = retired_credential_connection_matches(None, Some(other));
    let same = retired_credential_connection_matches(Some(service), Some(service));
    let absent = retired_credential_connection_matches(Some(service), None);
    let foreign = retired_credential_connection_matches(Some(service), Some(other));
    assert(open && same && !absent && !foreign); // checks retired_credential_connection_rule with check_retired_credential_connection in retired_credentials::sealed_connection_matches_the_stored_service
}

fn check_retired_credential_material(key: &str, other: &str)
    requires
        other@ != key@,
{
    let exact = retired_credential_material_matches(false, key, key, 2, Some(2), true);
    let double = retired_credential_material_matches(true, key, key, 2, Some(2), true);
    let foreign = retired_credential_material_matches(false, other, key, 2, Some(2), true);
    let stale = retired_credential_material_matches(false, key, key, 1, Some(2), true);
    let unknown = retired_credential_material_matches(false, key, key, 2, None, true);
    let connection = retired_credential_material_matches(false, key, key, 2, Some(2), false);
    assert(exact && !double && !foreign && !stale && !unknown && !connection); // checks retired_credential_material_rule with check_retired_credential_material in retired_credentials::one_credential_with_the_exact_key_and_generation_is_removed
}

fn check_retired_credential_revocation(key: &str, other: &str)
    requires
        other@ != key@,
{
    let exact = retired_credential_revocation_matches(false, true, key, key, Some(2));
    let double = retired_credential_revocation_matches(true, true, key, key, Some(2));
    let unqualified = retired_credential_revocation_matches(false, false, key, key, Some(2));
    let foreign = retired_credential_revocation_matches(false, true, other, key, Some(2));
    let unknown = retired_credential_revocation_matches(false, true, key, key, None);
    assert(exact && !double && !unqualified && !foreign && !unknown); // checks retired_credential_revocation_rule with check_retired_credential_revocation in retired_credentials::one_revocation_with_a_known_generation_is_removed
}

fn check_retired_credential_delete() {
    let one = retired_credential_delete_applied(1);
    let none = retired_credential_delete_applied(0);
    let two = retired_credential_delete_applied(2);
    assert(one && !none && !two); // checks retired_credential_delete_rule with check_retired_credential_delete in retired_credentials::removal_needs_one_acknowledgement
}

}
