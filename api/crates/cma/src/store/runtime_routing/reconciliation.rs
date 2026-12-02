use super::*;
use futures_util::TryStreamExt;
use layer2_core::sandbox::{Sandbox, SandboxStatus};
use std::collections::HashSet;

const CUTOVER_BATCH: u32 = 128;

impl MongoRuntimeRouting {
    pub(super) async fn reconcile_retained_rows(
        &self,
        allocate_new: bool,
        pause: Option<Duration>,
    ) -> Result<(), String> {
        let initialized = self.initialized().await?;
        let cutover = allocate_new && !initialized && pause.is_none();
        let batch_size = if cutover {
            CUTOVER_BATCH
        } else {
            RECONCILE_BATCH
        };
        let mut batches = self
            .sandboxes
            .find(doc! {})
            .sort(doc! {"_id": 1})
            .hint(Hint::Name("_id_".into()))
            .batch_size(batch_size)
            .await
            .map_err(|error| startup_io(&error, "cannot read retained runtime routes"))?
            .try_chunks(batch_size as usize);
        while let Some(batch) = batches
            .try_next()
            .await
            .map_err(|error| startup_io(&error.1, "cannot read retained runtime routes"))?
        {
            let full_batch = batch.len() == batch_size as usize;
            let established = if cutover {
                self.established_cutover_routes(&batch).await?
            } else {
                HashSet::new()
            };
            for row in batch {
                let Some(sandbox) = self.retained_candidate(row).await? else {
                    continue;
                };
                if (!allocate_new || !initialized || sandbox.runtime.is_some())
                    && !established.contains(&sandbox.id)
                {
                    self.reconcile_sandbox(sandbox.id.as_str(), allocate_new, initialized)
                        .await?;
                }
            }
            if let Some(duration) = pause.filter(|_| full_batch) {
                tokio::time::sleep(duration).await;
            }
        }
        let quarantined = self
            .sandboxes
            .count_documents(
                doc! { (super::super::sandbox_quarantine::FIELD): { "$exists": true } },
            )
            .await
            .map_err(|error| startup_io(&error, "cannot count quarantined Sandboxes"))?;
        metrics::gauge!("cma_retained_sandbox_quarantined").set(quarantined as f64);
        Ok(())
    }

    /// Recheck the current Sandbox generation in bulk. Only a known durable
    /// route can bypass per-Sandbox reconciliation and its write fence.
    async fn established_cutover_routes(
        &self,
        batch: &[Document],
    ) -> Result<HashSet<layer2_core::SandboxId>, String> {
        let ids = batch
            .iter()
            .filter_map(|row| row.get_str("_id").ok())
            .collect::<Vec<_>>();
        if ids.is_empty() {
            return Ok(HashSet::new());
        }
        let mut current = self
            .sandboxes
            .find(doc! {"_id":{"$in":ids}})
            .max_time(VERIFY_LIMIT)
            .await
            .map_err(|error| startup_io(&error, "retained runtime authority is unavailable"))?;
        let mut keys = Vec::new();
        while let Some(row) = current
            .try_next()
            .await
            .map_err(|error| startup_io(&error, "retained runtime authority is unavailable"))?
        {
            if super::super::sandbox_quarantine::contains(&row) {
                continue;
            }
            let Ok(sandbox) = super::super::sandboxes::read_sandbox(&row) else {
                continue;
            };
            if let Some((generation, _)) = route_target(&sandbox, true, false) {
                let key = RouteKey::new(&self.deployment, sandbox.id.as_str(), generation)
                    .map_err(|error| error.to_string())?
                    .into_id();
                keys.push((sandbox.id, key));
            }
        }
        if keys.is_empty() {
            return Ok(HashSet::new());
        }
        let route_ids = keys.iter().map(|(_, key)| key.as_str()).collect::<Vec<_>>();
        let mut routes = self
            .rows
            .find(doc! {"_id":{"$in":route_ids}})
            .projection(doc! {"_id":1,"backend":1})
            .max_time(VERIFY_LIMIT)
            .await
            .map_err(|error| startup_io(&error, "runtime routing store is unavailable"))?;
        let mut recorded = HashSet::new();
        while let Some(row) = routes
            .try_next()
            .await
            .map_err(|error| startup_io(&error, "runtime routing store is unavailable"))?
        {
            route::read_backend(&row).map_err(|error| error.to_string())?;
            let key = row
                .get_str("_id")
                .map_err(|_| "invalid recorded runtime route key")?;
            recorded.insert(key.to_owned());
        }
        Ok(keys
            .into_iter()
            .filter_map(|(id, key)| recorded.contains(&key).then_some(id))
            .collect())
    }
}

pub(super) fn route_target(
    sandbox: &Sandbox,
    native: bool,
    initialized: bool,
) -> Option<(u64, Option<Backend>)> {
    let high_water = sandbox.lifecycle.runtime_generation_high_water.max(1);
    match &sandbox.runtime {
        Some(runtime) => Some((
            runtime.provision_generation.unwrap_or(high_water),
            Some(Backend::from_runtime_id(&runtime.runtime_id)),
        )),
        None if !native => Some((high_water, Some(Backend::Opensandbox))),
        None if initialized || sandbox.status == SandboxStatus::Retired => None,
        None => Some((high_water, None)),
    }
}
