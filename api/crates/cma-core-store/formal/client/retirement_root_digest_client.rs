use cma_core_store::retirement_archive::model_rules::digest_encoded_roots;
use vstd::prelude::*;

verus! {

pub fn roots_digest_requires_encoding_and_keeps_the_same_input(bytes: u64) {
    let missing = digest_encoded_roots::<u64, u64>(None,
        |value: u64| -> (fingerprint: u64) requires false, ensures fingerprint == value, { value });
    let retained = digest_encoded_roots(Some(bytes),
        |value: u64| -> (fingerprint: u64) ensures fingerprint == value, { value });
    assert(missing is None && retained == Some(bytes)); // checks archive_root_digest_rule with roots_digest_requires_encoding_and_keeps_the_same_input in exclusion_receipt_requires_the_original_roots_and_all_authority_fields

    let literal = digest_encoded_roots(Some(37u64),
        |value: u64| -> (fingerprint: u64) ensures fingerprint == value, { value });
    assert(literal == Some(37));
}

}
