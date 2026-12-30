//! Typed projections for inline Trigger image decisions.

use async_trait::async_trait;
use layer2_core::trigger_domain::{TriggerImage, TriggerInlineTarget, TriggerReferenceError};

use crate::inline_image_rules::{
    inline_image_pin, inline_image_refusal, inline_image_settings_retained, InlineImageFailure,
    InlineImageRefusal, InlineImageSelection,
};

/// Borrow the immutable reference supplied by the owner-authorized saved
/// draft for this exact selection.
// formal: blocked — Project borrowed Serde image fields and the stored draft option | inline_image_pin | inline_image_uses_only_the_saved_reference_for_the_exact_selection
pub fn retained_image_reference<'a>(
    requested: &TriggerImage,
    saved: Option<&'a TriggerInlineTarget>,
) -> Option<&'a str> {
    inline_image_pin(
        image_selection(requested),
        saved
            .and_then(|target| target.image.as_ref())
            .map(image_selection),
    )
}

/// Determine whether a draft can keep its existing inline image settings and
/// immutable profile references.
// formal: blocked — Compare compound Agent and Workspace settings and project Serde target fields | inline_image_settings_retained | inline_image_reuse_requires_unchanged_draft_settings
pub fn retains_image_settings(
    requested: Option<&TriggerInlineTarget>,
    saved: Option<&TriggerInlineTarget>,
) -> bool {
    let (Some(requested), Some(saved)) = (requested, saved) else {
        return false;
    };
    inline_image_settings_retained(
        requested.image.as_ref().map(image_selection),
        saved.image.as_ref().map(image_selection),
        requested.machine_included || saved.machine_included,
        requested.agent == saved.agent && requested.workspace == saved.workspace,
    )
}

// formal: no decision — Borrow the ID, optional version and optional reference unchanged.
fn image_selection(image: &TriggerImage) -> InlineImageSelection<'_> {
    InlineImageSelection {
        id: &image.id,
        version: image.version.as_deref(),
        reference: image.reference.as_deref(),
    }
}

/// Resolve a requested selection or check its authorized saved reference.
#[async_trait]
pub trait InlineImageResolver: Send + Sync {
    fn retirement_enabled(&self) -> bool {
        false
    }

    async fn resolve(
        &self,
        delegated_credential: Option<&str>,
        id: &str,
        version: Option<&str>,
    ) -> Result<String, InlineImageFailure>;

    async fn resolve_retained(
        &self,
        delegated_credential: Option<&str>,
        id: &str,
        version: Option<&str>,
        retained_reference: &str,
    ) -> Result<String, InlineImageFailure>;
}

/// Resolve an image using only an exact, owner-authorized saved pin.
// formal: blocked — async_trait resolver and Serde-backed Trigger image fields.
// The retained authority and refusal category use the proved inline image rules.
pub async fn resolve_inline_image(
    resolver: &dyn InlineImageResolver,
    delegated_credential: Option<&str>,
    requested: &TriggerImage,
    saved: Option<&TriggerInlineTarget>,
) -> Result<String, TriggerReferenceError> {
    let id = &requested.id;
    let version = requested.version.as_deref();
    let resolved = match retained_image_reference(requested, saved) {
        Some(reference) => {
            resolver
                .resolve_retained(delegated_credential, id, version, reference)
                .await
        }
        None => resolver.resolve(delegated_credential, id, version).await,
    };
    resolved.map_err(|failure| {
        const FIELD: &str = "target.inline.image";
        match inline_image_refusal(failure) {
            InlineImageRefusal::AccessDenied => {
                TriggerReferenceError::ImageAccessDenied { field: FIELD }
            }
            InlineImageRefusal::SignInRequired => {
                TriggerReferenceError::ImageSignInRequired { field: FIELD }
            }
            InlineImageRefusal::SelectionUnsupported => {
                TriggerReferenceError::ImageSelectionUnsupported { field: FIELD }
            }
            InlineImageRefusal::Unavailable => TriggerReferenceError::Unavailable { field: FIELD },
        }
    })
}
