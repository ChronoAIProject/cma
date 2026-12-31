//! Generic deletion cannot consume a Channel root's retained recovery records.
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection, Database,
};

#[doc(hidden)]
pub mod rules;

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

// formal: core — Encode the three independent root-allocation alternatives. | BSON Document | Preserve the declared fields, reuse exclusions and original operators. | channel_storage_retention::rules::root_fields
pub fn root_allocation_filter() -> Document {
    let fields = rules::root_fields();
    doc! { (fields.alternatives): [
        { (fields.creates_sandbox.0): fields.creates_sandbox.1 },
        { (fields.placement_kind): { (fields.excluded): [fields.reuse_parent, fields.existing_agent] } },
        { (fields.sandbox_admission): { (fields.present.0): fields.present.1 } },
    ] }
}

// formal: core — Read bridge allocation evidence with majority options and the supplied session. | MongoDB Collection | Forward the original Sandbox, observed row and session to the selection. | channel_storage_retention::rules::allocation_lookup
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

// formal: core — Hold on any Channel marker or an allocation for the original Sandbox. | MongoDB find_one | A marker skips the query. Otherwise select the exact predicate and return whether the observed row exists. | channel_storage_retention::rules::allocation_lookup
pub(crate) async fn required_with_allocations(
    allocations: impl FnOnce() -> Collection<Document>,
    sandbox_id: &str,
    sandbox: Option<&Document>,
    session: Option<&mut ClientSession>,
) -> Result<bool, mongodb::error::Error> {
    let Some(filter) = allocation_filter(sandbox.is_some_and(has_marker), sandbox_id) else {
        return Ok(true);
    };
    let allocations = allocations();
    let query = allocations.find_one(filter);
    let retained = match session {
        Some(session) => query.session(session).await?,
        None => query.await?,
    };
    Ok(retained.is_some())
}

// formal: core — Encode the admission and root-placement alternatives for the same unmarked Sandbox. | BSON Document | Preserve the plan fields and original root selector. | channel_storage_retention::rules::allocation_lookup
fn allocation_filter(marked: bool, sandbox_id: &str) -> Option<Document> {
    let lookup = rules::allocation_lookup(marked, sandbox_id)?;
    let mut target = root_allocation_filter();
    target.insert(lookup.placement_id, lookup.sandbox_id);
    Some(doc! { (lookup.alternatives): [
        { (lookup.admission_id): lookup.sandbox_id },
        target,
    ] })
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
        use std::{
            future::Future,
            task::{Context, Poll, Waker},
        };

        let marker = doc! { "channel_history_seal": null };
        let protected = required_with_allocations(
            || panic!("a retained marker must prevent the allocation query"),
            "sbx_channel",
            Some(&marker),
            None,
        );
        let mut protected = std::pin::pin!(protected);
        assert!(matches!(
            protected
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop())),
            Poll::Ready(Ok(true))
        ));
        assert!(allocation_filter(true, "sbx_channel").is_none());
        assert_eq!(
            allocation_filter(false, "sbx_channel").unwrap(),
            doc! { "$or": [
                {"sandbox_admission.sandbox_id": "sbx_channel"},
                {
                    "$or": [
                        {"creates_sandbox": true},
                        {"record.placement.kind": {"$nin": ["reuse_parent", "existing_agent"]}},
                        {"sandbox_admission": {"$exists": true}},
                    ],
                    "record.placement.target.sandbox_id": "sbx_channel",
                }
            ]}
        );
    }
}
