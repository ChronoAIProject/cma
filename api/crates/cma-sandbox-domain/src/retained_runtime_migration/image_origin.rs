//! Immutable image selection recorded at Sandbox creation.

use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("image_origin_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum SandboxRuntimeImageOrigin {
    ManagedDesktop,
    ManagedMachine,
    UserSelected,
}

/// Preserve the optional origin, including the historical absence of a selection.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures runtime_image_origin_equality_rule(current, next, equal)))]
pub fn runtime_image_origin_preserved(
    current: Option<SandboxRuntimeImageOrigin>,
    next: Option<SandboxRuntimeImageOrigin>,
) -> bool {
    use SandboxRuntimeImageOrigin::{ManagedDesktop, ManagedMachine, UserSelected};
    matches!(
        (current, next),
        (None, None)
            | (Some(ManagedDesktop), Some(ManagedDesktop))
            | (Some(ManagedMachine), Some(ManagedMachine))
            | (Some(UserSelected), Some(UserSelected))
    )
}
