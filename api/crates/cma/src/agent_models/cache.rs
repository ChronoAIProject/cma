//! Cache discovery data, never caller authority or credential material.
use super::*;
use layer1_public::rest::{AgentModelRuntimeSupport, ModelRuntimeStatus};
use layer2_core::sandbox::RuntimeCapacityError;
use layer3_adapter::{RuntimeHandle, RuntimeStatus, SandboxAdapter};
use moka::sync::Cache;
use sha2::{Digest, Sha256};
use tokio::sync::OnceCell;

const CAPACITY: u64 = 256;
type Entries<T> = Cache<[u8; 32], Arc<OnceCell<T>>>;

fn entries<T: Send + Sync + 'static>(ttl: Duration) -> Entries<T> {
    Cache::builder()
        .max_capacity(CAPACITY)
        .time_to_live(ttl)
        .build()
}
fn digest(value: &impl serde::Serialize) -> Result<[u8; 32], AgentModelCatalogError> {
    serde_json::to_vec(value)
        .map(|bytes| Sha256::digest(bytes).into())
        .map_err(|_| unavailable(Dependency::Local, Reason::InvalidEvidence))
}

pub(crate) struct CachedModelSupport {
    source: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
    entries: Option<Entries<RuntimeStatus>>,
    deployment_id: String,
}

enum SupportProbeError {
    Unavailable,
    Capacity(RuntimeCapacityError),
}

impl CachedModelSupport {
    pub(crate) fn wrap(
        source: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
        deployment_id: &str,
        enabled: bool,
    ) -> Arc<dyn AgentModelRuntimeSupport> {
        Arc::new(Self {
            source,
            deployment_id: deployment_id.to_owned(),
            entries: enabled.then(|| entries(Duration::from_secs(3))),
        })
    }
}
#[async_trait::async_trait]
impl AgentModelRuntimeSupport for CachedModelSupport {
    async fn supported(&self, sandbox: &Sandbox) -> bool {
        self.checked_supported(sandbox).await.unwrap_or(false)
    }

    async fn checked_supported(&self, sandbox: &Sandbox) -> Result<bool, RuntimeCapacityError> {
        Ok(self.observe(sandbox).await? == ModelRuntimeStatus::Supported)
    }

    async fn observe(&self, sandbox: &Sandbox) -> Result<ModelRuntimeStatus, RuntimeCapacityError> {
        const TIMEOUT: Duration = Duration::from_secs(5);
        if sandbox.validate().is_err() {
            return Ok(ModelRuntimeStatus::Unknown);
        }
        let Some(binding) = &sandbox.runtime else {
            return Ok(ModelRuntimeStatus::Unknown);
        };
        let read = || async {
            let started = tokio::time::Instant::now();
            let observed = tokio::time::timeout(TIMEOUT, async {
                if binding.provision_generation.is_some() && sandbox.lifecycle.home.is_some() {
                    // One bound inspection also works on a replica that has never seen this runtime.
                    return crate::sandbox::runtime_attachment::inspect_bound_runtime(
                        self.source.as_ref(),
                        sandbox,
                        &self.deployment_id,
                    )
                    .await
                    .map(|(_, status)| status);
                }
                self.source
                    .runtime_status(&RuntimeHandle::new(&binding.runtime_id))
                    .await
                    .map(Some)
            })
            .await;
            let (outcome, result) = match observed {
                Err(_) => ("timeout", Err(SupportProbeError::Unavailable)),
                Ok(Err(error)) => match RuntimeCapacityError::from_adapter(&error) {
                    Some(capacity) => ("capacity", Err(SupportProbeError::Capacity(capacity))),
                    None => ("unavailable", Err(SupportProbeError::Unavailable)),
                },
                Ok(Ok(None)) => ("unavailable", Err(SupportProbeError::Unavailable)),
                Ok(Ok(Some(status)))
                    if !sandbox.runtime_process_matches(&status).unwrap_or(false) =>
                {
                    ("invalid", Err(SupportProbeError::Unavailable))
                }
                Ok(Ok(Some(status))) => (
                    if status.agent_model_catalog {
                        "observed"
                    } else {
                        "unsupported"
                    },
                    Ok(status),
                ),
            };
            metrics::counter!("cma_agent_discovery_total", "kind" => "model_support", "outcome" => outcome).increment(1);
            metrics::histogram!("cma_agent_model_support_seconds", "outcome" => outcome)
                .record(started.elapsed().as_secs_f64());
            result
        };
        // An unknown boot cannot bind an observation across requests.
        let observation = if let Some(entries) =
            self.entries.as_ref().filter(|_| binding.boot_id.is_some())
        {
            let Ok(key) = digest(&(
                &sandbox.id,
                &sandbox.created_at,
                &sandbox.owner,
                &sandbox.runtime,
                &sandbox.lifecycle.home,
                &sandbox.credential,
            )) else {
                return Ok(ModelRuntimeStatus::Unknown);
            };
            let cell = entries.get_with(key, || Arc::new(OnceCell::new()));
            metrics::counter!("cma_agent_discovery_total", "kind" => "model_support", "outcome" => if cell.initialized() { "hit" } else { "miss" }).increment(1);
            // Only successful observations fill the cell. Capacity can recover
            // before the TTL, so another request must be able to probe again.
            match tokio::time::timeout(TIMEOUT, cell.get_or_try_init(read)).await {
                Ok(result) => result.cloned(),
                Err(_) => Err(SupportProbeError::Unavailable),
            }
        } else {
            read().await
        };
        match observation {
            Ok(status)
                if binding.boot_id.is_some()
                    && status.installation_ready
                    && status.credential_ready =>
            {
                Ok(if status.agent_model_catalog {
                    ModelRuntimeStatus::Supported
                } else {
                    ModelRuntimeStatus::Unsupported
                })
            }
            Ok(_) | Err(SupportProbeError::Unavailable) => Ok(ModelRuntimeStatus::Unknown),
            Err(SupportProbeError::Capacity(capacity)) => Err(capacity),
        }
    }
}

#[cfg(test)]
mod runtime_tests;
#[cfg(test)]
mod tests;
