//! Generic deletion cannot consume a Channel root's retained recovery records.
use crate::rules::retains_channel_storage;
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection, Database,
};

/// Presence is enough to hold deletion, including malformed or null markers.
/// Their absence alone is insufficient: retained allocation evidence also wins.
const MARKERS: [&str; 8] = [
    "channel_creation",
    "channel_provisioning",
    "channel_home_provenance",
    "channel_home_prepare_evidence",
    "channel_retirement",
    "channel_storage_retention",
    "channel_history_seal",
    "channel_retirement_finalization",
];

// formal: core — Read exact BSON key presence including null and apply the retention rule. | rules::retains_channel_storage
pub fn has_marker(document: &Document) -> bool {
    retains_channel_storage(&MARKERS.map(|field| document.contains_key(field)))
}

// Proof open — Prove the exact BSON key updates and preservation of all unrelated filter fields.
pub fn exclude_markers(filter: &mut Document) {
    for field in MARKERS {
        filter.insert(field, doc! {"$exists": false});
    }
}

// formal: no decision — Return the fixed MongoDB selector for retained root records.
pub fn root_allocation_filter() -> Document {
    doc! { "$or": [
        { "creates_sandbox": true },
        { "record.placement.kind": { "$nin": ["reuse_parent", "existing_agent"] } },
        { "sandbox_admission": { "$exists": true } },
    ] }
}

// Proof open — Prove the selector fields and marker-first query plan before entering the MongoDB session API.
pub async fn required(
    database: &Database,
    sandbox_id: &str,
    sandbox: Option<&Document>,
    session: Option<&mut ClientSession>,
) -> Result<bool, mongodb::error::Error> {
    if sandbox.is_some_and(has_marker) {
        return Ok(true);
    }
    let allocations: Collection<Document> =
        cma_kit_mongo::majority_collection(database, "bridge_allocations");
    let mut target = root_allocation_filter();
    target.insert("record.placement.target.sandbox_id", sandbox_id);
    let query = allocations.find_one(doc! { "$or": [
        { "sandbox_admission.sandbox_id": sandbox_id },
        target,
    ] });
    let retained = match session {
        Some(session) => query.session(session).await?,
        None => query.await?,
    };
    Ok(retained.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_root_filter_preserves_stored_field_names() {
        assert_eq!(
            root_allocation_filter(),
            doc! { "$or": [
                { "creates_sandbox": true },
                { "record.placement.kind": { "$nin": ["reuse_parent", "existing_agent"] } },
                { "sandbox_admission": { "$exists": true } },
            ] }
        );
        assert!(has_marker(&doc! {"channel_history_seal": null}));
        assert!(!has_marker(
            &doc! {"channel_history_seal_sha256": "fixture"}
        ));
    }
}
