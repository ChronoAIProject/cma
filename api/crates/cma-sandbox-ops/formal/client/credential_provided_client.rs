use cma_sandbox_ops::credential_material::CredentialCustodyError;
use cma_sandbox_ops::credential_provided_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_supplied_replay_matches_rule(expected: SuppliedIdentity<'_>, observed: SuppliedIdentity<'_>) {
    let ghost owner = (expected.owner@, observed.owner@);
    let ghost bearer = (expected.bearer@, observed.bearer@);
    let matched = supplied_replay_matches(expected, observed);
    assert(matched ==> owner.0 == owner.1 && bearer.0 == bearer.1); // checks supplied_replay_matches_rule with credential_provided_client::check_supplied_replay_matches_rule in credential_provided::duplicate_supplied_key_requires_exact_durable_material
    let same = supplied_replay_matches(
        SuppliedIdentity { sandbox: "s", owner: "o", supplied_hash: Some("h"), grant_fingerprint: "g", bearer: "a" },
        SuppliedIdentity { sandbox: "s", owner: "o", supplied_hash: Some("h"), grant_fingerprint: "g", bearer: "a" },
    );
    assert(same);
    let changed = supplied_replay_matches(
        SuppliedIdentity { sandbox: "s", owner: "o", supplied_hash: Some("h"), grant_fingerprint: "g", bearer: "a" },
        SuppliedIdentity { sandbox: "s", owner: "o", supplied_hash: Some("h"), grant_fingerprint: "g", bearer: "b" },
    );
    assert(!changed);
}

pub fn check_supplied_insert_rule(result: Result<(), CredentialCustodyError>) {
    let ghost observed = result;
    let route = supplied_insert_route(result);
    assert(route is Readback ==> observed is Err && observed.unwrap_err() is Duplicate); // checks supplied_insert_rule with credential_provided_client::check_supplied_insert_rule in credential_provided::supplied_custody_reads_back_only_a_duplicate
    assert(observed is Err && observed.unwrap_err() is Duplicate ==> route is Readback);
    assert((route is Stored) <==> (observed is Ok));
    let stored = supplied_insert_route(Ok(()));
    let duplicate = supplied_insert_route(Err(CredentialCustodyError::Duplicate));
    let corrupt = supplied_insert_route(Err(CredentialCustodyError::Corrupt(String::new())));
    assert(stored is Stored && duplicate is Readback && corrupt is Unavailable);
}

pub fn check_supplied_readback_rule(result: Result<Option<u64>, CredentialCustodyError>) {
    let ghost observed = result;
    let route = supplied_readback_route(result);
    assert((route is Missing) <==> (observed is Ok && observed.unwrap().is_none())); // checks supplied_readback_rule with credential_provided_client::check_supplied_readback_rule in credential_provided::supplied_custody_reads_back_only_a_duplicate
    assert((route is Unavailable) <==> (observed is Err));
    assert(match route {
        SuppliedReadback::Present(material) => observed == Ok(Some(material)),
        _ => true,
    });
    assert(observed is Ok && observed.unwrap().is_some() ==> route is Present);
    let found = supplied_readback_route(Ok(Some(71u64)));
    assert(matches!(found, SuppliedReadback::Present(71)));
    let missing = supplied_readback_route(Ok(None::<u64>));
    let failed = supplied_readback_route::<u64>(Err(CredentialCustodyError::Duplicate));
    assert(missing is Missing && failed is Unavailable);
}

pub fn check_require_material_input_rule<T, E>(observed: Option<T>, refusal: E) {
    let ghost original = observed;
    let ghost missing = refusal;
    let result = require_material_input(observed, refusal);
    let admitted = require_material_input(Some(7_u64), 42_u64);
    let refused = require_material_input(None::<u64>, 42_u64);
    let ghost keeps_input = original.is_some() ==> result == Ok(original.unwrap());
    let ghost keeps_refusal = original.is_none() ==> result == Err(missing);
    assert(keeps_input && keeps_refusal && admitted == Ok(7_u64) && refused == Err(42_u64)); // checks require_material_input_rule with credential_provided_client::check_require_material_input_rule in credential_provided::material_uses_exact_binding_and_supplied_authority
}
}
