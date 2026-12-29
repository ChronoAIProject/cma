use cma_types::operation_keys as keys;
use vstd::prelude::*;

verus! {
pub fn check_effect_fields() {
    let fields = keys::effect_inputs("r:é", "op", "17", keys::Effect::Credential);
    assert(fields@.map_values(|field: &str| field@) =~= seq!["r:é"@, "op"@, "17"@, "credential"@, "mint"@]); // checks effect_fields with key_inputs_client::check_effect_fields in checks::operations::stored_operation_key_recipes
    let supervisor = keys::effect_inputs("r:é", "op", "17", keys::Effect::Supervisor("apply"));
    let pool = keys::effect_inputs("r:é", "op", "17", keys::Effect::PoolClaim);
    assert(supervisor@[3]@ == "supervisor"@ && supervisor@[4]@ == "apply"@);
    assert(pool@[3]@ == "warm_pool"@ && pool@[4]@ == "claim_lease"@);
}

pub fn check_funding_fields() {
    let fields = keys::funding_inputs("r:é", "op", "17", "3");
    assert(fields@.map_values(|field: &str| field@) =~= seq!["r:é"@, "op"@, "17"@, "funding"@, "operation"@, "3"@]); // checks funding_fields with key_inputs_client::check_funding_fields in checks::operations::stored_operation_key_recipes
}

pub fn check_reservation_fields() {
    let fields = keys::reservation_inputs("parent", "2");
    assert(fields@.map_values(|field: &str| field@) =~= seq!["funding"@, "reservation"@, "parent"@, "2"@]); // checks reservation_fields with key_inputs_client::check_reservation_fields in checks::operations::stored_operation_key_recipes
}

pub fn check_provider_fields() {
    let fields = keys::provider_inputs("r:é", "op", "17", "apply", "partition", "5");
    assert(fields@.map_values(|field: &str| field@) =~= seq!["r:é"@, "op"@, "17"@, "provider"@, "apply"@, "partition"@, "5"@]); // checks provider_fields with key_inputs_client::check_provider_fields in checks::operations::stored_operation_key_recipes
}

pub fn check_compensation_fields() {
    let fields = keys::compensation_inputs("r:é", "op", "17", "home_storage_release", "apply", "partition");
    assert(fields@.map_values(|field: &str| field@) =~= seq!["r:é"@, "op"@, "17"@, "compensation"@, "home_storage_release"@, "apply"@, "partition"@]); // checks compensation_fields with key_inputs_client::check_compensation_fields in checks::operations::stored_operation_key_recipes
}

pub fn check_debt_fields() {
    let input = keys::debt_input("r:é", "home_storage_release", "17");
    proof {
        reveal_strlit("cma:v2:debt:r:é:home_storage_release:17");
        reveal_strlit("cma:v2:debt:");
        reveal_strlit("r:é");
        reveal_strlit("home_storage_release");
        reveal_strlit("17");
        reveal_strlit(":");
        assert("cma:v2:debt:r:é:home_storage_release:17"@
            =~= "cma:v2:debt:"@ + "r:é"@ + ":"@ + "home_storage_release"@ + ":"@ + "17"@)
            by(compute);
    }
    assert(input@ == "cma:v2:debt:r:é:home_storage_release:17"@); // checks debt_fields with key_inputs_client::check_debt_fields in checks::operations::stored_operation_key_recipes
}
}
