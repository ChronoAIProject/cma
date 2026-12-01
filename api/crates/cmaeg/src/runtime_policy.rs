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

mod refresh;

pub(crate) fn platform(
    config: &crate::Config,
    auth: &crate::service_auth::ServiceAuth,
) -> Result<Option<(Arc<SnapshotCell>, refresh::Worker)>, &'static str> {
    use crate::effective_config::{self as capture, registry::CMAEG_RUNTIME_SWITCH_SOURCE};
    use std::env::VarError;
    let input = capture::unicode(&CMAEG_RUNTIME_SWITCH_SOURCE);
    let origin = capture::origin(&input);
    match input.as_deref() {
        Ok("environment") | Err(VarError::NotPresent) => {
            capture::record(|recorder| {
                recorder.resolve_label(&CMAEG_RUNTIME_SWITCH_SOURCE, 0, origin)
            });
            Ok(None)
        }
        Ok("platform") => {
            capture::record(|recorder| {
                recorder.resolve_label(&CMAEG_RUNTIME_SWITCH_SOURCE, 1, origin)
            });
            refresh::Refresh::new(config, auth).map(|refresh| Some(refresh.start()))
        }
        _ => Err("CMAEG_RUNTIME_SWITCH_SOURCE must be environment or platform"),
    }
}

pub(crate) fn providers(
    config: &crate::Config,
    service_auth: crate::service_auth::ServiceAuth,
    tracking: Option<crate::worker_credentials::WorkerCredentials>,
) -> Result<
    (
        Arc<crate::providers::ProviderClient>,
        Option<refresh::Worker>,
    ),
    Box<dyn std::error::Error + Send + Sync>,
> {
    let provider = crate::providers::ProviderClient::from_config(config)?
        .with_service_auth(service_auth.clone())
        .with_worker_credentials(tracking);
    if let Some((cell, worker)) = platform(config, &service_auth)? {
        return Ok((Arc::new(provider.with_runtime_policy(cell)), Some(worker)));
    }
    Ok((Arc::new(provider), None))
}

#[cfg(feature = "test-support")]
pub(crate) mod fixture;

#[cfg(test)]
#[path = "runtime_policy/environment_tests.rs"]
mod environment_tests;
