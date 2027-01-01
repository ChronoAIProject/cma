use cma_sandbox_adapter::hosted_acp_shared::{self, SharedAdmission};
#[cfg(test)]
use std::sync::Arc;
use crate::ingress_budget::{
    sizing, AdmissionRefusal, AllocationPlan, IngressClass, IngressOwnershipPolicy, SharedOwned,
};

pub(in crate::hosted) type Shared<T> = hosted_acp_shared::Shared<T, SharedOwned<T>>;

#[cfg(test)]
#[path = "acp_shared_tests.rs"]
mod tests;
