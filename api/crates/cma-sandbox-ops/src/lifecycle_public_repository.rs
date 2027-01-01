//! Authorize immutable public source preparation before a new allocation.

use super::*;
use cma_sandbox_ops::lifecycle_public_repository_rules::{
    lifecycle_public_image_allocation, lifecycle_public_owned_allocation,
    lifecycle_public_pin_matches, LifecyclePublicOwnedAllocation, LifecyclePublicOwnedSandbox,
    LifecyclePublicPin, LifecyclePublicResolution,
};
use cma_sandbox_ops::lifecycle_readiness_rules::lifecycle_public_initial;
use layer2_core::profiles::authoring::{RepositoryRequest, RepositoryResolution};

#[cfg(test)]
#[async_trait]
pub(in crate::agent_lifecycle) trait PublicRepositoryReadiness:
    Send + Sync
{
    async fn resolve(
        &self,
        request: &RepositoryRequest,
    ) -> Result<RepositoryResolution, AuthoringSourceError>;
}

impl InlineAgentLifecycle {
    pub(crate) fn with_public_repository_images(
        self: Arc<Self>,
        images: std::collections::BTreeSet<String>,
        writer_enabled: bool,
    ) -> Arc<Self> {
        self.public_repository_writer
            .set(writer_enabled)
            .expect("public repository writer is configured once before use");
        self.public_repository_images
            .set(images)
            .expect("public repository qualification is configured once before use");
        self
    }

    #[cfg(test)]
    pub(in crate::agent_lifecycle) fn with_public_repository_probe(
        self: Arc<Self>,
        probe: Arc<dyn PublicRepositoryReadiness>,
    ) -> Arc<Self> {
        assert!(self.public_repository_probe.set(probe).is_ok());
        self
    }

    pub(super) async fn try_public_repository(
        &self,
        input: &mut ProvisionInput,
    ) -> Result<bool, AgentLifecycleProvisioningError> {
        if !lifecycle_public_initial(
            input.first_message.is_some(),
            input.existing_sandbox_id.is_some(),
            self.public_repository_allocation_enabled(input),
        ) {
            return Ok(false);
        }
        let repository = input
            .request
            .repository
            .as_ref()
            .ok_or(AgentLifecycleProvisioningError::Unavailable)?;
        let request = RepositoryRequest {
            url: repository.url.clone(),
            reference: repository.reference.clone(),
        };
        let result = tokio::time::timeout(
            Duration::from_secs(30),
            self.resolve_public_repository(&request),
        )
        .await;
        let Ok(Ok(resolved)) = result else {
            return Ok(false);
        };
        let pin = PublicRepositoryPin {
            url: resolved.url,
            commit: resolved.commit_sha,
        };
        if layer3_adapter::public_repository_archive_url(&pin.url, &pin.commit).is_none() {
            return Ok(false);
        }
        self.operations
            .pin_public_repository(&input.lease, &pin)
            .await
            .map_err(|_| AgentLifecycleProvisioningError::Unavailable)?;
        Self::apply_public_repository_pin(input, &pin)?;
        Ok(true)
    }

    pub(super) async fn preflight_public_repository(
        &self,
        caller: &Caller,
        input: &mut ProvisionInput,
        pin: &PublicRepositoryPin,
    ) -> Result<(), AgentLifecycleProvisioningError> {
        if input.first_message.is_none() {
            return Err(AgentLifecycleProvisioningError::Unavailable);
        }
        if input.existing_sandbox_id.is_none() {
            // Allocation and the operation marker are separate commits. Recover
            // the exact owned origin before applying new-allocation policy.
            if let Some(id) = self
                .public_repository_allocation(caller, &input.lease.id)
                .await?
            {
                self.operations
                    .mark_sandbox(&input.lease, id.as_str())
                    .await
                    .map_err(|_| AgentLifecycleProvisioningError::Unavailable)?;
                input.existing_sandbox_id = Some(id.to_string());
            } else {
                if !self.public_repository_allocation_enabled(input) {
                    return self.wait_for_public_repository_access(caller, input).await;
                }
                let request = RepositoryRequest {
                    url: pin.url.clone(),
                    reference: Some(pin.commit.clone()),
                };
                let check = tokio::time::timeout(
                    Duration::from_secs(30),
                    self.resolve_public_repository(&request),
                )
                .await;
                let observed = match &check {
                    Err(_) => LifecyclePublicResolution::TimedOut,
                    Ok(Err(_)) => LifecyclePublicResolution::Unavailable,
                    Ok(Ok(resolved)) => LifecyclePublicResolution::Resolved(LifecyclePublicPin {
                        url: &resolved.url,
                        commit: &resolved.commit_sha,
                    }),
                };
                let expected = LifecyclePublicPin { url: &pin.url, commit: &pin.commit };
                if !lifecycle_public_pin_matches(expected, observed) {
                    return self.wait_for_public_repository_access(caller, input).await;
                }
            }
        }
        Self::apply_public_repository_pin(input, pin)
    }

    fn apply_public_repository_pin(
        input: &mut ProvisionInput,
        pin: &PublicRepositoryPin,
    ) -> Result<(), AgentLifecycleProvisioningError> {
        if layer3_adapter::public_repository_archive_url(&pin.url, &pin.commit).is_none() {
            return Err(AgentLifecycleProvisioningError::Unavailable);
        }
        let repository = input
            .request
            .repository
            .as_mut()
            .ok_or(AgentLifecycleProvisioningError::Unavailable)?;
        repository.url = pin.url.clone();
        repository.reference = Some(pin.commit.clone());
        input.behavior = LifecycleBehavior::PublicRepository;
        Ok(())
    }

    // formal: blocked — Project the complete configured image roster and apply the exact allocation rule. | OnceLock and BTreeSet | cma_sandbox_ops::lifecycle_public_repository_rules::lifecycle_public_image_allocation | lifecycle_validation::public_preflight_uses_the_exact_runtime_image_roster
    fn public_repository_allocation_enabled(&self, input: &ProvisionInput) -> bool {
        let qualified = self.public_repository_images.get().map(|images| {
            images.iter().map(String::as_str).collect::<Vec<_>>()
        });
        lifecycle_public_image_allocation(
            self.public_repository_writer.get().copied(),
            self.managed_repository_preflight.get().copied(),
            input.runtime_image.as_deref(),
            qualified.as_deref(),
        )
    }

    // formal: blocked — Read the original owner pages in cursor order and carry the proved unique selection. | Sandbox Store pages | cma_sandbox_ops::lifecycle_public_repository_rules::lifecycle_public_owned_allocation | lifecycle_validation::public_preflight_retains_exactly_one_owned_allocation_across_pages
    async fn public_repository_allocation(
        &self,
        caller: &Caller,
        operation_id: &str,
    ) -> Result<Option<SandboxId>, AgentLifecycleProvisioningError> {
        use layer2_core::sandbox::SandboxOrigin;

        let mut page = layer2_core::sandbox::store::PageRequest::default();
        let mut found: Option<SandboxId> = None;
        loop {
            let result = self.sandbox.list_own(caller, &page).await.map_err(sandbox_error)?;
            let rows: Vec<_> = result.items.iter().map(|sandbox| LifecyclePublicOwnedSandbox {
                id: sandbox.id.as_str(),
                lifecycle_operation: match &sandbox.origin {
                    SandboxOrigin::Lifecycle { operation_id } => Some(operation_id.as_str()),
                    SandboxOrigin::Manual | SandboxOrigin::Trigger { .. } => None,
                },
            }).collect();
            found = match lifecycle_public_owned_allocation(operation_id, found.as_ref().map(SandboxId::as_str), &rows) {
                LifecyclePublicOwnedAllocation::Absent => None,
                LifecyclePublicOwnedAllocation::Found(id) => Some(SandboxId(id.to_owned())),
                LifecyclePublicOwnedAllocation::Duplicate => {
                    return Err(AgentLifecycleProvisioningError::Conflict(
                        "the operation has multiple Sandbox allocations".into(),
                    ));
                }
            };
            match result.next {
                Some(cursor) => page.cursor = Some(cursor),
                None => return Ok(found),
            }
        }
    }

    async fn resolve_public_repository(
        &self,
        request: &RepositoryRequest,
    ) -> Result<RepositoryResolution, AuthoringSourceError> {
        #[cfg(test)]
        if let Some(probe) = self.public_repository_probe.get() {
            return probe.resolve(request).await;
        }
        crate::profile_authoring::resolve_public_snapshot(request).await
    }

    async fn wait_for_public_repository_access(
        &self,
        caller: &Caller,
        input: &ProvisionInput,
    ) -> Result<(), AgentLifecycleProvisioningError> {
        self.wait_for_managed_repository_access(
            caller,
            input,
            RepositoryAccessRefusal::VerificationUnavailable,
            None,
        )
        .await
    }
}
