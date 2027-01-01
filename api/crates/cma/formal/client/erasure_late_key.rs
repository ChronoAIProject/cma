use cma::store::account_erasure::retirement_deferral::late_key_rules::{
    cleared_late_key, late_issuance_matches, late_key_connection, look_for_late_issuance,
    managed_material_key, LateKeyConnection, LateMaterial, RevocationCustody,
};
use vstd::prelude::*;

verus! {

fn each_retained_credential_stops_the_late_lookup() {
    let clear = look_for_late_issuance(true, false, false, false);
    let supplied = look_for_late_issuance(false, false, false, false);
    let current = look_for_late_issuance(true, true, false, false);
    let pending = look_for_late_issuance(true, false, true, false);
    let debt = look_for_late_issuance(true, false, false, true);
    assert(clear && !supplied && !current && !pending && !debt); // checks erasure_late_credential_lookup_rule with each_retained_credential_stops_the_late_lookup in store::account_erasure::retirement_deferral::late_key_rules_tests::only_empty_managed_custody_reads_late_issuance
}

fn foreign_or_unaccepted_issuance_cannot_supply_material() {
    let exact = late_issuance_matches(true, "owner", "owner");
    let foreign = late_issuance_matches(true, "owner", "other");
    let waiting = late_issuance_matches(false, "owner", "owner");
    assert(exact && !foreign && !waiting); // checks erasure_late_issuance_owner_rule with foreign_or_unaccepted_issuance_cannot_supply_material in store::account_erasure::retirement_deferral::late_key_rules_tests::only_the_matching_accepted_issuance_can_supply_material
}

fn late_material_preserves_the_exact_managed_key() {
    let legacy = managed_material_key(
        LateMaterial { sandbox: Some("sandbox"), owner: Some("owner"), generation: Some(2), source: None, key: Some("legacy") },
        "sandbox", "owner", 2,
    );
    let exact = managed_material_key(
        LateMaterial { sandbox: Some("sandbox"), owner: Some("owner"), generation: Some(2), source: Some(Ok(true)), key: Some("provider_key") },
        "sandbox", "owner", 2,
    );
    let missing = managed_material_key(
        LateMaterial { sandbox: Some("sandbox"), owner: Some("owner"), generation: Some(2), source: Some(Ok(true)), key: None },
        "sandbox", "owner", 2,
    );
    let supplied = managed_material_key(
        LateMaterial { sandbox: Some("sandbox"), owner: Some("owner"), generation: Some(2), source: Some(Ok(false)), key: Some("provider_key") },
        "sandbox", "owner", 2,
    );
    let unreadable = managed_material_key(
        LateMaterial { sandbox: Some("sandbox"), owner: Some("owner"), generation: Some(2), source: Some(Err(())), key: Some("damaged") },
        "sandbox", "owner", 2,
    );
    let bad_owner = managed_material_key(
        LateMaterial { sandbox: Some("sandbox"), owner: None, generation: Some(2), source: None, key: Some("key") },
        "sandbox", "owner", 2,
    );
    let bad_sandbox = managed_material_key(
        LateMaterial { sandbox: Some("foreign"), owner: Some("owner"), generation: Some(2), source: None, key: Some("key") },
        "sandbox", "owner", 2,
    );
    let bad_generation = managed_material_key(
        LateMaterial { sandbox: Some("sandbox"), owner: Some("owner"), generation: Some(3), source: None, key: Some("key") },
        "sandbox", "owner", 2,
    );
    let ghost gives_legacy = legacy matches Some(key) && key@ == "legacy"@;
    let ghost gives_managed = exact matches Some(key) && key@ == "provider_key"@;
    assert(gives_legacy && gives_managed && missing is None && supplied is None && unreadable is None && bad_owner is None && bad_sandbox is None && bad_generation is None); // checks erasure_late_material_key_rule with late_material_preserves_the_exact_managed_key in store::account_erasure::retirement_deferral::late_key_rules_tests::managed_material_returns_only_the_stored_key
}

fn only_the_exact_candidate_without_a_foreign_revocation_passes() {
    let allowed = cleared_late_key(
        7_u64, RevocationCustody { sandbox: Some("sandbox"), owner: Some("owner"), key: Some("key") },
        "sandbox", "owner", "key",
    );
    let foreign = cleared_late_key(
        7_u64, RevocationCustody { sandbox: Some("sandbox"), owner: Some("other"), key: Some("key") },
        "sandbox", "owner", "key",
    );
    let bad_owner = cleared_late_key(
        7_u64, RevocationCustody { sandbox: Some("sandbox"), owner: None, key: Some("key") },
        "sandbox", "owner", "key",
    );
    let bad_sandbox = cleared_late_key(
        7_u64, RevocationCustody { sandbox: None, owner: Some("owner"), key: Some("key") },
        "sandbox", "owner", "key",
    );
    let bad_key = cleared_late_key(
        7_u64, RevocationCustody { sandbox: Some("sandbox"), owner: Some("owner"), key: Some("other") },
        "sandbox", "owner", "key",
    );
    assert(allowed == Some(7_u64) && foreign is None && bad_owner is None && bad_sandbox is None && bad_key is None); // checks erasure_late_revocation_rule with only_the_exact_candidate_without_a_foreign_revocation_passes in store::account_erasure::retirement_deferral::late_key_rules_tests::foreign_revocation_refuses_the_exact_late_key
}

fn only_an_eligible_route_can_supply_the_bound_connection() {
    let no_pin = late_key_connection(None, None);
    let kept = late_key_connection(Some("pin"), None);
    let route = late_key_connection(None, Some(Ok("route")));
    let overlap = late_key_connection(Some("pin"), Some(Ok("pin")));
    let conflict = late_key_connection(Some("pin"), Some(Ok("foreign")));
    let invalid = late_key_connection(Some("pin"), Some(Err(())));
    let ghost exact_kept = kept matches LateKeyConnection::Use(Some(value)) && value@ == "pin"@;
    let ghost exact_route = route matches LateKeyConnection::Use(Some(value)) && value@ == "route"@;
    let ghost exact_overlap = overlap matches LateKeyConnection::Use(Some(value)) && value@ == "pin"@;
    assert((no_pin matches LateKeyConnection::Use(None)) && exact_kept && exact_route && exact_overlap && conflict is Refuse && invalid is Refuse); // checks erasure_late_key_connection_rule with only_an_eligible_route_can_supply_the_bound_connection in store::account_erasure::retirement_deferral::late_key_rules_tests::late_key_route_preserves_the_pin_or_binds_the_exact_service
}

}
