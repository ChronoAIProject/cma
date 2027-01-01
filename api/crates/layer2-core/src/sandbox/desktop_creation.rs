use std::{collections::BTreeSet, sync::Arc};

use layer3_adapter::{
    AgentSlot, BrowserOperation, BrowserRequest, BrowserState, RuntimeHandle, SandboxAdapter,
    SandboxCapacity,
};
use serde::{Deserialize, Serialize};

use super::{Agent, Sandbox};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesktopAvailability {
    Available,
    Unsupported,
    TemporarilyUnavailable,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesktopCapability {
    pub state: DesktopAvailability,
    pub reason: String,
    pub runtime_contract: u32,
    pub min_memory_mib: u32,
    pub min_cpu_millis: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_image: Option<String>,
}

impl DesktopCapability {
    pub fn unavailable(reason: &str) -> Self {
        Self {
            state: DesktopAvailability::Unsupported,
            reason: reason.into(),
            runtime_contract: 4,
            min_memory_mib: 2048,
            min_cpu_millis: 1000,
            runtime_image: None,
        }
    }

    pub fn available(&self) -> bool {
        self.state == DesktopAvailability::Available
    }
}

pub struct DesktopCreationService {
    adapter: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
    released: Arc<dyn layer3_adapter::ReleasedRuntimeSource>,
    verified_image: Option<String>,
    retained_images: BTreeSet<String>,
    runtime_hydrator: Option<Arc<dyn super::RetainedRuntimeHydrator>>,
}

impl DesktopCreationService {
    pub fn new(
        adapter: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
        default_image: String,
        verified_image: Option<String>,
    ) -> Result<Arc<Self>, &'static str> {
        Self::with_released(
            adapter,
            Arc::new(layer3_adapter::PinnedReleasedRuntime::new(
                default_image,
                None,
            )),
            verified_image,
        )
    }

    /// The default image is the source's agent-lane release at each check.
    pub fn with_released(
        adapter: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
        released: Arc<dyn layer3_adapter::ReleasedRuntimeSource>,
        verified_image: Option<String>,
    ) -> Result<Arc<Self>, &'static str> {
        Self::with_runtime_hydrator(adapter, released, verified_image, None)
    }

    pub fn with_runtime_hydrator(
        adapter: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
        released: Arc<dyn layer3_adapter::ReleasedRuntimeSource>,
        verified_image: Option<String>,
        runtime_hydrator: Option<Arc<dyn super::RetainedRuntimeHydrator>>,
    ) -> Result<Arc<Self>, &'static str> {
        Self::with_retained_images(
            adapter,
            released,
            verified_image,
            BTreeSet::new(),
            runtime_hydrator,
        )
    }

    pub fn with_retained_images(
        adapter: Arc<dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
        released: Arc<dyn layer3_adapter::ReleasedRuntimeSource>,
        verified_image: Option<String>,
        retained_images: BTreeSet<String>,
        runtime_hydrator: Option<Arc<dyn super::RetainedRuntimeHydrator>>,
    ) -> Result<Arc<Self>, &'static str> {
        if verified_image.iter().chain(&retained_images).any(|image| {
            image.rsplit_once("@sha256:").is_none_or(|(name, digest)| {
                name.is_empty()
                    || digest.len() != 64
                    || !digest
                        .bytes()
                        .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
            })
        }) {
            return Err("desktop verification requires an immutable image digest");
        }
        Ok(Arc::new(Self {
            adapter,
            released,
            verified_image,
            retained_images,
            runtime_hydrator,
        }))
    }

    pub async fn capability(
        &self,
        selected_image: Option<&str>,
        capacity: SandboxCapacity,
        parent: Option<&Sandbox>,
    ) -> DesktopCapability {
        self.capability_for_verified(
            self.verified_image.as_deref(),
            selected_image,
            capacity,
            parent,
        )
        .await
    }

    /// Check a fresh desktop canary using its separately verified catalog image.
    pub async fn canary_capability(
        &self,
        verified_image: &str,
        capacity: SandboxCapacity,
    ) -> DesktopCapability {
        self.capability_for_verified(Some(verified_image), Some(verified_image), capacity, None)
            .await
    }

    async fn capability_for_verified(
        &self,
        verified_image: Option<&str>,
        selected_image: Option<&str>,
        capacity: SandboxCapacity,
        parent: Option<&Sandbox>,
    ) -> DesktopCapability {
        let mut result =
            DesktopCapability::unavailable("This deployment has no verified desktop runtime.");
        let Some(verified) = verified_image else {
            return result;
        };
        if self.adapter.browser().is_none() {
            result.reason = "This runtime adapter does not support an Agent browser.".into();
            return result;
        }
        if self.adapter.home_volumes().is_none() {
            result.reason =
                "This deployment cannot retain the desktop runtime's home identity.".into();
            return result;
        }
        let default_image = self.released.snapshot().agent;
        let Some(image) = qualified_image(
            verified,
            &self.retained_images,
            parent,
            selected_image.unwrap_or(&default_image),
        ) else {
            result.reason = "This image is not verified for desktop creation. Existing Sandboxes require an explicit upgrade; they will not restart automatically.".into();
            return result;
        };
        let capacity = parent
            .map(|sandbox| SandboxCapacity {
                cpu_millis: sandbox.profile.content.cpu_millis,
                memory_mib: sandbox.profile.content.memory_mib,
            })
            .unwrap_or(capacity);
        if capacity.cpu_millis < result.min_cpu_millis
            || capacity.memory_mib < result.min_memory_mib
        {
            result.reason = "Desktop creation requires at least 1000 millicores and 2048 MiB of configured capacity.".into();
            return result;
        }
        if let Some(sandbox) = parent {
            if !sandbox.status.accepts_work() {
                result.reason = "The selected Sandbox must already be active. Desktop creation will not restart it.".into();
                return result;
            }
            let Some(binding) = &sandbox.runtime else {
                return result;
            };
            let status = tokio::time::timeout(std::time::Duration::from_secs(5), async {
                if let Some(hydrator) = &self.runtime_hydrator {
                    hydrator.hydrate(sandbox, binding).await?;
                }
                self.adapter
                    .runtime_status(&RuntimeHandle(binding.runtime_id.clone()))
                    .await
            })
            .await;
            match status {
                Ok(Ok(status))
                    if status.sandbox_id == sandbox.id.as_str()
                        && Some(status.generation) == binding.provision_generation
                        && Some(status.boot_id.as_str()) == binding.boot_id.as_deref()
                        && status.credential_ready
                        && !status.restore_pending =>
                {
                    if !status.agent_browser {
                        result.reason = "The retained runtime does not support an Agent browser; an explicit upgrade is required.".into();
                        return result;
                    }
                }
                _ => {
                    result.state = DesktopAvailability::TemporarilyUnavailable;
                    result.reason = "The selected runtime capability could not be verified. Retry the same request.".into();
                    return result;
                }
            }
        }
        result.state = DesktopAvailability::Available;
        result.reason = "Verified runtime; desktop preparation precedes the first task.".into();
        result.runtime_image = Some(image.into());
        result
    }
}

fn qualified_image<'a>(
    primary: &str,
    retained: &BTreeSet<String>,
    parent: Option<&'a Sandbox>,
    selected: &'a str,
) -> Option<&'a str> {
    // Only the parent's runtime binding can qualify a retained image.
    let bound = parent
        .and_then(|sandbox| sandbox.runtime.as_ref())
        .map(|runtime| runtime.runtime_version.as_str());
    let image = bound.unwrap_or(selected);
    (image == primary || bound.is_some_and(|value| retained.contains(value))).then_some(image)
}

pub async fn prepare_desktop(
    adapter: &dyn SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>,
    agent: &Agent,
    sandbox: &Sandbox,
) -> Result<(), &'static str> {
    if !agent
        .conversation
        .first_message
        .as_ref()
        .is_some_and(|message| message.desktop)
    {
        return Ok(());
    }
    let unavailable =
        "Desktop preparation is unavailable. The original Agent and task are retained for retry.";
    if !sandbox.status.accepts_work() || agent.sandbox_id != sandbox.id {
        return Err(unavailable);
    }
    let binding = sandbox.runtime.as_ref().ok_or(unavailable)?;
    let request = BrowserRequest {
        sandbox_id: sandbox.id.to_string(),
        runtime_generation: binding.provision_generation.ok_or(unavailable)?,
        boot_id: binding.boot_id.clone().ok_or(unavailable)?,
        agent_id: AgentSlot(agent.id.to_string()),
        operation: BrowserOperation::Enable,
        observer: None,
        context_id: None,
    };
    let receipt = adapter
        .browser()
        .ok_or(unavailable)?
        .browser(&RuntimeHandle(binding.runtime_id.clone()), &request)
        .await
        .map_err(|_| unavailable)?;
    if receipt.agent_id != request.agent_id
        || receipt.boot_id != request.boot_id
        || !receipt.observation.valid()
        || receipt.observation.context_id.is_none()
        || !matches!(
            receipt.observation.state,
            BrowserState::Loading | BrowserState::Ready | BrowserState::Live
        )
    {
        return Err(unavailable);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_desktop_qualification_requires_the_exact_parent_binding() {
        let current = format!("registry.example/runtime@sha256:{}", "a".repeat(64));
        let old = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
        let retained = BTreeSet::from([old.clone()]);
        let mut parent = crate::sandbox::lifecycle_test_support::sandbox();
        parent.runtime.as_mut().unwrap().runtime_version = old.clone();
        assert!(qualified_image(&current, &BTreeSet::new(), Some(&parent), &current).is_none());
        assert_eq!(
            qualified_image(&current, &retained, Some(&parent), &current),
            Some(old.as_str())
        );
        assert!(qualified_image(&current, &retained, None, &old).is_none());
        assert_eq!(
            qualified_image(&current, &retained, None, &current),
            Some(current.as_str())
        );
        parent.runtime.as_mut().unwrap().runtime_version = old.replace("runtime", "different");
        assert!(qualified_image(&current, &retained, Some(&parent), &current).is_none());
        parent.runtime = None;
        assert!(qualified_image(&current, &retained, Some(&parent), &old).is_none());
    }
}
