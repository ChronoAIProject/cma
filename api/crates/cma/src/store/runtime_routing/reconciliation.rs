use super::*;
use futures_util::TryStreamExt;
use layer2_core::sandbox::{Sandbox, SandboxStatus};
use std::collections::HashSet;
use tokio::time::Instant;

const CUTOVER_BATCH: u32 = 128;
const CUTOVER_RENEWAL_INTERVAL: Duration = Duration::from_secs(5);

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
        let mut renew_at = Instant::now() + CUTOVER_RENEWAL_INTERVAL;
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
            if cutover && Instant::now() >= renew_at {
                cma_service_migrations::check_fence()
                    .await
                    .map_err(|error| startup_io(&error, "native cutover migration lease lost"))?;
                renew_at = Instant::now() + CUTOVER_RENEWAL_INTERVAL;
            }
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
                let eligible = !allocate_new || !initialized || sandbox.runtime.is_some();
                if eligible && !has_established_route(&established, &self.deployment, &sandbox)? {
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
    ) -> Result<HashSet<String>, String> {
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
            if let Some(key) = cutover_route_id(&self.deployment, &sandbox)? {
                keys.push(key);
            }
        }
        if keys.is_empty() {
            return Ok(HashSet::new());
        }
        let mut routes = self
            .rows
            .find(doc! {"_id":{"$in":keys}})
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
        Ok(recorded)
    }
}

fn has_established_route(
    established: &HashSet<String>,
    deployment: &str,
    sandbox: &Sandbox,
) -> Result<bool, String> {
    if established.is_empty() {
        return Ok(false);
    }
    Ok(cutover_route_id(deployment, sandbox)?.is_some_and(|id| established.contains(&id)))
}

fn cutover_route_id(deployment: &str, sandbox: &Sandbox) -> Result<Option<String>, String> {
    route_target(sandbox, true, false)
        .map(|(generation, _)| {
            RouteKey::new(deployment, sandbox.id.as_str(), generation)
                .map(RouteKey::into_id)
                .map_err(|error| error.to_string())
        })
        .transpose()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cutover_requires_the_repaired_sandbox_generation_route() {
        let at = "2020-01-01T00:00:00Z";
        let mut sandbox: Sandbox = mongodb::bson::deserialize_from_document(doc! {
            "id":"sbx_fixture", "owner":"fixture-owner", "name":"retained fixture",
            "status":"active", "origin":{"type":"manual"},
            "profile":{"id":"sbp_fixture","revision":1_i64,"digest":"a".repeat(64),
                "content":{"cpu_millis":1000,"memory_mib":2048,"agent_provider":"codex",
                    "model_access":"chronoai_managed","max_workspaces":4,"max_agents_per_workspace":4}},
            "credential":{"key_generation":0_i64,"delivered":false,"sign_in":"not_required"},
            "work":{"ready_at":at,"next_fence":1_i64,"attempts":0},
            "limits":{"max_workspaces":4,"max_agents_per_workspace":4},
            "lifecycle":{"next_authority":1_i64,"runtime_generation_high_water":7_i64},
            "runtime":{"runtime_id":"agent-sandbox:fixture:retained","runtime_version":"fixture-image",
                "provision_generation":7_i64,"bound_at":at},
            "last_activity_at":at,"created_at":at,"updated_at":at,"revision":1_i64,
        }).unwrap();
        sandbox.validate().unwrap();
        let mut routes = HashSet::from([cutover_route_id("fixture", &sandbox).unwrap().unwrap()]);
        assert!(has_established_route(&routes, "fixture", &sandbox).unwrap());

        sandbox.revision += 1;
        sandbox.lifecycle.runtime_generation_high_water = 8;
        sandbox.runtime.as_mut().unwrap().provision_generation = Some(8);
        sandbox.validate().unwrap();
        assert!(!has_established_route(&routes, "fixture", &sandbox).unwrap());

        routes.insert(cutover_route_id("fixture", &sandbox).unwrap().unwrap());
        assert!(has_established_route(&routes, "fixture", &sandbox).unwrap());
    }
}
