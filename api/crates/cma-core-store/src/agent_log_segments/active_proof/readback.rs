#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("readback_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct HeadReadback<'a> {
    pub owner: &'a str,
    pub incarnation: &'a str,
    pub evidence_generation: &'a str,
    pub migration_id: &'a str,
    pub required_reader: &'a str,
    pub coordinates: [i64; 11],
    pub predecessor: Predecessor<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Predecessor<'a> {
    Absent,
    Tagged(u8, u8, &'a [u8]),
}

/// Keep the subtype family, its code and the bytes of a stored predecessor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    active_certificate_predecessor_rule(observed, result),
))]
pub fn predecessor(observed: Option<(bool, bool, u8, &[u8])>) -> Predecessor<'_> {
    match observed {
        None => Predecessor::Absent,
        Some((user_defined, reserved, code, bytes)) => {
            let family = match (user_defined, reserved) {
                (false, false) => 0,
                (true, false) => 1,
                (false, true) => 2,
                (true, true) => 3,
            };
            Predecessor::Tagged(family, code, bytes)
        }
    }
}

/// Head coordinates used for equal-revision certificate custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    active_certificate_head_readback_rule(certificate_agent, stored, captured, result),
))]
pub fn compare_heads(
    certificate_agent: &str,
    stored: HeadReadback<'_>,
    captured: HeadReadback<'_>,
) -> (bool, bool) {
    let same_incarnation = stored.incarnation == captured.incarnation;
    let same_scope = certificate_agent == captured.owner && same_incarnation;
    if stored.owner != captured.owner
        || !same_incarnation
        || stored.evidence_generation != captured.evidence_generation
        || stored.migration_id != captured.migration_id
        || stored.required_reader != captured.required_reader
    {
        return (same_scope, false);
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= 11,
            stored.owner@ == captured.owner@, stored.incarnation@ == captured.incarnation@,
            same_scope == (certificate_agent@ == captured.owner@ && stored.incarnation@ == captured.incarnation@),
            stored.evidence_generation@ == captured.evidence_generation@,
            stored.migration_id@ == captured.migration_id@, stored.required_reader@ == captured.required_reader@,
            forall|slot: int| 0 <= slot < index ==> #[trigger] stored.coordinates@[slot] == captured.coordinates@[slot],
        decreases 11 - index,
    ))]
    while index < 11 {
        if stored.coordinates[index] != captured.coordinates[index] {
            return (same_scope, false);
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(stored.coordinates@ =~= captured.coordinates@);
    }
    let equal = match (stored.predecessor, captured.predecessor) {
        (Predecessor::Absent, Predecessor::Absent) => true,
        (
            Predecessor::Tagged(stored_family, stored_tag, stored_bytes),
            Predecessor::Tagged(captured_family, captured_tag, captured_bytes),
        ) => {
            let same_tag = stored_family == captured_family && stored_tag == captured_tag;
            super::rules::certificate_digest_matches(same_tag, stored_bytes, captured_bytes)
        }
        _ => false,
    };
    (same_scope, equal)
}
