use cma_core_store::credential_custody::rules::*;
use cma_types::StoreError;
use cma_core_store::rules::lower_hex_rule;
use cma_runtime_wire::nonblank_text_rule;
use vstd::prelude::*;

verus! {

fn check_unavailable_detail(message: String, error: &StoreError) {
    let ghost expected = message@;
    let failure = StoreError::Unavailable(message);
    let retry = unavailable_detail(&failure);
    let malformed = unavailable_detail(&StoreError::Malformed(String::new()));
    let missing = unavailable_detail(&StoreError::ReferenceUnavailable(String::new()));
    let changed = unavailable_detail(&StoreError::RevisionConflict { expected: 1, actual: 2 });
    assert(retry is Some && malformed is None && missing is None && changed is None); // checks unavailable_detail_rule with check_unavailable_detail in credential_custody::a_store_error_keeps_its_retryability
    assert(retry->Some_0@ == expected);
    let detail = unavailable_detail(error);
    assert((detail is Some) == (*error is Unavailable));
}

fn check_sealed_credential(name: &str, other: &str)
    requires other@ != name@,
{
    let own = sealed_credential(1, 1, (name, name));
    let renamed = sealed_credential(1, 1, (name, other));
    let form = sealed_credential(2, 1, (name, name));
    let zero = sealed_credential(1, 0, (name, other));
    let negative = sealed_credential(1, -1, (name, name));
    assert(own is Usable && renamed is Renamed && form is Unsupported && zero is Unsupported && negative is Unsupported); // checks sealed_credential_rule with check_sealed_credential in credential_custody::a_stored_credential_is_opened_only_under_its_own_name
}

fn check_waiting_revocation(name: &str, other: &str, blank: &str)
    requires other@ != name@, nonblank_text_rule(name@, true), nonblank_text_rule(blank@, false),
{
    let row = RevocationRow { schema: 1, sandbox: name, owner: name, key_valid: true, ids: (name, name) };
    let whole = waiting_revocation(row);
    let renamed = waiting_revocation(RevocationRow { ids: (name, other), ..row });
    let form = waiting_revocation(RevocationRow { schema: 2, ..row });
    assert(whole is Usable && renamed is Renamed && form is Unsupported); // checks waiting_revocation_rule with check_waiting_revocation in credential_custody::a_waiting_revocation_names_a_valid_key
    let sandbox = waiting_revocation(RevocationRow { sandbox: blank, ..row });
    let owner = waiting_revocation(RevocationRow { owner: blank, ..row });
    let key = waiting_revocation(RevocationRow { key_valid: false, ids: (name, other), ..row });
    assert(sandbox is Unsupported && owner is Unsupported && key is Unsupported);
}

fn check_recorded_secret(digest: &str, other: &str)
    requires other@ != digest@,
{
    proof {
        reveal_strlit("provided-");
        reveal_strlit("aa");
        reveal_strlit("bb");
        reveal_strlit("provided-aa");
    }
    let issued = recorded_secret_matches(RecordedSecret::Issued, None);
    let same = recorded_secret_matches(RecordedSecret::Digest(digest), Some(digest));
    let changed = recorded_secret_matches(RecordedSecret::Digest(digest), Some(other));
    let untaken = recorded_secret_matches(RecordedSecret::Digest(digest), None);
    assert(issued && same && !changed && !untaken); // checks recorded_secret_rule with check_recorded_secret in credential_custody::a_supplied_secret_has_the_recorded_digest
    let named = recorded_secret_matches(RecordedSecret::InKeyName("provided-aa"), Some("aa"));
    let foreign = recorded_secret_matches(RecordedSecret::InKeyName("provided-aa"), Some("bb"));
    let bare = recorded_secret_matches(RecordedSecret::InKeyName("aa"), Some("aa"));
    proof {
        assert("provided-aa"@ =~= "provided-"@ + "aa"@);
        assert(("provided-"@ + "bb"@)[9] == 'b');
        assert(("provided-"@ + "aa"@).len() == 11);
    }
    assert(named && !foreign && !bare);
}

fn check_credential_source() {
    let plain = credential_fits_source(true, false, None, true);
    let routed = credential_fits_source(true, true, Some(true), true);
    let supplied_route = credential_fits_source(true, false, Some(true), true);
    let broken_route = credential_fits_source(true, true, Some(false), true);
    let refused = credential_fits_source(false, true, None, true);
    let unproved = credential_fits_source(true, false, None, false);
    assert(plain && routed && !supplied_route && !broken_route && !refused && !unproved); // checks credential_source_rule with check_credential_source in credential_custody::only_a_credential_of_the_platform_has_a_route
}

fn check_usable_credential(name: &str, blank: &str, hex: &[u8], short: &[u8])
    requires
        nonblank_text_rule(name@, true),
        nonblank_text_rule(blank@, false),
        lower_hex_rule(hex@, true),
        lower_hex_rule(short@, false),
{
    let credential = CustodyCredential {
        sandbox: name, owner: name, generation: 1, key_valid: true, state_version: 1, fits_source: true,
        managed: true, issued: Some(5), expires: Some(6), fingerprint: hex,
    };
    let whole = credential_usable(credential);
    let sandbox = credential_usable(CustodyCredential { sandbox: blank, ..credential });
    let owner = credential_usable(CustodyCredential { owner: blank, ..credential });
    let generation = credential_usable(CustodyCredential { generation: 0, ..credential });
    let key = credential_usable(CustodyCredential { key_valid: false, ..credential });
    assert(whole && !sandbox && !owner && !generation && !key);
    let version = credential_usable(CustodyCredential { state_version: 0, ..credential });
    let source = credential_usable(CustodyCredential { fits_source: false, ..credential });
    let fingerprint = credential_usable(CustodyCredential { fingerprint: short, ..credential });
    assert(!version && !source && !fingerprint); // checks usable_credential_rule with check_usable_credential in credential_custody::a_credential_is_used_only_when_each_part_is_valid
    let undated = credential_usable(CustodyCredential { issued: None, managed: false, ..credential });
    let over = credential_usable(CustodyCredential { expires: Some(5), ..credential });
    let endless = credential_usable(CustodyCredential { expires: None, ..credential });
    let supplied = credential_usable(CustodyCredential { expires: None, managed: false, ..credential });
    assert(!undated && !over && !endless && supplied);
}

fn check_signed_generation() {
    let first = signed_generation(1);
    let last = signed_generation(0x7fff_ffff_ffff_ffff);
    let over = signed_generation(0x8000_0000_0000_0000);
    assert(first == Some(1i64) && last == Some(i64::MAX) && over is None); // checks signed_generation_rule with check_signed_generation in credential_custody::a_generation_is_stored_only_as_a_signed_number
}

fn check_direct_custody() {
    let supplied = direct_custody_admitted(false);
    let managed = direct_custody_admitted(true);
    assert(supplied && !managed); // checks direct_custody_rule with check_direct_custody in credential_custody::a_credential_of_the_platform_is_not_inserted_directly
}

}
