//! This path accepts only a dedicated native proof producer. There is no fallback
//! to ordinary open/reconnect, context/settings replay or runtime replacement.
use std::future::Future;
use tokio::sync::mpsc;

use super::provider_capacity_policy::required_native_capacity_transport;
use cma_runtime_wire::agent_capacity_recovery::{
    CapacityRecoveryConfirmation, CapacityRecoveryRequest, CapacityRecoveryResult,
};

// formal: blocked — Validate the original request and invoke only the selected native producer once. | Wire request validation and native async transport | Preserve the original request error before transport selection, call required_native_capacity_transport and forward its selected producer's result unchanged. | hosted_capacity_recovery::native_driver_refuses_before_dispatch_and_invokes_once
pub async fn reattach<Transport, Channel, Update, Invoke, Reply>(
    transport: Option<Transport>,
    request: &CapacityRecoveryRequest,
    updates: mpsc::Sender<Update>,
    invoke: Invoke,
) -> CapacityRecoveryResult<(Channel, CapacityRecoveryConfirmation)>
where
    Invoke: FnOnce(Transport, mpsc::Sender<Update>) -> Reply,
    Reply: Future<Output = CapacityRecoveryResult<(Channel, CapacityRecoveryConfirmation)>>,
{
    request.validate()?;
    let transport = required_native_capacity_transport(transport)?;
    invoke(transport, updates).await
}
