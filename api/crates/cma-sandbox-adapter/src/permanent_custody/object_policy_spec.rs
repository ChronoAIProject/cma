verus! {

pub open spec fn custody_object_rule(
    observed: CustodyObjectObservation<'_>,
    bucket: &str,
    name: &str,
    size: u64,
    admitted: bool,
) -> bool {
    let bound = size <= 67_108_864;
    let identity = (observed.bucket matches Some(actual_bucket) && actual_bucket@ == bucket@)
        && (observed.name matches Some(actual_name) && actual_name@ == name@);
    let live = observed.event_hold == Some(true) && !observed.deleted_field
        && !observed.kms_field && !observed.customer_encryption_field;
    let receipt = observed.size == Some(size) && (observed.generation matches Some(value) && value > 0);
    admitted == (bound && identity && live && receipt)
}

}
