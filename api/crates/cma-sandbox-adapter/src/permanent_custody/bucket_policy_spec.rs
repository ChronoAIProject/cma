verus! {

pub open spec fn custody_bucket_rule(
    observation: CustodyBucketObservation<'_>, bucket: &str, operation: &str, allowed: bool,
) -> bool {
    let owns_bucket = observation.name@ == bucket@ && observation.operation@ == operation@;
    let preserves_objects = observation.default_hold == Some(true)
        && (observation.lifecycle_rules is None || observation.lifecycle_rules == Some(Some(0)));
    let independently_readable = observation.uniform_access == Some(true) && observation.prevention@ == "enforced"@
        && !observation.encryption_key_present;
    allowed == (owns_bucket && preserves_objects && independently_readable && observation.metageneration > 0)
}

pub open spec fn custody_bucket_name_byte(byte: u8) -> bool {
    b'0' <= byte <= b'9' || b'a' <= byte <= b'z' || byte == b'-'
}

pub open spec fn custody_bucket_name_rule(name: Seq<u8>, valid: bool) -> bool {
    valid == (
        3 <= name.len() <= 63
        && name.first() != b'-'
        && name.last() != b'-'
        && forall |i: int| 0 <= i < name.len() ==> custody_bucket_name_byte(#[trigger] name[i])
    )
}

}
