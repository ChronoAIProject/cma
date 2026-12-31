//! Decision rules for the domain-backed process settings.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("domain_config_decision_spec.rs");

use crate::access_config_decision::{http_origin_valid, OriginParts};

// Rule — Treat only an absent or empty setting as unset and preserve every supplied byte.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures nonempty_setting_rule(raw, selected),
))]
pub fn nonempty_setting(raw: Option<&str>) -> Option<&str> {
    let value = raw?;
    let byte_count = value.len();
    if byte_count == 0 {
        None
    } else {
        Some(value)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TaskExperienceSource<'a> {
    Default,
    Configured { contents: &'a str },
}

// Rule — Only an absent task experience setting selects the default policy.
#[cfg_attr(verus_keep_ghost, verus_spec(source =>
    ensures task_experience_source_rule(raw, source),
))]
pub fn task_experience_source(raw: Option<&str>) -> TaskExperienceSource<'_> {
    match raw {
        None => TaskExperienceSource::Default,
        Some(contents) => TaskExperienceSource::Configured { contents },
    }
}

// Rule — Replica relay addresses are bounded HTTP(S) origins with a root path.
#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures replica_origin_rule(raw, parts, valid),
))]
pub fn replica_origin_valid(raw: &str, parts: &OriginParts<'_>) -> bool {
    raw.len() <= 2_048 && parts.path == "/" && http_origin_valid(parts)
}

// Rule — The two ASCII spaces divide the setting into three fields in order.
#[cfg_attr(verus_keep_ghost, verus_spec(separators =>
    ensures legal_terms_separators_rule(raw@, separators),
))]
pub fn legal_terms_separators(raw: &[u8]) -> Option<(usize, usize)> {
    let mut first = None;
    let mut second = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= raw.len(),
            second.is_some() ==> first.is_some() && first.unwrap() < second.unwrap(),
            first.is_some() ==> first.unwrap() < index,
            second.is_some() ==> second.unwrap() < index,
            forall|i: int| 0 <= i < index ==>
                (#[trigger] raw@[i] == 32) == (first == Some(i as usize) || second == Some(i as usize)),
        decreases raw.len() - index,
    ))]
    while index < raw.len() {
        if raw[index] == b' ' {
            if first.is_none() {
                first = Some(index);
            } else if second.is_none() {
                second = Some(index);
            } else {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(raw@[first.unwrap() as int] == 32);
                    assert(raw@[second.unwrap() as int] == 32);
                    assert forall|left: int, right: int| #[trigger] only_two_spaces(raw@, left, right)
                        implies false by {
                        assert(raw@[first.unwrap() as int] == 32);
                        assert(raw@[second.unwrap() as int] == 32);
                        assert(raw@[index as int] == 32);
                    };
                }
                return None;
            }
        }
        index += 1;
    }
    match (first, second) {
        (Some(first), Some(second)) => Some((first, second)),
        _ => {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert forall|left: int, right: int| #[trigger] only_two_spaces(raw@, left, right)
                    implies false by {
                    assert(raw@[left] == 32);
                    assert(raw@[right] == 32);
                };
            }
            None
        }
    }
}
