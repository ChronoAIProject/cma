//! Typed projections for inline Trigger image decisions.

use layer2_core::trigger_domain::{TriggerImage, TriggerInlineTarget};

use crate::inline_image_rules::{
    inline_image_pin, inline_image_settings_retained, InlineImageSelection,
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
