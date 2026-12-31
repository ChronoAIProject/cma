//! A native target is independent of the local legacy Kubernetes authority.
use std::{path::Path, time::Duration};

use cma_runtime_wire::runtime_failure::WireValueError;

use super::retry;
use super::standard_client;

type Result<T> = std::result::Result<T, WireValueError>;

pub mod config_policy;
mod metadata;
mod token_policy;

pub use metadata::MetadataPreDispatchError;

const SANDBOX_CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

pub use token_policy::{
    metadata_ascii_fold, metadata_chunk_fits, metadata_component_matches, metadata_refresh_delay,
    metadata_reply_allowed, metadata_target_allowed, metadata_token_allowed,
    metadata_token_is_fresh,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoteKubernetesAuth {
    TokenFile { path: String },
    GoogleMetadata,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteKubernetesConfig {
    pub server: String,
    pub ca_file: String,
    pub auth: RemoteKubernetesAuth,
}

impl RemoteKubernetesConfig {
    // formal: core — Validate and project the configured URL and native path with their checked value rules. | url::Url and std::path::Path | Pass the parsed fields, canonical origin and original path bytes to the value policy. | agent_sandbox::connection::remote::config_policy::remote_origin_fields_allowed
    pub fn validate(&self) -> Result<()> {
        let url = url::Url::parse(&self.server)
            .map_err(|_| rejected("native Kubernetes API must be a canonical HTTPS origin"))?;
        let observed = config_policy::RemoteOriginFields {
            scheme: url.scheme(),
            host: url.host_str(),
            username: url.username(),
            password: url.password(),
            path: url.path(),
            query: url.query(),
            fragment: url.fragment(),
        };
        if !config_policy::remote_origin_fields_allowed(self.server.len(), observed)
            || !config_policy::remote_canonical_origin(
                &self.server,
                &url.origin().ascii_serialization(),
            )
        {
            return Err(rejected(
                "native Kubernetes API must be a canonical HTTPS origin",
            ));
        }
        let token_file = match &self.auth {
            RemoteKubernetesAuth::TokenFile { path } => Some(path),
            RemoteKubernetesAuth::GoogleMetadata => None,
        };
        for path in std::iter::once(&self.ca_file).chain(token_file) {
            if !Path::new(path).is_absolute()
                || !config_policy::remote_credential_text_allowed(path.as_bytes())
            {
                return Err(rejected(
                    "native Kubernetes credential paths must be absolute",
                ));
            }
        }
        Ok(())
    }

    // formal: core — Project the validated target and optional token file into a fresh kube TLS configuration. | kube and URL parsing | The only assigned credentials are those of the explicit configuration. | agent_sandbox::connection::remote::config_policy::remote_origin_fields_allowed
    fn configuration(&self) -> Result<kube::Config> {
        self.validate()?;
        let mut config = kube::Config::new(
            self.server
                .parse()
                .map_err(|_| rejected("native Kubernetes API origin is invalid"))?,
        );
        config.root_cert_file = Some(self.ca_file.clone().into());
        if let RemoteKubernetesAuth::TokenFile { path } = &self.auth {
            config.auth_info.token_file = Some(path.clone());
        }
        // Deliberately do not infer kubeconfig, execute credential plugins, apply
        // debug environment overrides, or disable server certificate validation.
        Ok(config)
    }
}

#[derive(Clone)]
pub struct NativeKubernetesConnection {
    pub client: kube::Client,
    pub authority: String,
}

/// Share this exact client and authority between native CRDs and their home store.
/// Explicit remote configuration never changes another client's inferred target.
// formal: core — Infer configuration only for the absent target and use the proven authentication-mode selection rule. | kube discovery and transport | An explicit remote failure returns without consulting local credentials. | agent_sandbox::connection::remote::config_policy::remote_uses_metadata
pub async fn resolve_kubernetes_connection(
    remote: Option<&RemoteKubernetesConfig>,
) -> Result<NativeKubernetesConnection> {
    let mut config = match remote {
        Some(remote) => remote.configuration()?,
        None => kube::Config::infer()
            .await
            .map_err(|_| unavailable("Kubernetes configuration is unavailable"))?,
    };
    config.connect_timeout = Some(SANDBOX_CONNECT_TIMEOUT);
    let authority = config.cluster_url.to_string();
    let metadata = remote.map(|remote| remote.auth == RemoteKubernetesAuth::GoogleMetadata);
    let client = if config_policy::remote_uses_metadata(metadata) {
        metadata::client(config)?
    } else {
        standard_client(config).map_err(|_| {
            unavailable("native Kubernetes client or mounted credentials are unavailable")
        })?
    };
    Ok(NativeKubernetesConnection { client, authority })
}

// formal: no decision — Construct a fixed validation error.
fn rejected(detail: &str) -> WireValueError {
    WireValueError::Rejected(detail.into())
}

// formal: no decision — Construct a fixed transport error.
fn unavailable(detail: &str) -> WireValueError {
    WireValueError::Unavailable(detail.into())
}

#[cfg(test)]
mod tests;
