use cma_service_auth::{has_key_prefix, service_key_prefix};
use vstd::prelude::*;

verus! {
pub fn check_service_key_prefix() {
    let raw_short: [u8; 8] = [b'n', b'y', b'x', b'i', b'd', b'_', b'a', b'g'];
    let raw_exact: [u8; 9] = [b'n', b'y', b'x', b'i', b'd', b'_', b'a', b'g', b'_'];
    let raw_longer: [u8; 5] = [b'n', b'y', b'x', b'_', b'!'];
    let raw_prefixed: [u8; 5] = [b'!', b'n', b'y', b'x', b'_'];
    let short = has_key_prefix(&raw_short);
    let exact = has_key_prefix(&raw_exact);
    let longer = has_key_prefix(&raw_longer);
    let prefixed = has_key_prefix(&raw_prefixed);
    assert(!short && exact && longer && !prefixed); // checks service_key_prefix as key_prefix with prefix::check_service_key_prefix in service_key_prefix_preserves_exact_initial_ascii_bytes
    assert(service_key_prefix(seq![b'n', b'y', b'x', b'i', b'd', b'_', b'a', b'g'], false));
    assert(service_key_prefix(seq![b'n', b'y', b'x', b'i', b'd', b'_', b'a', b'g', b'_'], true));
    assert(!service_key_prefix(seq![b'n', b'y', b'x', b'i', b'd', b'_', b'a', b'g', b'_'], false));
    assert(service_key_prefix(seq![b'n', b'y', b'x', b'_', b'!'], true));
    assert(service_key_prefix(seq![b'!', b'n', b'y', b'x', b'_'], false));
}
}
