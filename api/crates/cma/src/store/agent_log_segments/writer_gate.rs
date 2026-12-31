//! Compatibility exports for the existing gate callers.
pub(in crate::store) use cma_core_store::agent_log_segments::writer_gate::{
    read, GateName, GateRecord, COLLECTION,
};
#[cfg(test)]
pub(in crate::store) use cma_core_store::agent_log_segments::writer_gate::{
    replace, select_and_fence, slots, Policy,
};
