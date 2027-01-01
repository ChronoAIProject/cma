verus! {

pub open spec fn pending_registration_rule(admitted: bool, entries: usize, duplicate: Option<bool>, allowed: bool) -> bool {
    allowed <==> !admitted || (entries != 128 && duplicate == Some(false))
}

pub open spec fn descriptor_layout_expansion_rule(bytes: usize, result: Option<usize>) -> bool {
    match result {
        Some(size) => size as int == 4 * bytes as int,
        None => 4 * bytes as int > usize::MAX as int,
    }
}

pub open spec fn handshake_descriptor_add_rule(total: usize, bytes: usize, result: Option<usize>) -> bool {
    match result {
        Some(size) => size as int == total as int + bytes as int,
        None => total as int + bytes as int > usize::MAX as int,
    }
}

pub open spec fn rpc_correlation_bytes_rule(namespace: usize, result: Option<usize>) -> bool {
    match result {
        Some(size) => size as int == if namespace as int + 32 < 77 { 77 } else { namespace as int + 32 },
        None => namespace as int + 32 > usize::MAX as int,
    }
}

}
