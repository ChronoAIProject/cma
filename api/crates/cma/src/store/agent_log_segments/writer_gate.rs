//! Compatibility exports for the existing gate callers.
#[cfg(test)]
pub(in crate::store) use cma_core_store::agent_log_segments::writer_gate::{
    read, replace, select_and_fence, slots, Policy,
};
pub(in crate::store) use cma_core_store::agent_log_segments::writer_gate::{
    GateName, GateRecord, COLLECTION,
};
