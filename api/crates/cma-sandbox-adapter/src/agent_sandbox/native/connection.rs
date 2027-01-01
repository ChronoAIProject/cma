//! Layer 3 facade for the native Kubernetes transport.
use crate::connection;

use cma_sandbox_contract::error::Result;

pub(super) use crate::connection::MetadataPreDispatchError;
pub use crate::connection::{
    standard_client, NativeKubernetesConnection, RemoteKubernetesAuth,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteKubernetesConfig {
    pub server: String,
    pub ca_file: String,
    pub auth: RemoteKubernetesAuth,
}

impl RemoteKubernetesConfig {
    pub fn validate(&self) -> Result<()> {
        self.as_adapter_config().validate().map_err(Into::into)
    }

    // formal: no decision — Copy the same server, CA path and authentication into the transport record.
    fn as_adapter_config(&self) -> connection::RemoteKubernetesConfig {
        connection::RemoteKubernetesConfig {
            server: self.server.clone(),
            ca_file: self.ca_file.clone(),
            auth: self.auth.clone(),
        }
    }
}

pub async fn resolve_kubernetes_connection(
    remote: Option<&RemoteKubernetesConfig>,
) -> Result<NativeKubernetesConnection> {
    let remote = remote.map(RemoteKubernetesConfig::as_adapter_config);
    connection::resolve_kubernetes_connection(remote.as_ref())
        .await
        .map_err(Into::into)
}
