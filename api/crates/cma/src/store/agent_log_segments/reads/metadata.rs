use super::*;
use crate::store::agent_log_segments::capture::preview_budget::PreviewBudget;
use cma_core_store::agent_log_segments::reads::metadata;
use cma_core_store::agent_log_segments::Seal;
pub(in crate::store::agent_log_segments) use metadata::PrefetchedHead;

pub(in crate::store) async fn read_head(
    store: &MongoSandboxStore,
    aggregate: &Document,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Head> {
    metadata::read_head_inner::<CmaReadPort>(
        &database(store),
        Some(&store.source_keys_index_verified),
        aggregate,
        session,
        snapshot,
        None,
        None,
        None,
    )
    .await
}

pub(in crate::store::agent_log_segments) async fn read_head_with_prefetched(
    store: &MongoSandboxStore,
    aggregate: &Document,
    session: &mut ClientSession,
    snapshot: bool,
    prefetched: Option<PrefetchedHead>,
) -> Result<Head> {
    metadata::read_head_inner::<CmaReadPort>(
        &database(store),
        Some(&store.source_keys_index_verified),
        aggregate,
        session,
        snapshot,
        None,
        None,
        prefetched,
    )
    .await
}

pub(in crate::store::agent_log_segments) async fn read_export_head(
    store: &MongoSandboxStore,
    aggregate: &Document,
    session: &mut ClientSession,
    max_entries: i64,
    max_bytes: i64,
) -> Result<Head> {
    metadata::read_head_inner::<CmaReadPort>(
        &database(store),
        Some(&store.source_keys_index_verified),
        aggregate,
        session,
        true,
        Some((max_entries, max_bytes)),
        None,
        None,
    )
    .await
}

pub(in crate::store::agent_log_segments) async fn seal_at(
    store: &MongoSandboxStore,
    head: &Head,
    ordinal: i64,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Seal> {
    seal_at_from(&database(store), head, ordinal, session, snapshot, None).await
}

pub(in crate::store::agent_log_segments) async fn seal_at_from(
    db: &Database,
    head: &Head,
    ordinal: i64,
    session: &mut ClientSession,
    snapshot: bool,
    budget: Option<&mut PreviewBudget>,
) -> Result<Seal> {
    metadata::seal_at_from(db, head, ordinal, session, snapshot, budget).await
}

pub(in crate::store::agent_log_segments) async fn preview_head(
    store: &MongoSandboxStore,
    row: &Document,
    session: &mut ClientSession,
    budget: &mut PreviewBudget,
) -> Result<Head> {
    metadata::read_head_inner::<CmaReadPort>(
        &database(store),
        Some(&store.source_keys_index_verified),
        row,
        session,
        true,
        None,
        Some(budget),
        None,
    )
    .await
}
pub(in crate::store::agent_log_segments) async fn preview_seal_at(
    store: &MongoSandboxStore,
    head: &Head,
    ordinal: i64,
    session: &mut ClientSession,
    budget: &mut PreviewBudget,
) -> Result<Seal> {
    seal_at_from(&database(store), head, ordinal, session, true, Some(budget)).await
}
