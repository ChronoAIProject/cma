//! Agent Manager A2A composition.

/// A2A profile used by the Agent Manager composition.
pub struct A2aInterface;

pub fn router(public_base: &str) -> axum::Router {
    cma_api_tools::a2a::router(public_base, crate::TOOL_PROBLEMS)
}

use crate::{InterfaceProfile, Operation};

impl InterfaceProfile for A2aInterface {
    // formal: no decision — Return the fixed a2a profile identifier.
    fn interface_id(&self) -> &'static str {
        "a2a"
    }

    // formal: no decision — Return the profile's static operation list.
    fn operations(&self) -> &'static [Operation] {
        &[]
    }
}

#[cfg(test)]
mod tests;
