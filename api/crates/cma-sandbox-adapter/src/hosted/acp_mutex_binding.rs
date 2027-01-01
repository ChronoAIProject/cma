use cma_sandbox_adapter::hosted_acp_mutex;
use crate::ingress_budget::ReservationBundle;
#[cfg(test)]
use crate::ingress_budget::{AdmissionRefusal, AllocationPlan, IngressClass, IngressOwnershipPolicy};

pub(in crate::hosted) type BridgeMutex<T> = hosted_acp_mutex::BridgeMutex<T, ReservationBundle>;

#[cfg(test)]
#[path = "acp_mutex_tests.rs"]
mod tests;
