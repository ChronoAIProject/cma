//! Replayable allocation-day projection over the retained cache and raw ledger.
use crate::{
    allocation_operation,
    allocation_rollup_rules::allocation_rollup_raw_source,
    allocation_rollup_source::AllocationLedgerSource,
    sandbox_metrics::{allocation, Range, Result},
    sandbox_usage::SandboxUsage,
    transaction_scope,
    usage_rollups::{cache_update, read_rollups, COLLECTION},
    ALLOCATION_DB_DEADLINE,
};
use mongodb::ClientSession;
use std::collections::BTreeMap;

impl AllocationLedgerSource<'_> {
    // formal: core — Read the MongoDB cache under the original deadline and project only the IDs that missed. | allocation_rollup_rules::allocation_rollup_raw_source
    pub async fn allocation_periods<Timer>(
        &self,
        session: &mut ClientSession,
        states: &[SandboxUsage],
        range: Range,
        start_read: impl FnOnce() -> Result<Timer>,
    ) -> Result<BTreeMap<String, allocation::Projection>> {
        allocation_operation(async {
            let _timer = start_read()?;
            let ids: Vec<_> = states
                .iter()
                .map(|state| state.sandbox_id.as_str())
                .collect();
            let mut cached = read_rollups(
                self.store.collection(COLLECTION),
                session,
                states,
                &ids,
                range,
                ALLOCATION_DB_DEADLINE,
            )
            .await?;
            let missing: Vec<_> = ids
                .into_iter()
                .filter(|id| !cached.contains_key(*id))
                .collect();
            if missing.is_empty() {
                return Ok(cached);
            }
            let events = self
                .allocation_slice_events(session, &missing, range)
                .await?;
            let mut updates = Vec::new();
            for state in states
                .iter()
                .filter(|state| allocation_rollup_raw_source(&missing, state.sandbox_id.as_str()))
            {
                let projection = allocation::project(
                    state,
                    events
                        .get(state.sandbox_id.as_str())
                        .map(Vec::as_slice)
                        .unwrap_or_default(),
                    range,
                );
                updates.push(cache_update(state, range, &projection)?);
                cached.insert(state.sandbox_id.to_string(), projection);
            }
            if !updates.is_empty() {
                self.store
                    .bulk_updates_with_deadline(COLLECTION, updates, None, ALLOCATION_DB_DEADLINE)
                    .await
                    .map_err(transaction_scope::into_domain)?;
            }
            Ok(cached)
        })
        .await
    }
}
