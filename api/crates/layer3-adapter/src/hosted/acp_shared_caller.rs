use crate::ingress_budget::SharedOwned;
#[cfg(test)]
use crate::ingress_budget::{
    AdmissionRefusal, AllocationPlan, IngressClass, IngressOwnershipPolicy,
};
use cma_sandbox_adapter::hosted_acp_shared;
#[cfg(test)]
use std::sync::Arc;

pub(in crate::hosted) type Shared<T> = hosted_acp_shared::Shared<T, SharedOwned<T>>;

#[cfg(test)]
#[path = "acp_shared_tests.rs"]
mod tests;
