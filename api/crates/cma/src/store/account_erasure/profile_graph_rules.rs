//! Owned revision selection in the retained Profile graph.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("profile_graph_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_owned_profile_rule(nested, outer, key, result)))]
pub fn first_owned_profile<T>(nested: Option<T>, outer: Option<T>, key: Option<T>) -> Option<T> {
    if nested.is_some() {
        nested
    } else if outer.is_some() {
        outer
    } else {
        key
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProfileRevisionObservation<'a> {
    pub collection: &'a str,
    pub kind: u8,
    pub stored_id: Option<&'a str>,
    pub nested_id: Option<&'a str>,
    pub stored_revision: Option<u64>,
    pub nested_revision: Option<u64>,
    pub key: Option<&'a str>,
    pub schema_valid: bool,
    pub content_document: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_revision_rule(owner_id, observation, result)))]
#[allow(clippy::question_mark)] // Keep strict presence checks explicit for Verus.
pub fn profile_revision(
    owner_id: &str,
    observation: ProfileRevisionObservation<'_>,
) -> Option<u64> {
    let Some(revision) = observation.nested_revision else {
        return None;
    };
    if revision == 0 || revision > u32::MAX as u64 {
        return None;
    }
    let collection = match observation.kind {
        0 => "sandbox_profile_revisions",
        1 => "workspace_profile_revisions",
        2 => "agent_profile_revisions",
        _ => return None,
    };
    if !observation.schema_valid
        || observation.collection != collection
        || observation.stored_id != Some(owner_id)
        || observation.nested_id != Some(owner_id)
        || observation.stored_revision != Some(revision)
        || !observation.content_document
    {
        return None;
    }
    let Some(key) = observation.key else {
        return None;
    };
    if profile_key_matches(owner_id, revision, key) {
        Some(revision)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures profile_key_rule(id, revision, key, result),
))]
#[allow(clippy::manual_range_contains)] // Keep the two verified ASCII bounds explicit.
pub fn profile_key_matches(id: &str, revision: u64, key: &str) -> bool {
    let prefix = id.as_bytes();
    let bytes = key.as_bytes();
    if bytes.len() < prefix.len() || bytes.len() - prefix.len() != 11 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= prefix.len(), bytes.len() - prefix.len() == 11,
            prefix@ == id.spec_bytes(), bytes@ == key.spec_bytes(),
            forall |i: int| 0 <= i < index ==> #[trigger] prefix@[i] == bytes@[i],
        decreases prefix.len() - index,
    ))]
    while index < prefix.len() {
        if prefix[index] != bytes[index] {
            return false;
        }
        index += 1;
    }
    if bytes[index] != b':' {
        return false;
    }
    let start = index + 1;
    let mut digit = 0;
    let mut decoded = 0_u64;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant digit <= 10, start == prefix.len() + 1, bytes.len() - prefix.len() == 11,
            prefix@ == id.spec_bytes(), bytes@ == key.spec_bytes(),
            bytes@[prefix.len() as int] == 58,
            bytes@.take(prefix.len() as int) =~= prefix@,
            decoded as int == profile_decimal_value(
                bytes@.skip(start as int).take(digit as int),
            ),
            (decoded as int) < profile_decimal_power(digit as nat),
            forall |i: int| 0 <= i < digit ==> 48 <= #[trigger] bytes@[start + i] <= 57,
        decreases 10 - digit,
    ))]
    while digit < 10 {
        let observed = bytes[start + digit];
        if observed < b'0' || observed > b'9' {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let suffix = bytes@.skip(start as int);
                assert(suffix[digit as int] == observed);
                assert(!(forall |i: int| 0 <= i < suffix.len() ==> 48 <= #[trigger] suffix[i] <= 57));
            }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(profile_decimal_power(10) == 10_000_000_000) by (compute);
            assert(profile_decimal_power(digit as nat) <= 10_000_000_000) by {
                assert(digit == 0 || digit == 1 || digit == 2 || digit == 3 || digit == 4 ||
                    digit == 5 || digit == 6 || digit == 7 || digit == 8 || digit == 9);
                reveal_with_fuel(profile_decimal_power, 12);
            }
            reveal_with_fuel(profile_decimal_power, 2);
            reveal_with_fuel(profile_decimal_value, 2);
            let suffix = bytes@.skip(start as int);
            let next = suffix.take(digit as int + 1);
            assert(next.drop_last() =~= suffix.take(digit as int));
            assert(next.last() == observed);
            assert(profile_decimal_value(next) == decoded as int * 10 + observed as int - 48);
        }
        decoded = decoded * 10 + u64::from(observed - b'0');
        digit += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let suffix = bytes@.skip(start as int);
        assert(suffix.take(digit as int) =~= suffix);
        assert forall |i: int| 0 <= i < suffix.len() implies 48 <= #[trigger] suffix[i] <= 57 by {
            assert(suffix[i] == bytes@[start + i]);
        }
        assert(profile_decimal_value(suffix) == decoded as int);
    }
    decoded == revision
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_reference_prefix_rule(id, result)))]
pub fn profile_reference_prefix(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.len() < 4 || bytes[3] != b'_' {
        return false;
    }
    matches!(
        (bytes[0], bytes[1], bytes[2]),
        (b'a', b'g', b'p') | (b'w', b'k', b'p') | (b's', b'b', b'p')
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_reference_rule(id, legacy, revision, result)))]
#[allow(clippy::question_mark)] // Keep primary ID and fallback refusal visible to Verus.
pub fn profile_reference<'a>(
    id: Option<&'a str>,
    legacy: Option<&'a str>,
    revision: Option<u64>,
) -> Option<(&'a str, u64)> {
    let id = match id {
        Some(id) => id,
        None => match legacy {
            Some(id) => id,
            None => return None,
        },
    };
    match revision {
        Some(revision) if profile_reference_prefix(id) => Some((id, revision)),
        _ => None,
    }
}
