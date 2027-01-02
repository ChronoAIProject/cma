use vstd::string::StringSliceAdditionalSpecFns;

verus! {

broadcast use vstd::std_specs::hash::group_hash_axioms;

pub open spec fn auth_counter_rule(value: u64, next: Option<u64>) -> bool {
    match next {
        Some(counter) => counter as int == value as int + 1 && counter <= 9_223_372_036_854_775_807,
        None => value >= 9_223_372_036_854_775_807,
    }
}

pub open spec fn browser_expiry_rule(remaining_nanos: Option<u128>, live: bool) -> bool {
    live == exists |nanos: u128| remaining_nanos == Some(nanos) && nanos > 0
}

pub open spec fn browser_admission_wait_rule(
    waited_nanos: u128,
    allowance_nanos: u128,
    fits: bool,
) -> bool {
    fits == (waited_nanos <= allowance_nanos)
}

pub open spec fn identifier_byte_rule(byte: u8) -> bool {
    (b'A' <= byte <= b'Z') || (b'a' <= byte <= b'z') || (b'0' <= byte <= b'9')
        || byte == b'-' || byte == b'_' || byte == b'.'
}

pub open spec fn identifier_bytes_rule(bytes: Seq<u8>) -> bool {
    forall |i: int| 0 <= i < bytes.len() ==> identifier_byte_rule(#[trigger] bytes[i])
}

pub open spec fn provider_key_id_rule(bytes: Seq<u8>) -> bool {
    1 <= bytes.len() <= 256 && identifier_bytes_rule(bytes)
}

pub open spec fn scope_key_ids_rule(ids: Seq<String>) -> bool {
    &&& ids.len() <= 1000
    &&& forall |i: int| 0 <= i < ids.len() ==> provider_key_id_rule(vstd::utf8::encode_utf8((#[trigger] ids[i])@))
    &&& forall |i: int, j: int| #![trigger ids[i], ids[j]]
        0 <= i < j < ids.len() ==> ids[i]@ != ids[j]@
}

pub open spec fn token_byte_rule(byte: u8) -> bool {
    (b'0' <= byte <= b'9') || (b'A' <= byte <= b'F') || (b'a' <= byte <= b'f')
}

pub open spec fn issued_token_rule(bytes: Seq<u8>) -> bool {
    bytes.len() == 64
        && forall |i: int| 0 <= i < bytes.len() ==> token_byte_rule(#[trigger] bytes[i])
}

pub open spec fn redirect_byte_rule(byte: u8) -> bool {
    identifier_byte_rule(byte) || byte == b'~'
}

pub open spec fn redirect_segment_rule(bytes: Seq<u8>) -> bool {
    bytes.len() > 0
        && !(bytes =~= seq![b'.'])
        && !(bytes =~= seq![b'.', b'.'])
        && forall |i: int| 0 <= i < bytes.len() ==> redirect_byte_rule(#[trigger] bytes[i])
}

pub open spec fn confirmation_budget_rule(failures: u8, available: bool) -> bool {
    available == (failures <= 4)
}

pub open spec fn worker_permission_rule(
    audit: bool,
    audit_write: bool,
    manage_bindings: bool,
    manage_records: bool,
    allowed: bool,
) -> bool {
    allowed == match (audit, audit_write) {
        (true, false) => false,
        _ => manage_bindings && manage_records,
    }
}

pub open spec fn origin_name_rule(origin: &str, candidate: &String) -> bool {
    candidate@ =~= origin@
}

pub open spec fn browser_origin_rule(
    origin: Option<&str>,
    extra_header: bool,
    configured: &[String],
) -> bool {
    match origin {
        None => false,
        Some(origin) => !extra_header && exists |i: int| #![trigger configured@[i]] 0 <= i < configured@.len()
            && origin_name_rule(origin, &configured@[i]),
    }
}

pub open spec fn bearer_expiry_rule(expiry: Option<(u64, u32)>) -> bool {
    match expiry {
        None => true,
        Some((seconds, nanos)) => 0 < seconds && nanos == 0
            && 1_000 * seconds as int <= 9_223_372_036_854_775_807,
    }
}

pub open spec fn proxy_field_length_rule(length: usize) -> bool {
    1 <= length <= 256
}

pub open spec fn proxy_grant_length_rule(
    issuer: usize,
    service: usize,
    assertion: usize,
    subject: usize,
    incarnation: usize,
) -> bool {
    1 <= issuer <= 2048
        && proxy_field_length_rule(service)
        && proxy_field_length_rule(assertion)
        && proxy_field_length_rule(subject)
        && proxy_field_length_rule(incarnation)
}

pub open spec fn agent_key_prefix_rule(value: Seq<u8>) -> bool {
    let original = seq![b'n', b'y', b'x', b'_'];
    let versioned = seq![b'n', b'y', b'x', b'i', b'd', b'_', b'a', b'g', b'_'];
    original.is_prefix_of(value) || versioned.is_prefix_of(value)
}

}
