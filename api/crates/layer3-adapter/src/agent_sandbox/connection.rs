//! Layer 3 facade for the native Kubernetes transport.
use crate::Result;

pub(super) use cma_sandbox_adapter::connection::MetadataPreDispatchError;
pub use cma_sandbox_adapter::connection::{
    standard_client, NativeKubernetesConnection, RemoteKubernetesAuth, RemoteKubernetesConfig,
};

pub async fn resolve_kubernetes_connection(
    remote: Option<&RemoteKubernetesConfig>,
) -> Result<NativeKubernetesConnection> {
    cma_sandbox_adapter::connection::resolve_kubernetes_connection(remote)
        .await
        .map_err(Into::into)
}
