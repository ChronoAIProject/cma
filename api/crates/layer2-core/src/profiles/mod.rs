//! Profile compatibility paths and core-owned profile orchestration.

mod authoring_bridge;

pub mod authoring {
    pub use super::authoring_bridge::*;
}

pub use cma_platform::profiles::*;
