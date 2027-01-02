//! Route the stored Delete finality document after the settled operation is qualified.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("finality_shape_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FinalityShape {
    Undispatched,
    Offline,
    Provider,
    Refused,
}

#[cfg_attr(verus_keep_ghost, verus_spec(shape => ensures delete_finality_shape_rule(kind, fields, sandbox_fence, shape)))]
pub fn delete_finality_shape(
    kind: Option<&str>,
    fields: usize,
    sandbox_fence: Option<i64>,
) -> FinalityShape {
    if matches!(kind, Some(kind) if kind == "undispatched") {
        if fields == 1 {
            FinalityShape::Undispatched
        } else {
            FinalityShape::Refused
        }
    } else if matches!(kind, Some(kind) if kind == "offline") {
        if fields == 2 && matches!(sandbox_fence, Some(fence) if fence > 0) {
            FinalityShape::Offline
        } else {
            FinalityShape::Refused
        }
    } else {
        FinalityShape::Provider
    }
}
