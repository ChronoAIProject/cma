#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum SandboxModelError {
    #[cfg_attr(
        not(verus_keep_ghost),
        error("invalid {resource} transition from {from} to {to}")
    )]
    InvalidTransition {
        resource: &'static str,
        from: &'static str,
        to: &'static str,
    },
    #[cfg_attr(not(verus_keep_ghost), error("invalid {field}"))]
    InvalidValue { field: &'static str },
    #[cfg_attr(
        not(verus_keep_ghost),
        error("{resource} prerequisite is not satisfied: {detail}")
    )]
    Prerequisite {
        resource: &'static str,
        detail: &'static str,
    },
}

impl SandboxModelError {
    // formal: no decision — Put the field name in the typed validation error unchanged.
    pub const fn invalid_value(field: &'static str) -> Self {
        Self::InvalidValue { field }
    }
}
