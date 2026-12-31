//! Validity checks for startup setting descriptors.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_NAME_BYTES: usize = 100;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_LABEL_BYTES: usize = 32;

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures crate::checked_descriptor_validity::identifier_rule(bytes@, max_bytes as int, accepted)))]
pub fn valid_identifier(bytes: &[u8], max_bytes: usize) -> bool {
    let length = bytes.len();
    if length == 0 || length > max_bytes {
        return false;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            length == bytes.len(),
            0 < length <= max_bytes,
            index <= length,
            forall |i: int| 0 <= i < index ==>
                crate::checked_descriptor_validity::identifier_byte(#[trigger] bytes@[i]),
        decreases length - index
    ))]
    while index < length {
        if !matches!(
            bytes[index],
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-'
        ) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures crate::checked_descriptor_validity::descriptor_rule(name, dependencies@, labels@, deferred, has_reason, accepted)))]
pub fn valid_descriptor(
    name: &str,
    dependencies: &[&str],
    labels: &[&str],
    deferred: bool,
    has_reason: bool,
) -> bool {
    if !valid_identifier(name.as_bytes(), MAX_NAME_BYTES) {
        return false;
    }

    let mut dependency_index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            crate::checked_descriptor_validity::name_rule(name),
            dependency_index <= dependencies.len(),
            forall |i: int| 0 <= i < dependency_index ==>
                crate::checked_descriptor_validity::name_rule(#[trigger] dependencies@[i]),
        decreases dependencies.len() - dependency_index
    ))]
    while dependency_index < dependencies.len() {
        let dependency = dependencies[dependency_index];
        if !valid_identifier(dependency.as_bytes(), MAX_NAME_BYTES) {
            return false;
        }
        dependency_index += 1;
    }

    let mut label_index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            crate::checked_descriptor_validity::name_rule(name),
            forall |i: int| 0 <= i < dependencies.len() ==>
                crate::checked_descriptor_validity::name_rule(#[trigger] dependencies@[i]),
            label_index <= labels.len(),
            forall |i: int| 0 <= i < label_index ==>
                crate::checked_descriptor_validity::label_rule(#[trigger] labels@[i]),
        decreases labels.len() - label_index
    ))]
    while label_index < labels.len() {
        let label = labels[label_index];
        if !valid_identifier(label.as_bytes(), MAX_LABEL_BYTES) {
            return false;
        }
        label_index += 1;
    }

    deferred == has_reason
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures crate::checked_descriptor_validity::label_at(labels@, index as int, result)))]
pub fn checked_label(labels: &[&'static str], index: usize) -> Option<&'static str> {
    if index >= labels.len() {
        return None;
    }
    let label = labels[index];
    if valid_identifier(label.as_bytes(), MAX_LABEL_BYTES) {
        Some(label)
    } else {
        None
    }
}

#[cfg(test)]
mod tests;
