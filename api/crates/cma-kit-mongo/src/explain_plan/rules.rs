#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

use crate::migrations::rules::migration_position;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StageKind {
    Index,
    Branch,
    Unsupported,
}

/// Rule — An index stage takes precedence. A missing stage or an admitted branch stage may continue.
#[cfg_attr(verus_keep_ghost, verus_spec(kind => ensures stage_kind_rule(stage, indexes, branches, kind)))]
pub fn stage_kind(stage: Option<&str>, indexes: &[&str], branches: &[&str]) -> StageKind {
    let Some(stage) = stage else {
        return StageKind::Branch;
    };
    if field_allowed(indexes, stage) {
        StageKind::Index
    } else if field_allowed(branches, stage) {
        StageKind::Branch
    } else {
        StageKind::Unsupported
    }
}

/// Rule — An index leaf must name the expected index and have no recognized child field.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures leaf_verified_rule(matches, has_children, valid)))]
pub fn leaf_verified(matches: bool, has_children: bool) -> bool {
    matches && !has_children
}

/// Rule — An index name must be present and exactly equal to the requested name.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures index_name_rule(name, expected, matches)))]
pub fn index_name_matches(name: Option<&str>, expected: &str) -> bool {
    match name {
        Some(name) => name == expected,
        None => false,
    }
}

/// Rule — A key field is public exactly when it is in the caller's literal allowlist.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures field_allowed_rule(fields, field, allowed)))]
pub fn field_allowed(fields: &[&str], field: &str) -> bool {
    migration_position(fields, field).is_some()
}

/// Rule — A key direction may be positive one or negative one.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures direction_allowed_rule(direction, allowed)))]
pub fn direction_allowed(direction: i64) -> bool {
    direction == -1 || direction == 1
}

/// Rule — A public label has at most 64 bytes and uses uppercase ASCII, digits or underscore.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures label_allowed_rule(bytes, allowed)))]
pub fn label_allowed(bytes: &[u8]) -> bool {
    if bytes.len() > 64 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(), bytes.len() <= 64,
            forall|i: int| 0 <= i < index ==> public_label_byte(#[trigger] bytes@[i]),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !matches!(byte, b'A'..=b'Z' | b'0'..=b'9' | b'_') {
            return false;
        }
        index += 1;
    }
    true
}
