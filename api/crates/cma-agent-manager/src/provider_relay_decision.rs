//! Scope provider relay endpoints and exact configured binding IDs.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_relay_decision_spec.rs");

use crate::access_config_decision::has_byte_prefix;

// Rule — Relay binding IDs are exactly bnd_ followed by 32 lowercase hex digits.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures relay_binding_id_rule(id@, valid)))]
#[allow(
    clippy::byte_char_slices,
    reason = "explicit prefix bytes are visible to Verus"
)]
pub fn relay_binding_id_valid(id: &[u8]) -> bool {
    if id.len() != 36 || !has_byte_prefix(id, &[b'b', b'n', b'd', b'_']) {
        return false;
    }
    let mut index = 4;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            id.len() == 36, 4 <= index <= 36,
            id@.take(4) =~= seq![98u8, 110, 100, 95],
            forall|i: int| 4 <= i < index ==> relay_hex(#[trigger] id@[i]),
        decreases 36 - index
    ))]
    while index < 36 {
        if !matches!(id[index], b'0'..=b'9' | b'a'..=b'f') {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Check every configured ID and limit the original list to 1–32 entries.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures relay_bindings_rule(bindings@, valid)))]
pub fn relay_bindings_valid(bindings: &[String]) -> bool {
    if bindings.is_empty() || bindings.len() > 32 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            1 <= bindings.len() <= 32, index <= bindings.len(),
            forall|i: int| 0 <= i < index
                ==> canonical_relay_binding(vstd::utf8::encode_utf8((#[trigger] bindings@[i])@)),
        decreases bindings.len() - index
    ))]
    while index < bindings.len() {
        let binding: &str = &bindings[index];
        if !relay_binding_id_valid(binding.as_bytes()) {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Match the canonical source and the configured Gateway relay route, excluding self-relay.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures relay_endpoint_rule(source, canonical, upstream, public_origin@, valid),
))]
#[allow(
    clippy::byte_char_slices,
    reason = "explicit route suffix bytes are visible to Verus"
)]
pub fn relay_endpoints_valid(
    source: &str,
    canonical: &str,
    upstream: &str,
    public_origin: &[u8],
) -> bool {
    if source != canonical || source == upstream {
        return false;
    }
    let destination = upstream.as_bytes();
    let suffix: &[u8] = &[
        b'/', b'e', b'v', b'e', b'n', b't', b'-', b'g', b'a', b't', b'e', b'w', b'a', b'y', b'/',
        b'm', b'c', b'p',
    ];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(suffix@ =~= relay_suffix());
    }
    if !has_byte_prefix(destination, public_origin)
        || destination.len() - public_origin.len() != suffix.len()
    {
        return false;
    }
    let start = public_origin.len();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= suffix.len(), start == public_origin.len(),
            destination.len() == start + suffix.len(),
            destination@ == vstd::utf8::encode_utf8(upstream@),
            crate::access_config_decision::starts_with_bytes(destination@, public_origin@),
            suffix@ == relay_suffix(),
            forall|i: int| 0 <= i < index ==> destination@[start + i] == #[trigger] suffix@[i],
        decreases suffix.len() - index
    ))]
    while index < suffix.len() {
        if destination[start + index] != suffix[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!(vstd::utf8::encode_utf8(upstream@) =~= public_origin@ + relay_suffix())) by {
                    let expected = public_origin@ + relay_suffix();
                    let offset = start + index;
                    assert(destination@[offset] != suffix@[index as int]);
                    assert(expected[offset] == relay_suffix()[index as int]);
                    assert(relay_suffix()[index as int] == suffix@[index as int]);
                };
            }
            return false;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert forall|i: int| 0 <= i < destination.len()
            implies destination@[i] == (public_origin@ + relay_suffix())[i] by {
            if i < start {
                assert(destination@[i] == public_origin@[i]);
            } else {
                let offset = i - start;
                assert(destination@[start + offset] == suffix@[offset]);
            }
        }
        assert(destination@ =~= public_origin@ + relay_suffix());
    }
    true
}

use crate::gateway_config_decision::gateway_origin_end;
use crate::process_endpoint_decision::{https_endpoint_valid, EndpointParts};

// Rule — Admit a relay only for a clean HTTPS source, the canonical Gateway destination and valid original bindings.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures relay_target_rule(parts, source, canonical, upstream, origin@, bindings@, valid),
))]
pub fn relay_target_valid(
    parts: &EndpointParts<'_>,
    source: &str,
    canonical: &str,
    upstream: &str,
    origin: &[u8],
    bindings: &[String],
) -> bool {
    if !https_endpoint_valid(parts) {
        return false;
    }
    let end = gateway_origin_end(origin);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert forall|other: usize| #[trigger] gateway_origin_end_rule(origin@, other)
            implies other == end by {
            if other < end {
                assert(origin@[end as int - 1] == 47);
            } else if end < other {
                assert(origin@[other as int - 1] == 47);
            }
        };
    }
    relay_endpoints_valid(source, canonical, upstream, &origin[..end])
        && relay_bindings_valid(bindings)
}
