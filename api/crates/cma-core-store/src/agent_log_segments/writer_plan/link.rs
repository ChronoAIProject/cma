//! Predecessor and projection fields of the published head.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("link_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct HeadLink<Digest> {
    pub previous_seal: Option<Digest>,
    pub lifetime_count: i64,
    pub projection_through: i64,
}

// Rule — Link the head to the seal returned for this publication, or retain its predecessor on append.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures writer_head_link_rule(last_seq, previous_seal, published_seal, result)))]
pub fn head_link<Digest>(
    last_seq: i64,
    previous_seal: Option<Digest>,
    published_seal: Option<Digest>,
) -> HeadLink<Digest> {
    let previous_seal = match published_seal {
        Some(digest) => Some(digest),
        None => previous_seal,
    };
    HeadLink {
        previous_seal,
        lifetime_count: last_seq,
        projection_through: last_seq,
    }
}
