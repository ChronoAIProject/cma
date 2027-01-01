//! Checked sizing used by the original admission call sites.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_output_rules_spec.rs");

// Rule — Check the exact maximum bytes of each acknowledgement identity field.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ack_identity_fits_rule(stream_bytes, conversation_bytes, payload_id_bytes, result)))]
pub fn ack_identity_fits(stream_bytes: usize, conversation_bytes: usize, payload_id_bytes: usize) -> bool {
    stream_bytes <= 36 && conversation_bytes <= 1024 && payload_id_bytes <= 64
}

// Rule — Reserve one extra in-flight copy and preserve the original overflow refusal order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ack_copy_bytes_rule(capacity, source_bytes, result)))]
pub fn ack_copy_bytes(capacity: usize, source_bytes: usize) -> Option<usize> {
    capacity.checked_add(1)?.checked_mul(source_bytes)
}
