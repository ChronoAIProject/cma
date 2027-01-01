use cma_sandbox_contract::ingress_budget::ReservationBundle;

pub type BridgeMutex<T> = super::acp_mutex::BridgeMutex<T, ReservationBundle>;
