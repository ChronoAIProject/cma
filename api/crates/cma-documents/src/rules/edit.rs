use super::{DocumentMutation, UpdateDocument};
use crate::document_artifacts::DocumentReceipt;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("edit_spec.rs");

/// Rule — Record the exact authorized edit outcome under its operation key and request fingerprint.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_write_result(key, fingerprint, outcome, result)))]
pub fn receipt_write(
    key: String,
    fingerprint: String,
    outcome: DocumentMutation,
) -> (String, DocumentReceipt) {
    (
        key,
        DocumentReceipt {
            fingerprint,
            outcome,
        },
    )
}

/// Rule — A title supplied by the update replaces both title fields. Omission preserves both.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures update_title_result(update, lowercase, old(title), old(search), final(title), final(search))
))]
pub fn update_title(
    update: &UpdateDocument,
    lowercase: String,
    title: &mut String,
    search: &mut String,
) {
    if let Some(requested) = &update.title {
        *title = requested.clone();
        *search = lowercase;
    }
}
