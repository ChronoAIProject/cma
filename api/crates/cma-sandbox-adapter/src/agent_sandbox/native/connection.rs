//! Native Kubernetes transport with the public Sandbox Contract error type.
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
    // formal: blocked — Delegate the original native configuration to the transport validator. | URL and credential paths with Wire error conversion | Preserve the exact refusal category and diagnostic for invalid origin, CA path and token path. | agent_sandbox::native::connection::tests::native_transport_preserves_validation_refusals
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

// formal: blocked — Resolve the original optional remote configuration through the transport. | Kube configuration and Wire error conversion | Carry explicit transport failures without local fallback. | agent_sandbox::native::connection::tests::explicit_native_connection_does_not_infer_on_failure
pub async fn resolve_kubernetes_connection(
    remote: Option<&RemoteKubernetesConfig>,
) -> Result<NativeKubernetesConnection> {
    let remote = remote.map(RemoteKubernetesConfig::as_adapter_config);
    connection::resolve_kubernetes_connection(remote.as_ref())
        .await
        .map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cma_sandbox_contract::error::AdapterError;

    fn remote() -> RemoteKubernetesConfig {
        RemoteKubernetesConfig {
            server: "https://native-api.example".into(),
            ca_file: "/var/run/native/ca.crt".into(),
            auth: RemoteKubernetesAuth::TokenFile {
                path: "/var/run/native/token".into(),
            },
        }
    }

    #[test]
    fn native_transport_preserves_validation_refusals() {
        let original = remote();
        assert!(original.validate().is_ok());
        let mut metadata = original.clone();
        metadata.auth = RemoteKubernetesAuth::GoogleMetadata;
        assert!(metadata.validate().is_ok());

        for (config, expected) in [
            (
                RemoteKubernetesConfig {
                    server: "https://native-api.example/".into(),
                    ca_file: "relative".into(),
                    ..original.clone()
                },
                "native Kubernetes API must be a canonical HTTPS origin",
            ),
            (
                RemoteKubernetesConfig {
                    ca_file: "relative".into(),
                    ..original.clone()
                },
                "native Kubernetes credential paths must be absolute",
            ),
            (
                RemoteKubernetesConfig {
                    auth: RemoteKubernetesAuth::TokenFile { path: "relative".into() },
                    ..original
                },
                "native Kubernetes credential paths must be absolute",
            ),
        ] {
            assert!(matches!(
                config.validate(),
                Err(AdapterError::Rejected(detail)) if detail == expected
            ));
        }
    }

    #[tokio::test]
    async fn explicit_native_connection_does_not_infer_on_failure() {
        let mut config = remote();
        config.server = "http://native-api.example".into();
        assert!(matches!(
            resolve_kubernetes_connection(Some(&config)).await,
            Err(AdapterError::Rejected(detail))
                if detail == "native Kubernetes API must be a canonical HTTPS origin"
        ));

        let missing = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let mut config = remote();
        config.ca_file = missing.join("ca.crt").to_str().unwrap().into();
        config.auth = RemoteKubernetesAuth::TokenFile {
            path: missing.join("token").to_str().unwrap().into(),
        };
        assert!(matches!(
            resolve_kubernetes_connection(Some(&config)).await,
            Err(AdapterError::Unavailable(detail))
                if detail == "native Kubernetes client or mounted credentials are unavailable"
        ));
    }
}
