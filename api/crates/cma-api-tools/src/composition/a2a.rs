//! Agent Manager A2A composition.

use cma_api_rest::{InterfaceProfile, Operation};

pub use crate::a2a::A2aInterface;

use super::TOOL_PROBLEMS;

// formal: no decision — Forward the supplied public base with the fixed public problem renderer.
pub fn router(public_base: &str) -> axum::Router {
    crate::a2a::router(public_base, TOOL_PROBLEMS)
}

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
