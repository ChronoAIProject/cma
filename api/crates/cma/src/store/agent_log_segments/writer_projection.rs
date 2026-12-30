//! Pure, bounded publication delta. Coalesce evidence keys after sequential
//! folding so repeated changes in one batch never issue competing upserts.
use layer2_core::sandbox::{
    store::SandboxStoreError, Agent, AgentLogEntry, AgentLogProjectionState,
};
use std::collections::BTreeMap;

use super::writer_plan::SourceFormat;
use super::{corrupt, projection, Head};
use crate::store::agent_log_integrity::ensure_append_batch_size;

pub(super) use cma_core_store::agent_log_storage::publication_projection::ProjectionDelta;
use cma_core_store::agent_log_storage::publication_projection::{
    build_projection_delta, require_projection_source,
};

pub(super) fn plan(
    current: &Agent,
    next: &Agent,
    before: &Head,
    after: &Head,
    state: &AgentLogProjectionState,
    logs: &[AgentLogEntry],
    source: SourceFormat,
) -> Result<ProjectionDelta, SandboxStoreError> {
    ensure_append_batch_size(logs.len())?;
    require_projection_source(current, next, before, after, logs.len() as i64, source)?;
    let (state, changes) = state
        .plan_publication(current, next, logs)
        .map_err(SandboxStoreError::Corrupt)?;
    let mut evidence = BTreeMap::new();
    for change in changes {
        let row = projection::plan(after, change)?;
        let key = row.get_str("_id").map_err(|_| corrupt())?.to_owned();
        evidence.insert(key, row);
    }
    for row in evidence.values() {
        projection::read_evidence(
            after,
            row.get_str("kind").map_err(|_| corrupt())?,
            row.get_str("entity_key").map_err(|_| corrupt())?,
            row.clone(),
        )?;
    }
    build_projection_delta(before, after, state, evidence)
}

#[cfg(test)]
#[path = "writer_projection_tests.rs"]
pub(super) mod tests;
