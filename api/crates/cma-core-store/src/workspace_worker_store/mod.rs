//! Snapshot reads and compare-and-set for scoped Workspace worker leases.

pub mod due_page;
pub mod scoped_evidence;
use mongodb::bson::{doc, Bson, Document};
use mongodb::{error::Error, options::ReturnDocument, ClientSession, Collection, Cursor};

pub mod lease_rules;
pub mod query_rules;
pub use lease_rules::{lease_fences, LeaseFences};

// formal: core — Encode the proved due discovery query in BSON. | BSON Document | Emit the supplied shard, cutoffs and all three work branches. | workspace_worker_store::query_rules::due_lease
pub fn due_lease_filter(schema_version: i64, shards: Vec<i32>, now: &str) -> Document {
    let query = query_rules::due_lease(schema_version, shards, now);
    doc! {
        "document_schema_version": query.schema,
        "shard_id": { (query.shard_membership): query.shards },
        "work_pending": query.pending,
        "work_ready_at": { (query.cutoff_comparison): query.ready_through },
        (query.conjunction): [
            {(query.alternative): Vec::from(query.lease_options.map(encode_lease_expiry))},
            {(query.alternative): [
                {"status": query.preparation.0, "op_lease.op_kind": query.preparation.1},
                {"status": query.removal.0, "op_lease.op_kind": query.removal.1},
                {
                    "op_lease": {(query.existence): query.orphan_operation_exists},
                    "status": query.orphan_status,
                    (query.orphan_null_fields.0): Bson::Null,
                    "record.work.next_fence": query.orphan_next_fence,
                    "record.work.attempts": query.orphan_attempts,
                    (query.orphan_null_fields.1): Bson::Null,
                    (query.orphan_null_fields.2): Bson::Null,
                },
            ]},
        ],
    }
}

// formal: core — Encode each proved lease alternative in BSON. | BSON Document | Map the selected variant to a null test or an exact cutoff. | workspace_worker_store::query_rules::due_lease
fn encode_lease_expiry(expiry: query_rules::LeaseExpiry<'_>) -> Document {
    match expiry {
        query_rules::LeaseExpiry::Unleased(field) => doc! {(field): Bson::Null},
        query_rules::LeaseExpiry::Expired(field, comparison, through) => {
            doc! {(field): {(comparison): through}}
        }
    }
}

// formal: core — Open the driver cursor with the proved due ordering and bound. | MongoDB driver | Forward the two sort keys in order and the supplied filter. | workspace_worker_store::query_rules::due_order
pub async fn find_due_leases(
    workspaces: &Collection<Document>,
    filter: Document,
    limit: u16,
) -> Result<Cursor<Document>, Error> {
    let order = query_rules::due_order(limit);
    workspaces
        .find(filter)
        .sort(doc! { (order.first.0): order.first.1, (order.second.0): order.second.1 })
        .limit(order.limit)
        .await
}

// formal: core — Encode the proved revision-qualified lookup and projection. | BSON Document | Emit the requested identity and revision and project the operation lease. | workspace_worker_store::query_rules::orphan_lease
pub fn orphan_lease_lookup(id: &str, revision: i64) -> (Document, Document) {
    let query = query_rules::orphan_lease(id, revision);
    (
        doc! { "_id": query.id, "revision": query.revision },
        doc! { (query.projection.0): query.projection.1 },
    )
}

// formal: core — Execute the revision-qualified lookup with the caller's session. | MongoDB driver | Forward the exact filter and projection. | workspace_worker_store::query_rules::orphan_lease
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

// formal: core — Encode the proved numbered lease projection. | BSON Document | Include the binding, previous work fence equality and MongoDB server clock. | workspace_worker_store::query_rules::numbered_lease
pub fn numbered_lease_projection(binding_matches: Document, fences: LeaseFences) -> Document {
    encode_numbered_projection(query_rules::numbered_lease((), binding_matches, fences))
}

// formal: no decision — Encode the supplied fields and expression into MongoDB BSON.
fn encode_numbered_projection<I>(query: query_rules::NumberedLease<I, Document>) -> Document {
    doc! {
        (query.lease): 1,
        (query.claim): 1,
        (query.target): 1,
        "claim_time_ms": {(query.clock_conversion): query.clock},
        "incumbent_matches_claim": {(query.conjunction): [
            query.binding,
            {(query.comparison): [query.claim_fence, query.previous]},
        ]},
    }
}

// formal: core — Read numbered custody and server time in the caller's session. | MongoDB driver | Apply the proved Workspace key and projection together. | workspace_worker_store::query_rules::numbered_lease
pub async fn read_numbered_lease(
    workspaces: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    binding_matches: Document,
    fences: LeaseFences,
) -> Result<Option<Document>, Error> {
    let query = query_rules::numbered_lease(id, binding_matches, fences);
    workspaces
        .find_one(doc! { "_id": query.id })
        .projection(encode_numbered_projection(query))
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
// formal: core — Encode the proved numbered claim and mirror fields. | BSON Document | Clone the operation, omit the lease expiry from the claim and forward both fences and expiry mirrors. | workspace_worker_store::query_rules::numbered_write
pub fn numbered_lease_documents(
    operation: Document,
    work_fence: i64,
    originating_fence: i64,
    expires_at: &str,
) -> (Document, Document) {
    let write = query_rules::numbered_write(operation, work_fence, originating_fence, expires_at);
    let mut claim = write.operation.clone();
    claim.remove(write.omit_from_claim);
    claim.insert("work_fence", write.work_fence);
    claim.insert("originating_fence", write.originating_fence);
    let update = doc! {"$set": {
        "workspace_operation_claim": claim,
        "work_lease_expires_at": write.work_expiry,
        "record.work.lease.expires_at": write.record_expiry,
    }};
    (write.operation, update)
}
