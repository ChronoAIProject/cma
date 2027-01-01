verus! {

pub open spec fn recovery_carrier_size_rule(bytes: usize, allowed: bool) -> bool {
    allowed == (bytes <= 32_768)
}

pub open spec fn recovery_carrier_format_rule(version: Option<i64>, allowed: bool) -> bool {
    allowed == (version == Some(2))
}

pub open spec fn recovery_carrier_readable_rule(bytes: usize, version: Option<i64>, allowed: bool) -> bool {
    allowed <==> recovery_carrier_size_rule(bytes, true) && recovery_carrier_format_rule(version, true)
}

pub open spec fn recovery_carrier_identity_rule(
    stored_key: &str, stored_agent: &str, request_key: &str, request_agent: &str, allowed: bool,
) -> bool {
    allowed == ((stored_key@, stored_agent@) == (request_key@, request_agent@))
}

}
