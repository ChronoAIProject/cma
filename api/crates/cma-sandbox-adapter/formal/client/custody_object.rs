use cma_sandbox_adapter::permanent_custody::object_policy::{
    custody_object_allowed, CustodyObjectObservation,
};
use vstd::prelude::*;

verus! {

pub fn check_custody_object(
    observed: CustodyObjectObservation<'_>,
    bucket: &str,
    name: &str,
    size: u64,
) {
    let ghost observed_bucket = match observed.bucket { Some(actual) => Some(actual@), None => None };
    let ghost observed_name = match observed.name { Some(actual) => Some(actual@), None => None };
    let ghost refusal = observed_bucket != Some(bucket@) || observed_name != Some(name@)
        || observed.event_hold != Some(true)
        || observed.deleted_field || observed.kms_field || observed.customer_encryption_field
        || observed.size != Some(size) || observed.generation.is_none()
        || observed.generation == Some(0) || size >= 67_108_865;
    let allowed = custody_object_allowed(observed, bucket, name, size);
    assert(allowed == !refusal); // checks custody_object_rule with check_custody_object in permanent_custody::tests::object_receipt_requires_live_cleartext_provider_identity
}

fn at_limit(generation: Option<u64>) -> (ret: CustodyObjectObservation<'static>)
    ensures
        ret.bucket matches Some(name) && name@ == "archive-fixture"@,
        ret.name matches Some(name) && name@ == "object"@,
        ret.event_hold == Some(true), !ret.deleted_field, !ret.kms_field,
        !ret.customer_encryption_field, ret.size == Some(67_108_864),
        ret.generation == generation,
{
    CustodyObjectObservation {
        bucket: Some("archive-fixture"),
        name: Some("object"),
        event_hold: Some(true),
        deleted_field: false,
        kms_field: false,
        customer_encryption_field: false,
        size: Some(67_108_864),
        generation,
    }
}

pub fn check_object_generation_examples() {
    let exact = custody_object_allowed(at_limit(Some(1)), "archive-fixture", "object", 67_108_864);
    let zero = custody_object_allowed(at_limit(Some(0)), "archive-fixture", "object", 67_108_864);
    let wrong_size = custody_object_allowed(at_limit(Some(1)), "archive-fixture", "object", 67_108_865);
    assert(exact && !zero && !wrong_size);
}

}
