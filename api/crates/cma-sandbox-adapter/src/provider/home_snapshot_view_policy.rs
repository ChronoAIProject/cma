#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("home_snapshot_view_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(prefix => ensures home_view_name_prefix_rule(digest@, prefix)))]
pub fn home_view_name_prefix(digest: &[u8]) -> Option<&[u8]> {
    if digest.len() < 52 {
        None
    } else {
        Some(&digest[..52])
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(distinct => ensures distinct_home_view_name_rule(name, source, distinct)))]
pub fn distinct_home_view_name(name: &str, source: &str) -> bool {
    name != source
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeViewBinding<'a> {
    Releasing,
    Pending,
    Bound(&'a str),
    Conflict,
}

// Kubernetes v1.32.0 staging/src/k8s.io/api/core/v1/types.go defines ClaimPending and ClaimBound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_view_binding_rule(deleting, phase, volume, result)))]
pub fn home_view_binding<'a>(
    deleting: bool, phase: Option<&str>, volume: Option<&'a str>,
) -> HomeViewBinding<'a> {
    if deleting {
        HomeViewBinding::Releasing
    } else if phase.is_none() || phase == Some("Pending") {
        HomeViewBinding::Pending
    } else if phase == Some("Bound") {
        match volume {
            Some(volume) => HomeViewBinding::Bound(volume),
            None => HomeViewBinding::Conflict,
        }
    } else {
        HomeViewBinding::Conflict
    }
}

// Rust char::is_whitespace uses Unicode White_Space and char::is_control uses General Category Cc.
// https://doc.rust-lang.org/1.96.1/std/primitive.char.html#method.is_whitespace
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures home_view_volume_name_rule(text@, valid)))]
pub fn home_view_volume_name_valid(text: &[char]) -> bool {
    if text.is_empty() || text[0].is_whitespace() || text[text.len() - 1].is_whitespace() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant text@.len() > 0,
            !whitespace(text@[0]),
            !whitespace(text@[text@.len() - 1]),
            index <= text@.len(),
            forall |i: int| 0 <= i < index ==> !home_view_control_scalar(#[trigger] text@[i]),
        decreases text@.len() - index
    ))]
    while index < text.len() {
        let scalar = text[index] as u32;
        if scalar <= 0x1f || (0x7f <= scalar && scalar <= 0x9f) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(home_view_control_scalar(text@[index as int]));
                assert(!home_view_volume_name_rule(text@, true)) by {
                    if home_view_volume_name_rule(text@, true) {
                        assert(!home_view_control_scalar(text@[index as int]));
                    }
                };
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct HomeViewMetadata<'a> {
    pub namespace: Option<&'a str>,
    pub name: Option<&'a str>,
    pub controller: Option<&'a str>,
    pub owner_count: usize,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures home_view_metadata_rule(expected, observed, matches)))]
pub fn home_view_metadata_matches(expected: HomeViewMetadata<'_>, observed: HomeViewMetadata<'_>) -> bool {
    expected.namespace == observed.namespace
        && expected.name == observed.name
        && expected.controller == observed.controller
        && observed.owner_count == 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures home_view_annotation_rule(expected, observed, matches)))]
pub fn home_view_annotations_match(expected: Option<&str>, observed: Option<&str>) -> bool {
    expected == observed
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct HomeViewReference<'a> {
    pub group: Option<&'a str>,
    pub kind: &'a str,
    pub name: &'a str,
    pub namespace: Option<&'a str>,
}

// Kubernetes v1.32.0 staging/src/k8s.io/api/core/v1/types.go defines PersistentVolumeFilesystem.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures home_view_policy_rule(
    mode, selector_present, attributes, namespace, expected, observed, matches
)))]
pub fn home_view_policy_matches(
    mode: Option<&str>,
    selector_present: bool,
    attributes: Option<&str>,
    namespace: Option<&str>,
    expected: Option<HomeViewReference<'_>>,
    observed: Option<HomeViewReference<'_>>,
) -> bool {
    if (mode.is_some() && mode != Some("Filesystem")) || selector_present || attributes.is_some() {
        return false;
    }
    match (expected, observed) {
        (_, None) => true,
        (Some(expected), Some(observed)) => {
            expected.group == observed.group
                && expected.kind == observed.kind
                && expected.name == observed.name
                && (observed.namespace.is_none() || observed.namespace == namespace)
        }
        (None, Some(_)) => false,
    }
}
