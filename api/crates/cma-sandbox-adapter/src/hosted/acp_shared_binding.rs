use cma_sandbox_contract::ingress_budget::SharedOwned;

pub type Shared<T> = super::acp_shared::Shared<T, SharedOwned<T>>;
