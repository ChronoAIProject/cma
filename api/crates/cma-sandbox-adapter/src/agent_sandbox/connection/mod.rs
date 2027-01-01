//! Build Kubernetes clients with pinned transport and native retry.
use std::{future::Future, time::Duration};

use cma_runtime_wire::runtime_failure::WireValueError;
use kube::{api::PostParams, Api};

mod discovery_policy;
mod remote;
pub mod retry;

pub use discovery_policy::next_discovery_attempt;
pub use remote::config_policy;
pub use remote::{
    metadata_ascii_fold, metadata_chunk_fits, metadata_component_matches, metadata_refresh_delay,
    metadata_reply_allowed, metadata_target_allowed, metadata_token_allowed,
    metadata_token_is_fresh, resolve_kubernetes_connection, MetadataPreDispatchError,
    NativeKubernetesConnection, RemoteKubernetesAuth, RemoteKubernetesConfig,
};

// formal: blocked — Build the kube service with the configured retry layer. | kube and Tower | Install the existing retry policy when enabled and send through the original transport. | agent_sandbox::connection::remote::metadata::tests::standard_client_retries_only_enabled_reads
pub fn standard_client(mut config: kube::Config) -> kube::Result<kube::Client> {
    let retry_enabled = std::mem::take(&mut config.default_retry);
    // Count below the retry layer so each resend is its own attempt.
    let builder = kube::client::ClientBuilder::try_from(config)?
        .with_layer(&crate::kube_requests::KubeRequestLayer);
    if retry_enabled {
        // The default builder erases its service type. A buffer lets the
        // retry layer share that single transport across attempts.
        Ok(builder
            .with_layer(&tower::buffer::BufferLayer::new(1024))
            .with_layer(&retry::layer())
            .build())
    } else {
        Ok(builder.build())
    }
}

// formal: blocked — Serialize the requested resource through kube and mark that request for one send. | Serde and kube request builder | Preserve the prepared POST and the extension consumed by the existing retry layer. | home_creation::home_creation_effect_routes_preserve_evidence
pub fn single_create_request<K>(
    api: &Api<K>,
    desired: &K,
) -> Result<http::Request<Vec<u8>>, WireValueError>
where
    K: kube::Resource + Clone + serde::Serialize + serde::de::DeserializeOwned,
{
    let body = serde_json::to_vec(desired)
        .map_err(|_| WireValueError::Rejected("invalid Create provider request".into()))?;
    let mut request = kube::core::Request::new(api.resource_url())
        .create(&PostParams::default(), body)
        .map_err(|_| WireValueError::Rejected("invalid Create provider POST".into()))?;
    request.extensions_mut().insert("create");
    request.extensions_mut().insert(retry::SingleCreateDispatch);
    Ok(request)
}

/// The complete check normally takes well under a second. The first request of
/// a new Pod can stay without an answer, while a later one on a new connection
/// succeeds, so replace a silent attempt early.
const ATTEMPT_LIMIT: Duration = Duration::from_secs(2);

/// Repeat only a read that gave no answer. An API error is an answer.
// formal: core — Retry only a silent read under the checked attempt limit. | Tokio clock and Kubernetes read future | native_connection::native_discovery_repeats_only_unanswered_reads | agent_sandbox::connection::discovery_policy::next_discovery_attempt
pub async fn read_discovery<T, F>(
    resource: &'static str,
    request: impl Fn() -> F,
) -> Option<kube::Result<T>>
where
    F: Future<Output = kube::Result<T>>,
{
    let mut attempt = 1;
    loop {
        // Dropping the attempt also closes its unanswered connection.
        match tokio::time::timeout(ATTEMPT_LIMIT, request()).await {
            Ok(answer) => return Some(answer),
            Err(_) => tracing::warn!(
                resource,
                attempt,
                "Kubernetes API discovery gave no answer in time"
            ),
        }
        attempt = next_discovery_attempt(attempt)?;
    }
}
