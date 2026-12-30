//! Snapshot reads and compare-and-set for scoped Workspace worker leases.

use mongodb::bson::{doc, Bson, Document};
use mongodb::{error::Error, options::ReturnDocument, ClientSession, Collection, Cursor};

pub mod discovery;
pub mod discovery_rules;
pub mod lease_rules;
pub mod orphan;
pub mod orphan_rules;
pub use lease_rules::{lease_fences, LeaseFences};

// formal: blocked — Construct the exact due discovery predicate for preparation and removal. | BSON | The BSON predicate supplies the stored status, lease and first-preparation fields. | workspace_worker_store::workspace_discovery_keeps_the_exact_due_and_first_preparation_filter
pub fn due_lease_filter(schema_version: i64, shards: Vec<i32>, now: &str) -> Document {
    doc! {
        "document_schema_version": schema_version,
        "shard_id": { "$in": shards },
        "work_pending": true,
        "work_ready_at": { "$lte": now },
        "$and": [
            {"$or": [
                { "work_lease_expires_at": Bson::Null },
                { "work_lease_expires_at": { "$lte": now } },
            ]},
            {"$or": [
                {"status": "preparing", "op_lease.op_kind": "create_workspace"},
                {"status": "removing", "op_lease.op_kind": "remove_workspace"},
                {
                    "op_lease": {"$exists": false},
                    "status": "preparing",
                    "record.work.lease": Bson::Null,
                    "record.work.next_fence": 1_i64,
                    "record.work.attempts": 0_i64,
                    "record.work.prepare_recovery": Bson::Null,
                    "record.resolved_commit": Bson::Null,
                },
            ]},
        ],
    }
}

// formal: blocked — Read a bounded cursor ordered by ready time then Workspace identity. | MongoDB driver | The cursor and sort execute through the MongoDB driver. | workspace_worker_store::workspace_discovery_keeps_the_exact_due_and_first_preparation_filter
pub async fn find_due_leases(
    workspaces: &Collection<Document>,
    filter: Document,
    limit: u16,
) -> Result<Cursor<Document>, Error> {
    workspaces
        .find(filter)
        .sort(doc! { "work_ready_at": 1, "_id": 1 })
        .limit(i64::from(limit))
        .await
}

// formal: blocked — Construct the exact revision-qualified lookup and projection. | BSON | Project the BSON identity, revision and operation lease field. | workspace_worker_store::workspace_orphan_lease_lookup_binds_the_exact_revision
pub fn orphan_lease_lookup(id: &str, revision: i64) -> (Document, Document) {
    (
        doc! { "_id": id, "revision": revision },
        doc! { "op_lease": 1 },
    )
}

// formal: blocked — The revision filter and lease projection execute with the caller's MongoDB session. | MongoDB driver | The MongoDB driver applies the tested predicate and projection in the supplied session. | workspace_worker_store::workspace_orphan_lease_lookup_binds_the_exact_revision
pub async fn read_orphan_lease(
    workspaces: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    revision: i64,
) -> Result<Option<Document>, Error> {
    let (filter, projection) = orphan_lease_lookup(id, revision);
    workspaces
        .find_one(filter)
        .projection(projection)
        .session(session)
        .await
}

// formal: blocked — The exact incumbent predicate and clock projection run in MongoDB. | BSON | The BSON expression compares the stored incumbent and projects the server clock. | workspace_worker_store::workspace_numbered_lease_projection_binds_the_prior_fence_and_server_time
pub fn numbered_lease_projection(binding_matches: Document, fences: LeaseFences) -> Document {
    doc! {
        "op_lease": 1,
        "workspace_operation_claim": 1,
        "workspace_effect_target": 1,
        "claim_time_ms": {"$toLong": "$$NOW"},
        "incumbent_matches_claim": {"$and": [
            binding_matches,
            {"$eq": ["$workspace_operation_claim.work_fence", fences.previous]},
        ]},
    }
}

// formal: blocked — MongoDB provides the server clock and retained custody within the caller's transaction. | MongoDB driver | The tested BSON projection reads the MongoDB clock and incumbent in the supplied session. | workspace_worker_store::workspace_numbered_lease_projection_binds_the_prior_fence_and_server_time
pub async fn read_numbered_lease(
    workspaces: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    binding_matches: Document,
    fences: LeaseFences,
) -> Result<Option<Document>, Error> {
    workspaces
        .find_one(doc! { "_id": id })
        .projection(numbered_lease_projection(binding_matches, fences))
        .session(session)
        .await
}

// formal: blocked — MongoDB matches the supplied claim filter and returns the updated row in the caller's transaction. | MongoDB driver | The driver applies the tested BSON filter and numbered update in the supplied session. | workspace_worker_store::workspace_numbered_lease_update_keeps_the_binding_and_expiry_mirrors
pub async fn compare_and_set_lease(
    workspaces: &Collection<Document>,
    session: &mut ClientSession,
    filter: Document,
    update: Vec<Document>,
) -> Result<Option<Document>, Error> {
    workspaces
        .find_one_and_update(filter, update)
        .return_document(ReturnDocument::After)
        .session(session)
        .await
}

/// Keep the numbered lease intact for the guarded write and store its
/// binding alongside both mirrors of ordinary work expiry.
// formal: blocked — Construct the exact binding and mirrored expiry values. | BSON | Store the numbered claim and mirror its original expiry through BSON fields. | workspace_worker_store::workspace_numbered_lease_update_keeps_the_binding_and_expiry_mirrors
pub fn numbered_lease_documents(
    operation: Document,
    work_fence: i64,
    originating_fence: i64,
    expires_at: &str,
) -> (Document, Document) {
    let mut claim = operation.clone();
    claim.remove("lease_until_ms");
    claim.insert("work_fence", work_fence);
    claim.insert("originating_fence", originating_fence);
    let update = doc! {"$set": {
        "workspace_operation_claim": claim,
        "work_lease_expires_at": expires_at,
        "record.work.lease.expires_at": expires_at,
    }};
    (operation, update)
}
