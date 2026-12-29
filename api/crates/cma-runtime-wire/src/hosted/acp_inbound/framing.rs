use crate::byte_sink::ByteSink;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("framing_spec.rs");

// Rule — Append the permission domain followed immediately by the unchanged locator bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures permission_locator_encoding(old(sink).written(), final(sink).written(), locator.spec_bytes()),
))]
pub fn encode_permission_locator(sink: &mut impl ByteSink, locator: &str) {
    sink.append(b"chrono-hosted-permission-v1\0");
    sink.append(locator.as_bytes());
}
