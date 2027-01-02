//! Recognize a concrete Sandbox identity in a stored resource activity target.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("activity_target_rules_spec.rs");

/// Return the exact nonempty ASCII Sandbox ID inside a resource target.
#[cfg_attr(verus_keep_ghost, verus_spec(range =>
    ensures erasure_activity_target_rule(kind, value@, range),
))]
pub fn sandbox_activity_range(kind: Option<&str>, value: &[u8]) -> Option<(usize, usize)> {
    let prefix: &[u8] = &[b's', b'a', b'n', b'd', b'b', b'o', b'x', b':'];
    let suffix: &[u8] = &[b':', b'e', b'v', b'e', b'n', b't', b's'];
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(prefix@ =~= sandbox_activity_prefix());
        assert(suffix@ =~= sandbox_activity_suffix());
    }
    let Some(activity_kind) = kind else {
        return None;
    };
    if activity_kind != "resource" || value.len() < prefix.len() {
        return None;
    }
    let mut checked = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant checked <= prefix.len() <= value.len(),
            kind == Some(activity_kind), activity_kind@ == "resource"@,
            prefix@ == sandbox_activity_prefix(), suffix@ == sandbox_activity_suffix(),
            activity_window_matches(value@, 0, prefix@, checked as int),
        decreases prefix.len() - checked,
    ))]
    while checked < prefix.len() {
        if value[checked] != prefix[checked] {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(!activity_window_matches(value@, 0, prefix@, prefix.len() as int)) by {
                    if activity_window_matches(value@, 0, prefix@, prefix.len() as int) {
                        assert(value@[checked as int] == prefix@[checked as int]);
                    }
                }
            }
            return None;
        }
        checked += 1;
    }
    let start = prefix.len();
    let mut end = value.len();
    if value.len() - start >= suffix.len() {
        let offset = value.len() - suffix.len();
        let mut checked = 0;
        let mut ends_with_suffix = true;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant checked <= suffix.len(), offset + suffix.len() == value.len(),
                start <= offset, suffix@ == sandbox_activity_suffix(),
                ends_with_suffix ==> activity_window_matches(value@, offset as int, suffix@, checked as int),
                !ends_with_suffix ==> !activity_window_matches(value@, offset as int, suffix@, suffix.len() as int),
            decreases suffix.len() - checked,
        ))]
        while checked < suffix.len() && ends_with_suffix {
            ends_with_suffix = value[offset + checked] == suffix[checked];
            #[cfg(verus_keep_ghost)]
            proof! {
                if !ends_with_suffix {
                    assert(!activity_window_matches(value@, offset as int, suffix@, suffix.len() as int)) by {
                        if activity_window_matches(value@, offset as int, suffix@, suffix.len() as int) {
                            assert(value@[(offset + checked) as int] == suffix@[checked as int]);
                        }
                    }
                }
            }
            checked += 1;
        }
        if ends_with_suffix {
            end = offset;
        }
    }
    #[cfg(verus_keep_ghost)]
    proof! {
        assert(end == sandbox_activity_end(value@));
    }
    if start == end {
        return None;
    }
    let mut index = start;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant start == prefix.len(), start < end <= value.len(), start <= index <= end,
            kind == Some(activity_kind), activity_kind@ == "resource"@,
            prefix@ == sandbox_activity_prefix(),
            activity_window_matches(value@, 0, prefix@, prefix.len() as int),
            end == sandbox_activity_end(value@),
            forall |i: int| start <= i < index ==> activity_id_byte(#[trigger] value@[i]),
        decreases end - index,
    ))]
    while index < end {
        if !matches!(value[index], b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-') {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(!activity_id_byte(value@[index as int]));
            }
            return None;
        }
        index += 1;
    }
    Some((start, end))
}
