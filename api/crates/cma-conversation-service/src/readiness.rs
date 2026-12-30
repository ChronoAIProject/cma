//! Command readiness rules for conversation execution and preparation.

pub use cma_sandbox_domain::readiness::{
    control_target_is_current, dispatchable_readback, equal_target_turn, lineage_readiness,
    preparation_route, CommandTarget, LineageFacts, LineageReadiness, PreparationRoute,
    ReadbackIdentity, ReadbackState,
};
