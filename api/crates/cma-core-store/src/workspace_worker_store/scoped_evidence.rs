//! Workspace claim evidence decoded from persisted BSON.

use mongodb::bson::{doc, Bson, Document};

#[doc(hidden)]
pub mod lease_choice;
#[doc(hidden)]
pub mod rules;

pub fn read_admitted_victims(admitted: Option<&Document>) -> Option<(Vec<&str>, Vec<&str>)> {
    let fields = rules::victim_fields(admitted.map(|record| record.len()))?;
    let record = admitted?;
    let agents = decode_ids(record, fields.agents);
    let worktrees = agents
        .as_ref()
        .and_then(|_| decode_ids(record, fields.worktrees));
    rules::decoded_victims(agents, worktrees)
}

fn decode_ids<'a>(row: &'a Document, field: &str) -> Option<Vec<&'a str>> {
    row.get_array(field)
        .ok()?
        .iter()
        .map(Bson::as_str)
        .collect()
}

pub fn admitted_origin_present(raw: &Bson) -> bool {
    rules::origin_present(
        raw.as_document()
            .map(|lease| lease.contains_key(rules::origin_field())),
    )
}

pub fn after_workspace(filter: Document, ready_at: &str, id: &str) -> Document {
    let plan = rules::cursor_filter(ready_at, id);
    doc! { (plan.conjunction): [filter, { (plan.alternatives): [
        { (plan.ready_field): { (plan.later): plan.ready_at } },
        { (plan.ready_field): plan.ready_at, (plan.id_field): { (plan.later): plan.workspace } },
    ] }] }
}

pub fn scoped_page<Key>(
    scope: &cma_sandbox_domain::placement::WorkScope<'_>,
    after: Option<&cma_sandbox_domain::placement::ScopedCursor<Key>>,
    limit: u16,
) -> cma_operation_runner::writer::Page {
    cma_operation_runner::writer::page(
        limit,
        layer2_core::sandbox::store::MAX_PAGE_SIZE,
        scope,
        after.map(|cursor| cursor.placement_revision),
        cma_sandbox_domain::ownership::PROTOCOL_VERSION,
    )
}

pub fn encode_parent_read(plan: &rules::ParentRead<'_>) -> Document {
    let (id, identity) = plan.id;
    let (shard_key, shard) = plan.shard;
    let (owner_key, owner) = plan.owner;
    let (maintenance, op, exists) = plan.maintenance;
    doc! { id: identity, shard_key: shard, owner_key: owner, maintenance: { op: exists } }
}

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
