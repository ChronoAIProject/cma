use std::sync::Arc;

use crate::agent_lifecycle::ImageResolver;
use async_trait::async_trait;
use cma_trigger::{
    inline_image::{resolve_inline_image, retains_image_settings, InlineImageResolver},
    inline_image_rules::{inline_image_mode_allowed, InlineImageFailure},
    inline_profiles::create_inline_trigger_profiles,
    machine_capacity::{resolve_inline_machine_capacity, InlineMachineCapacitySource},
    machine_capacity_rules::MachinePoolObservation,
};
use layer1_public::rest::{AgentLifecycleImageReference, AgentLifecycleProvisioningError};
use layer2_core::profiles::{content_digest, PrivateProfileCreationService, ProfileCapacityBounds};
use layer2_core::trigger_domain::{
    TriggerInlineTarget, TriggerInlineTargetMaterializer, TriggerReferenceError, TriggerTarget,
};
use layer2_core::SubjectId;

/// Materializes the inline Trigger authoring shape into private immutable
/// profile revisions used by the existing launch worker. The profile rows are
/// deliberately private and deterministic; the inline target remains on the
/// Trigger so the user never has to manage those rows.
pub(crate) struct InlineTriggerProfileMaterializer {
    profiles: Arc<PrivateProfileCreationService>,
    capacity: layer3_adapter::SandboxCapacity,
    image_resolver: Arc<dyn ImageResolver>,
    machine_source: Option<(
        mongodb::Database,
        Arc<dyn layer3_adapter::ReleasedRuntimeSource>,
    )>,
}

impl InlineTriggerProfileMaterializer {
    pub(crate) fn new(
        profile_store: Arc<dyn layer2_core::bots::BotProfileStore>,
        bounds: ProfileCapacityBounds,
        capacity: layer3_adapter::SandboxCapacity,
        scanner: Arc<dyn layer2_core::profiles::PublicValueScanner>,
        image_resolver: Arc<dyn ImageResolver>,
    ) -> Arc<Self> {
        Arc::new(Self {
            profiles: PrivateProfileCreationService::new(profile_store, bounds, scanner),
            capacity,
            image_resolver,
            machine_source: None,
        })
    }

    pub(crate) fn with_machine_source(
        mut self: Arc<Self>,
        database: mongodb::Database,
        released: Arc<dyn layer3_adapter::ReleasedRuntimeSource>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("Trigger composition owns the materializer")
            .machine_source = Some((database, released));
        self
    }

    async fn machine_capacity(
        &self,
    ) -> Result<layer3_adapter::SandboxCapacity, TriggerReferenceError> {
        let missing = || unavailable("target.inline.machine_included");
        let (database, released) = self.machine_source.as_ref().ok_or_else(missing)?;
        let source = InlineMachineSource {
            database,
            released: released.as_ref(),
        };
        resolve_inline_machine_capacity(&source, self.capacity)
            .await
            .ok_or_else(missing)
    }
}

struct InlineMachineSource<'a> {
    database: &'a mongodb::Database,
    released: &'a dyn layer3_adapter::ReleasedRuntimeSource,
}

#[async_trait]
impl InlineMachineCapacitySource for InlineMachineSource<'_> {
    type Capacity = layer3_adapter::SandboxCapacity;

    async fn selected_pool(&self) -> MachinePoolObservation<Self::Capacity> {
        use layer2_core::warm_pool::WarmPoolLane;
        match crate::store::warm_pools_v2::selection::read(self.database, WarmPoolLane::Machine)
            .await
        {
            Ok(Some(pool)) => MachinePoolObservation::Selected {
                immutable: crate::agent_lifecycle::valid_immutable_image(&pool.image),
                capacity: pool.capacity,
            },
            Ok(None) => MachinePoolObservation::Absent,
            Err(_) => MachinePoolObservation::LookupFailed,
        }
    }

    fn released_machine_image_is_immutable(&self) -> Option<bool> {
        self.released
            .snapshot()
            .machine
            .as_deref()
            .map(crate::agent_lifecycle::valid_immutable_image)
    }
}

#[async_trait]
impl TriggerInlineTargetMaterializer for InlineTriggerProfileMaterializer {
    async fn materialize(
        &self,
        owner: &SubjectId,
        target: &TriggerTarget,
    ) -> Result<TriggerTarget, TriggerReferenceError> {
        self.materialize_with_credential(owner, target, None).await
    }

    async fn materialize_with_credential(
        &self,
        owner: &SubjectId,
        target: &TriggerTarget,
        delegated_credential: Option<&str>,
    ) -> Result<TriggerTarget, TriggerReferenceError> {
        self.materialize_target(owner, target, None, delegated_credential)
            .await
    }

    async fn materialize_draft_update(
        &self,
        owner: &SubjectId,
        target: &TriggerTarget,
        existing: &TriggerTarget,
        delegated_credential: Option<&str>,
    ) -> Result<TriggerTarget, TriggerReferenceError> {
        if self.image_resolver.retirement_enabled()
            && retains_image_settings(target.inline.as_ref(), existing.inline.as_ref())
        {
            // The edit changes no inline settings. Retain the exact profile
            // references from the stored target and avoid creating new profiles.
            return Ok(existing.clone());
        }
        self.materialize_target(
            owner,
            target,
            existing.inline.as_ref(),
            delegated_credential,
        )
        .await
    }
}

impl InlineTriggerProfileMaterializer {
    async fn materialize_target(
        &self,
        owner: &SubjectId,
        target: &TriggerTarget,
        existing: Option<&TriggerInlineTarget>,
        delegated_credential: Option<&str>,
    ) -> Result<TriggerTarget, TriggerReferenceError> {
        let Some(inline) = &target.inline else {
            return Ok(target.clone());
        };
        if !inline_image_mode_allowed(inline.machine_included, inline.image.is_some()) {
            return Err(unavailable("target.inline.image"));
        }
        let mut inline = inline.clone();
        if let Some(image) = inline.image.as_mut() {
            image.reference = Some(
                resolve_inline_image(
                    &TriggerImageResolver(self.image_resolver.as_ref()),
                    delegated_credential,
                    image,
                    existing,
                )
                .await?,
            );
        }

        inline
            .validate()
            .map_err(|error| unavailable(error.field))?;
        let capacity = if inline.machine_included {
            self.machine_capacity().await?
        } else {
            self.capacity
        };
        let key_digest =
            content_digest(&(&inline, capacity)).map_err(|_| unavailable("target.inline"))?;
        create_inline_trigger_profiles(
            &self.profiles,
            owner,
            inline,
            &key_digest,
            capacity.cpu_millis,
            capacity.memory_mib,
        )
        .await
    }
}

fn unavailable(field: &'static str) -> TriggerReferenceError {
    TriggerReferenceError::Unavailable { field }
}

struct TriggerImageResolver<'a>(&'a dyn ImageResolver);

#[async_trait]
impl InlineImageResolver for TriggerImageResolver<'_> {
    async fn resolve(
        &self,
        delegated_credential: Option<&str>,
        id: &str,
        version: Option<&str>,
    ) -> Result<String, InlineImageFailure> {
        self.0
            .resolve(delegated_credential, &image_reference(id, version))
            .await
            .map_err(image_resolution_failure)
    }

    async fn resolve_retained(
        &self,
        delegated_credential: Option<&str>,
        id: &str,
        version: Option<&str>,
        retained_reference: &str,
    ) -> Result<String, InlineImageFailure> {
        self.0
            .resolve_retained(
                delegated_credential,
                &image_reference(id, version),
                retained_reference,
            )
            .await
            .map_err(image_resolution_failure)
    }
}

fn image_reference(id: &str, version: Option<&str>) -> AgentLifecycleImageReference {
    AgentLifecycleImageReference {
        id: id.to_owned(),
        version: version.map(str::to_owned),
    }
}

fn image_resolution_failure(error: AgentLifecycleProvisioningError) -> InlineImageFailure {
    match error {
        AgentLifecycleProvisioningError::Forbidden => InlineImageFailure::Forbidden,
        AgentLifecycleProvisioningError::ImageAccessDenied => InlineImageFailure::AccessDenied,
        AgentLifecycleProvisioningError::SignInRequired => InlineImageFailure::SignInRequired,
        AgentLifecycleProvisioningError::ImageSelectionUnsupported => {
            InlineImageFailure::SelectionUnsupported
        }
        _ => InlineImageFailure::Unavailable,
    }
}

#[cfg(test)]
#[path = "inline_tests.rs"]
mod tests;
