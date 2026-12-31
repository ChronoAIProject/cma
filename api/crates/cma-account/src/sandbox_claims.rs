//! BSON filters for account-owned Sandbox claims and retained Channel records.

use crate::erasure::{channel_marker_fields, retained_channel_marker};
use crate::retirement_policy::sandbox_claim_exclusion;
use mongodb::bson::{doc, Document};

/// Persisted marker that gives the account erasure worker custody of a sandbox.
pub use crate::retirement_policy::SANDBOX_CLAIM_FIELD;

/// Apply the ordinary sweep's exclusion of account-owned sandbox claims.
// formal: blocked — BSON Document insertion interprets the exact field, operator and value from retirement_policy::sandbox_claim_exclusion. | channel_markers_hold_removal_even_when_null
pub fn without_sandbox_claim(mut filter: mongodb::bson::Document) -> mongodb::bson::Document {
    let (field, operator, value) = sandbox_claim_exclusion();
    filter.insert(field, doc! {operator: value});
    filter
}

// formal: blocked — BSON Document supplies the exact marker presence observations to the proved Channel marker rule. | channel_markers_hold_removal_even_when_null
pub fn has_marker(document: &Document) -> bool {
    retained_channel_marker(channel_marker_fields().map(|field| document.contains_key(field)))
}

// formal: blocked — BSON Document inserts the absence filter for each field chosen by the proved marker list. | channel_markers_hold_removal_even_when_null
pub fn exclude_markers(filter: &mut Document) {
    for field in channel_marker_fields() {
        filter.insert(field, doc! {"$exists": false});
    }
}
