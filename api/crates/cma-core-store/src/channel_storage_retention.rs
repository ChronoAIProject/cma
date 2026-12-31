//! Generic deletion cannot consume a Channel root's retained recovery records.
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection, Database,
};

/// Presence is enough to hold deletion, including malformed or null markers.
/// Their absence alone is insufficient: retained allocation evidence also wins.
pub const MARKERS: [&str; 8] = [
    "channel_creation",
    "channel_provisioning",
    "channel_home_provenance",
    "channel_home_prepare_evidence",
    "channel_retirement",
    "channel_storage_retention",
    "channel_history_seal",
    "channel_retirement_finalization",
];

// formal: core — Retain any row with a Channel marker. | BSON boundary | Read exact key presence including null. | rules::retains_channel_storage
pub fn has_marker(document: &Document) -> bool {
    crate::rules::retains_channel_storage(&MARKERS.map(|field| document.contains_key(field)))
}

pub fn root_allocation_filter() -> Document {
    doc! { "$or": [
        { "creates_sandbox": true },
        { "record.placement.kind": { "$nin": ["reuse_parent", "existing_agent"] } },
        { "sandbox_admission": { "$exists": true } },
    ] }
}

pub async fn required(
    database: &Database,
    sandbox_id: &str,
    sandbox: Option<&Document>,
    session: Option<&mut ClientSession>,
) -> Result<bool, mongodb::error::Error> {
    required_with_allocations(
        || cma_kit_mongo::majority_collection(database, "bridge_allocations"),
        sandbox_id,
        sandbox,
        session,
    )
    .await
}

pub(crate) async fn required_with_allocations(
    allocations: impl FnOnce() -> Collection<Document>,
    sandbox_id: &str,
    sandbox: Option<&Document>,
    session: Option<&mut ClientSession>,
) -> Result<bool, mongodb::error::Error> {
    if sandbox.is_some_and(has_marker) {
        return Ok(true);
    }
    let allocations = allocations();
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
mod contract_tests {
    use super::*;

    #[test]
    fn retained_root_filter_preserves_stored_field_names() {
        assert!(!has_marker(&doc! { "channel_child_cleanup": true }));
        assert!(has_marker(&doc! { "channel_history_seal": null }));
        assert!(!has_marker(
            &doc! { "channel_history_seal_sha256": "fixture" }
        ));
        assert_eq!(
            root_allocation_filter(),
            doc! { "$or": [
                {"creates_sandbox": true},
                {"record.placement.kind": {"$nin": ["reuse_parent", "existing_agent"]}},
                {"sandbox_admission": {"$exists": true}},
            ]}
        );
    }
}
