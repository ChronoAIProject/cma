//! Qualification of retained native snapshot evidence.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("native_home_snapshot_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_retains_evidence_rule(previous, current, result)))]
pub fn snapshot_retains_evidence(previous: Option<&str>, current: Option<&str>) -> bool {
    match previous {
        None => true,
        Some(previous) => matches!(current, Some(current) if previous == current),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_ready_progress_rule(previous, current, result)))]
pub fn snapshot_ready_progress(previous: bool, current: bool) -> bool {
    !previous || current
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_requires_source_rule(creation_time, result)))]
pub fn snapshot_requires_source(creation_time: Option<&str>) -> bool {
    creation_time.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SnapshotContentLookup<'a> {
    Named(&'a str),
    Pending,
    MissingReadyContent,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_content_lookup_rule(content, ready, result)))]
pub fn snapshot_content_lookup(content: Option<&str>, ready: bool) -> SnapshotContentLookup<'_> {
    match content {
        Some(content) => SnapshotContentLookup::Named(content),
        None if ready => SnapshotContentLookup::MissingReadyContent,
        None => SnapshotContentLookup::Pending,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_has_ready_handle_rule(ready, handle, result)))]
pub fn snapshot_has_ready_handle(ready: bool, handle: Option<&str>) -> bool {
    !ready || handle.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_label_syntax_rule(bytes, first, last, result)))]
pub fn snapshot_label_syntax(bytes: usize, first: Option<u8>, last: Option<u8>) -> bool {
    1 <= bytes
        && bytes <= 63
        && matches!(first, Some(first) if first.is_ascii_alphanumeric())
        && matches!(last, Some(last) if last.is_ascii_alphanumeric())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_label_byte_rule(byte, result)))]
pub fn snapshot_label_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_subdomain_rule(bytes, labels_valid, result)))]
pub fn snapshot_subdomain(bytes: usize, labels_valid: bool) -> bool {
    1 <= bytes && bytes <= 253 && labels_valid
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_identity_text_rule(value, trimmed, contains_control, result)))]
pub fn snapshot_identity_text(value: &str, trimmed: &str, contains_control: bool) -> bool {
    !value.is_empty() && value == trimmed && !contains_control
}

// Kubernetes API StatusReasonAlreadyExists uses HTTP 409.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_already_exists_rule(code, reason, result)))]
pub fn snapshot_already_exists(code: u16, reason: &str) -> bool {
    code == 409 && reason == "AlreadyExists"
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_exact_fields_rule(observed, expected, result)))]
pub fn snapshot_exact_fields(
    observed: (Option<&str>, Option<&str>, Option<&str>),
    expected: (&str, &str, &str),
) -> bool {
    matches!(observed, (Some(name), Some(namespace), Some(uid))
        if name == expected.0 && namespace == expected.1 && uid == expected.2)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_object_identity_rule(observed, expected, deleting, owned, result)))]
pub fn snapshot_object_identity(
    observed: (Option<&str>, Option<&str>, Option<&str>),
    expected: (&str, &str),
    deleting: bool,
    owned: bool,
) -> bool {
    !deleting
        && !owned
        && matches!(observed, (Some(namespace), Some(name), Some(uid))
            if namespace == expected.0 && name == expected.1 && !uid.is_empty())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_request_matches_rule(observed, expected, same_spec, result)))]
pub fn snapshot_request_matches(observed: Option<&str>, expected: &str, same_spec: bool) -> bool {
    same_spec && matches!(observed, Some(annotation) if annotation == expected)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_epoch_is_present_rule(epoch, result)))]
pub fn snapshot_epoch_is_present(epoch: u64) -> bool {
    epoch > 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_namespace_matches_rule(actual, expected, result)))]
pub fn snapshot_namespace_matches(actual: &str, expected: &str) -> bool {
    actual == expected
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_source_matches_rule(namespace, uid, deleting, expected_namespace, expected_uid, result)))]
pub fn snapshot_source_matches(
    namespace: Option<&str>,
    uid: Option<&str>,
    deleting: bool,
    expected_namespace: &str,
    expected_uid: &str,
) -> bool {
    !deleting
        && matches!((namespace, uid), (Some(namespace), Some(uid))
        if namespace == expected_namespace && uid == expected_uid)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_ready_evidence_rule(ready, creation_time, content_name, content_uid, handle, result)))]
pub fn snapshot_ready_evidence(
    ready: bool,
    creation_time: Option<&str>,
    content_name: Option<&str>,
    content_uid: Option<&str>,
    handle: Option<&str>,
) -> bool {
    !ready
        || (creation_time.is_some()
            && content_name.is_some()
            && content_uid.is_some()
            && handle.is_some())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_transition_identity_rule(previous_name, name, previous_uid, uid, result)))]
pub fn snapshot_transition_identity(
    previous_name: &str,
    name: &str,
    previous_uid: &str,
    uid: &str,
) -> bool {
    previous_name == name && previous_uid == uid
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_content_uid_rule(deleting, uid, result)))]
pub fn snapshot_content_uid(deleting: bool, uid: Option<&str>) -> Result<&str, &'static str> {
    if deleting {
        Err("native snapshot content is deleting")
    } else {
        match uid {
            Some(uid) if !uid.is_empty() => Ok(uid),
            _ => Err("native snapshot content lacks identity"),
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_observation_name_rule(name, expected, result)))]
pub fn snapshot_observation_name(name: &str, expected: &str) -> bool {
    name == expected
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_content_pair_rule(name, uid, valid_name, valid_uid, result)))]
pub fn snapshot_content_pair(
    name: Option<&str>,
    uid: Option<&str>,
    valid_name: bool,
    valid_uid: bool,
) -> bool {
    match (name, uid) {
        (None, None) => true,
        (Some(_), Some(_)) => valid_name && valid_uid,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_handle_has_content_rule(handle, content, valid_handle, result)))]
pub fn snapshot_handle_has_content(
    handle: Option<&str>,
    content: Option<&str>,
    valid_handle: bool,
) -> bool {
    handle.is_none() || (content.is_some() && valid_handle)
}
