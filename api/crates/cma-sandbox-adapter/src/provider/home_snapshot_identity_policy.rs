#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("home_snapshot_identity_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures home_snapshot_class_rule(name@, valid)))]
pub fn home_snapshot_class_allowed(name: &[u8]) -> bool {
    if !name.is_empty() && (name[0] == b'-' || name[name.len() - 1] == b'-') {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= name@.len(),
            name@.len() == 0 || (name@[0] != b'-' && name@[name@.len() - 1] != b'-'),
            forall |i: int| 0 <= i < index ==> home_snapshot_class_byte(#[trigger] name@[i]),
        decreases name@.len() - index,
    ))]
    while index < name.len() {
        if !matches!(name[index], b'a'..=b'z' | b'0'..=b'9' | b'-') {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!home_snapshot_class_byte(name@[index as int]));
                assert(!home_snapshot_class_rule(name@, true)) by {
                    if home_snapshot_class_rule(name@, true) {
                        assert(home_snapshot_class_byte(name@[index as int]));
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
pub struct HomeSnapshotSpec<'a> {
    pub fields: usize,
    pub class: Option<&'a str>,
    pub source_fields: Option<usize>,
    pub source_pvc: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures home_snapshot_spec_rule(
    class, source_pvc, observed, matches
)))]
pub fn home_snapshot_spec_matches(
    class: &str, source_pvc: &str, observed: HomeSnapshotSpec<'_>,
) -> bool {
    observed.fields == 2
        && observed.class == Some(class)
        && observed.source_fields == Some(1)
        && observed.source_pvc == Some(source_pvc)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HomeSnapshotHealth {
    Releasing,
    CaptureFailed,
    ReadStatus,
}

#[cfg_attr(verus_keep_ghost, verus_spec(health => ensures home_snapshot_health_rule(deleting, controller_error, health)))]
pub fn home_snapshot_health(deleting: bool, controller_error: bool) -> HomeSnapshotHealth {
    if deleting {
        HomeSnapshotHealth::Releasing
    } else if controller_error {
        HomeSnapshotHealth::CaptureFailed
    } else {
        HomeSnapshotHealth::ReadStatus
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures home_snapshot_capture_rule(captured_at, ready, content, valid)))]
pub fn home_snapshot_capture_valid(captured_at: Option<&str>, ready: bool, content: Option<&str>) -> bool {
    if captured_at.is_none() {
        !ready
    } else {
        matches!(content, Some(name) if !name.is_empty())
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_snapshot_status_field_rule(observed, result)))]
pub fn home_snapshot_status_field<T>(observed: Option<Option<T>>) -> Result<Option<T>, ()> {
    match observed {
        None => Ok(None),
        Some(Some(value)) => Ok(Some(value)),
        Some(None) => Err(()),
    }
}
