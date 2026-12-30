//! Inline Trigger materialization using the composed image and Machine ports.

use std::sync::Arc;

use async_trait::async_trait;
use cma_sandbox_contract::runtime::SandboxCapacity;
use layer2_core::profiles::{content_digest, PrivateProfileCreationService};
use layer2_core::trigger_domain::{
    TriggerInlineTarget, TriggerInlineTargetMaterializer, TriggerReferenceError, TriggerTarget,
};
use layer2_core::SubjectId;

use crate::{
    inline_image::{resolve_inline_image, retains_image_settings, InlineImageResolver},
    inline_image_rules::{
        inline_image_mode_allowed, inline_target_preparation, InlineTargetPreparation,
    },
    inline_profiles::create_inline_trigger_profiles,
    machine_capacity::{resolve_inline_machine_capacity, InlineMachineCapacitySource},
};

/// Materializes inline authoring settings into private immutable profile revisions.
pub struct InlineTriggerMaterializer {
    profiles: Arc<PrivateProfileCreationService>,
    capacity: SandboxCapacity,
    image_resolver: Arc<dyn InlineImageResolver>,
    machine_source: Option<Arc<dyn InlineMachineCapacitySource<Capacity = SandboxCapacity>>>,
}

impl InlineTriggerMaterializer {
    pub fn new(
        profiles: Arc<PrivateProfileCreationService>,
        capacity: SandboxCapacity,
        image_resolver: Arc<dyn InlineImageResolver>,
    ) -> Arc<Self> {
        Arc::new(Self {
            profiles,
            capacity,
            image_resolver,
            machine_source: None,
        })
    }

    pub fn with_machine_source(
        mut self: Arc<Self>,
        source: Arc<dyn InlineMachineCapacitySource<Capacity = SandboxCapacity>>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("Trigger composition owns the materializer")
            .machine_source = Some(source);
        self
    }

    // formal: blocked — async Machine source lookup. Source precedence and
    // release eligibility follow the proved Machine capacity rules.
    async fn machine_capacity(&self) -> Result<SandboxCapacity, TriggerReferenceError> {
        let missing = || unavailable("target.inline.machine_included");
        let source = self.machine_source.as_deref().ok_or_else(missing)?;
        resolve_inline_machine_capacity(source, self.capacity)
            .await
            .ok_or_else(missing)
    }
}

#[async_trait]
impl TriggerInlineTargetMaterializer for InlineTriggerMaterializer {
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

    // formal: blocked — async materialization with retirement observation and
    // Serde-backed draft settings. Reuse follows the saved-image rules.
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

impl InlineTriggerMaterializer {
    // formal: blocked — async resolver/capacity observations, validation of Serde
    // profile fields, canonical JSON digest, and private profile writes. Inline
    // admission and resolver/capacity choices call their proved rules.
    async fn materialize_target(
        &self,
        owner: &SubjectId,
        target: &TriggerTarget,
        existing: Option<&TriggerInlineTarget>,
        delegated_credential: Option<&str>,
    ) -> Result<TriggerTarget, TriggerReferenceError> {
        let observed = target.inline.as_ref().map(|inline| {
            let allowed =
                inline_image_mode_allowed(inline.machine_included, inline.image.is_some());
            (inline, allowed)
        });
        let mut inline = match inline_target_preparation(observed) {
            InlineTargetPreparation::PassThrough => return Ok(target.clone()),
            InlineTargetPreparation::RefuseImageConflict => {
                return Err(unavailable("target.inline.image"));
            }
            InlineTargetPreparation::Materialize(inline) => inline.clone(),
        };
        if let Some(image) = inline.image.as_mut() {
            image.reference = Some(
                resolve_inline_image(
                    self.image_resolver.as_ref(),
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
