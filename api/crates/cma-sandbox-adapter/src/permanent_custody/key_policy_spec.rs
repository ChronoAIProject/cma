verus! {

pub open spec fn custody_operation_rule(original: &str, canonical: &str, allowed: bool) -> bool {
    allowed <==> original@ == canonical@ && original@ != "00000000-0000-0000-0000-000000000000"@
}

pub open spec fn custody_key_parts_rule(parts: Seq<&str>, key: Option<(&str, &str)>) -> bool {
    if parts.len() == 3 && parts[0]@ == "retirement-v1"@ {
        key == Some((parts[1], parts[2]))
    } else {
        key is None
    }
}

pub open spec fn custody_key_owner_rule(operation: &str, expected: &str, allowed: bool) -> bool {
    !allowed <==> operation@ != expected@
}

pub open spec fn custody_read_fields_rule(
    key_digest: &str, expected_digest: &str, generation: Option<u64>, size: u64, allowed: bool,
) -> bool {
    !allowed <==> (
        key_digest@ != expected_digest@
        || generation.unwrap_or(0) == 0
        || size > MAX_OBJECT_BYTES
    )
}

pub open spec fn custody_key_admission_rule(operation: &str, canonical: &str, content_allowed: bool, allowed: bool) -> bool {
    allowed == (custody_operation_rule(operation, canonical, true) && content_allowed)
}

}
