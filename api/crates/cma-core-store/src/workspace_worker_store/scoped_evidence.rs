//! Workspace claim evidence decoded from persisted BSON.

use mongodb::bson::{doc, Bson, Document};

#[doc(hidden)]
pub mod discovery;
pub use discovery::scoped_page;

#[doc(hidden)]
pub mod id_list;
#[doc(hidden)]
pub mod lease_choice;
#[doc(hidden)]
pub mod rules;

// formal: core — Read the victims only from a record with exactly the two expected keys. | BSON Document | decode_victims judges both lists. | workspace_worker_store::scoped_evidence::rules::victim_fields
pub fn read_admitted_victims(admitted: Option<&Document>) -> Option<(Vec<&str>, Vec<&str>)> {
    let fields = rules::victim_fields(admitted.map(|record| record.len()))?;
    decode_victims(admitted?, fields)
}

// formal: core — Return both lists only when both were decoded. | BSON Document | decode_ids judges each list. | workspace_worker_store::scoped_evidence::rules::decoded_victims
fn decode_victims(
    record: &Document,
    fields: rules::VictimFields,
) -> Option<(Vec<&str>, Vec<&str>)> {
    let agents = decode_ids(record, fields.agents);
    let worktrees = agents
        .as_ref()
        .and_then(|_| decode_ids(record, fields.worktrees));
    rules::decoded_victims(agents, worktrees)
}

// formal: core — Read the array and the text of every entry. A missing array and any other entry refuse the list. | workspace_worker_store::scoped_evidence::id_list::decoded_ids
fn decode_ids<'a>(row: &'a Document, field: &str) -> Option<Vec<&'a str>> {
    let stored = row.get_array(field).ok();
    let texts: Option<Vec<_>> = stored.map(|ids| ids.iter().map(Bson::as_str).collect());
    id_list::decoded_ids(texts.as_deref())
}

// formal: core — Look for the exact origin key. A value of another shape counts as present. | BSON | workspace_worker_store::scoped_evidence::rules::origin_field names the key. | workspace_worker_store::scoped_evidence::rules::origin_present
pub fn admitted_origin_present(raw: &Bson) -> bool {
    rules::origin_present(
        raw.as_document()
            .map(|lease| lease.contains_key(rules::origin_field())),
    )
}

// formal: core — Render the proved continuation after one Workspace under the caller's filter. | workspace_worker_store::scoped_evidence::rules::cursor_filter
pub fn after_workspace(filter: Document, ready_at: &str, id: &str) -> Document {
    let plan = rules::cursor_filter(ready_at, id);
    doc! { (plan.conjunction): [filter, { (plan.alternatives): [
        { (plan.ready_field): { (plan.later): plan.ready_at } },
        { (plan.ready_field): plan.ready_at, (plan.id_field): { (plan.later): plan.workspace } },
    ] }] }
}

// formal: blocked — Render the planned parent filter with its own keys and values. | BSON Document | No choice here. Decided by workspace_worker_store::scoped_evidence::rules::parent_read. | workspace_scoped_evidence::numbered_claim_keeps_exact_parent_and_decline_boundaries
pub fn encode_parent_read(plan: &rules::ParentRead<'_>) -> Document {
    let (id, identity) = plan.id;
    let (shard_key, shard) = plan.shard;
    let (owner_key, owner) = plan.owner;
    let (maintenance, op, exists) = plan.maintenance;
    doc! { id: identity, shard_key: shard, owner_key: owner, maintenance: { op: exists } }
}

// formal: blocked — Render the planned lock and its fence increment with their own keys and values. | BSON Document | No choice here. Decided by workspace_worker_store::scoped_evidence::rules::parent_lock. | workspace_scoped_evidence::numbered_claim_keeps_exact_parent_and_decline_boundaries
pub fn parent_lock_documents(plan: rules::ParentLock<'_>) -> (Document, Document) {
    let (revision_key, revision) = plan.revision;
    let (fence, delta) = plan.fence;
    (
        doc! { (plan.conjunction): [encode_parent_read(&plan.read), {
            revision_key: revision,
            (plan.shard_expression): { (plan.exact): [plan.stored_shard, plan.read.shard.1] },
        }] },
        doc! { (plan.update): { fence: delta } },
    )
}
