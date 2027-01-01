#[cfg(not(test))]
pub(crate) use cma_agent_manager::worker_supervision::spawn;
#[cfg(test)]
pub(crate) use cma_agent_manager::worker_supervision::LOOP_GRACE;
pub(crate) use cma_agent_manager::worker_supervision::{
    discover, idle_discovery_ticker, Activity, Reconciliation, Workers, DISCOVERY_DEADLINE,
};

#[cfg(test)]
mod fault;
#[cfg(test)]
pub(crate) use fault::{panic_next_poll, spawn, stall_next_poll};
#[cfg(test)]
mod service_fault_tests;
#[cfg(test)]
pub(crate) use service_fault_tests::startup_recovery_with_owned_completion;
