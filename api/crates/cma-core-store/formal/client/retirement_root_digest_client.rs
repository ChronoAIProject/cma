use cma_core_store::retirement_archive::model_rules::{
    digest_encoded_roots_one_answer,
    archive_root_digest_rule,
};
use cma_core_store::retirement_archive::model_rules::digest_encoded_roots;
use vstd::prelude::*;

verus! {

pub fn roots_digest_requires_encoding_and_keeps_the_same_input(bytes: u64) {
    let missing = digest_encoded_roots::<u64, u64>(None,
        |value: u64| -> (fingerprint: u64) requires false, ensures fingerprint == value, { value });
    let fingerprint = |value: u64| -> (fingerprint: u64) ensures fingerprint == value, { value };
    assert(fingerprint.ensures((bytes,), bytes));
    assert(fingerprint.ensures((37u64,), 37u64));
    let retained = digest_encoded_roots(Some(bytes), fingerprint);
    assert(missing is None && retained == Some(bytes)); // checks archive_root_digest_rule with roots_digest_requires_encoding_and_keeps_the_same_input in exclusion_receipt_requires_the_original_roots_and_all_authority_fields

    let literal = digest_encoded_roots(Some(37u64), fingerprint);
    assert(literal == Some(37));
}

proof fn digest_encoded_roots_has_unique_result<T, D, F: FnOnce(T) -> D>(
    serialized: Option<T>,
    digest: F,
    one: Option<D>,
    other: Option<D>,
)
    requires
        digest_encoded_roots_one_answer(serialized, digest),
        archive_root_digest_rule(serialized, digest, one),
        archive_root_digest_rule(serialized, digest, other),
    ensures
        one == other,
{
}

}
