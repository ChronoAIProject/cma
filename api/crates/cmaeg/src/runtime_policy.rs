use cma_runtime_policy::{RuntimeSwitchKey, Scope, SnapshotCell};
use std::sync::Arc;

pub(crate) fn environment(
    config: &crate::Config,
    diagnostics: bool,
) -> Result<Arc<SnapshotCell>, crate::providers::ProviderError> {
    use RuntimeSwitchKey::{GatewayContextDiagnostics, GatewayContextRetry, OutboundMessages};
    let values = [
        (GatewayContextDiagnostics, diagnostics),
        (GatewayContextRetry, config.turns.context_retry_enabled),
        (OutboundMessages, config.outbound_messages_writes_enabled),
    ]
    .into_iter()
    .collect();
    SnapshotCell::environment(Scope::EventGateway, values)
        .map(Arc::new)
        .map_err(|_| {
            crate::providers::ProviderError::InvalidRequest("invalid Gateway runtime policy".into())
        })
}
