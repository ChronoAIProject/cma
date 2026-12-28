#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("identifiers_spec.rs");

// Rule — Keep each present nonempty identifier with its original text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures optional_workspace_audit_id(id, result)))]
pub fn optional_identifier(id: Option<&str>) -> Option<&str> {
    match id {
        Some(id) if !id.is_empty() => Some(id),
        _ => None,
    }
}
