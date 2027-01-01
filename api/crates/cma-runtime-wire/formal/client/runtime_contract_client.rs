use cma_runtime_wire::capabilities::runtime_contract_label_matches;
use vstd::prelude::*;

verus! {

pub fn runtime_label(found: Option<&str>, expected: &str) {
    let result = runtime_contract_label_matches(found, expected);
    let exact = runtime_contract_label_matches(Some("4"), "4");
    let alternate = runtime_contract_label_matches(Some("04"), "4");
    let missing = runtime_contract_label_matches(None, "4");
    assert(result == (match found { None => false, Some(value) => value@ == expected@ }) && exact && !alternate && !missing); // checks runtime_contract_label_rule with runtime_contract_client::runtime_label in capabilities::runtime_contract_label_preserves_exact_identity
}

}
