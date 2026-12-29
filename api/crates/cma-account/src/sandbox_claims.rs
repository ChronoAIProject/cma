//! BSON filters for account-owned Sandbox claims and retained Channel records.

use mongodb::bson::{doc, Document};

/// Persisted marker that gives the account erasure worker custody of a sandbox.
pub const SANDBOX_CLAIM_FIELD: &str = "account_erasure_claim_v1";

/// Apply the ordinary sweep's exclusion of account-owned sandbox claims.
// Proof open — The BSON filter uses the account-owned claim key. Its exact filter replacement is covered by a boundary test and still needs a contract.
pub fn without_sandbox_claim(mut filter: mongodb::bson::Document) -> mongodb::bson::Document {
    filter.insert(SANDBOX_CLAIM_FIELD, mongodb::bson::doc! {"$exists": false});
    filter
}

/// Presence is enough to hold deletion, including malformed or null markers.
/// Their absence alone is insufficient: retained allocation evidence also wins.
const MARKERS: &[&str] = &[
    "channel_creation",
    "channel_provisioning",
    "channel_home_provenance",
    "channel_home_prepare_evidence",
    "channel_retirement",
    "channel_storage_retention",
    "channel_history_seal",
    "channel_retirement_finalization",
];

pub fn has_marker(document: &Document) -> bool {
    MARKERS.iter().any(|field| document.contains_key(field))
}

pub fn exclude_markers(filter: &mut Document) {
    for field in MARKERS {
        filter.insert(*field, doc! {"$exists": false});
    }
}
