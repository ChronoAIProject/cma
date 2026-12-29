//! Grant required by the receiving service for request-audit writes.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("audit_writer_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const AUDIT_WRITE_PERMISSION: &str = "cma:gateway:audit:write";

/// Rule — Require the exact audit-write grant for audit requests alone.
#[cfg_attr(verus_keep_ghost, verus_spec(required => ensures audit_grant_rule(audit, required)))]
pub fn required_audit_grant(audit: bool) -> Option<&'static str> {
    if audit {
        Some(AUDIT_WRITE_PERMISSION)
    } else {
        None
    }
}

/// Rule — Satisfy an optional grant through exact membership in the supplied labels.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures required_grant_present(names@, required, allowed)))]
pub fn has_required_grant(names: &[String], required: Option<&str>) -> bool {
    let Some(permission) = required else {
        return true;
    };
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= names.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] names@[i])@ != permission@,
        decreases names.len() - index
    ))]
    while index < names.len() {
        if names[index].as_str() == permission {
            return true;
        }
        index += 1;
    }
    false
}
