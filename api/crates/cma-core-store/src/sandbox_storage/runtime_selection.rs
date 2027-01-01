//! Which provider serves a Sandbox generation, and the walk that records it for every retained Sandbox.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use futures_util::TryStreamExt;
use layer2_core::sandbox::Sandbox;
use layer3_adapter::AdapterError;
use mongodb::{
    bson::{doc, Document},
    error::Error,
    options::Hint,
    Collection,
};
use tokio::time::Instant;

use super::runtime_cutover::retained_candidate;
use super::runtime_route::{read_backend, Backend, RouteKey};
use super::sandbox_records::{read_sandbox, SandboxRowSchema};

pub mod rules;
use rules::{
    allocation_route, batch_is_full, batch_pause, cutover_covered, cutover_recorded,
    fence_renewal_due, migration_receipt, retained_route_target, retained_walk, route_missing,
    route_wanted, unmigrated_backend, AllocationRoute, HeldRuntime, MigrationReceipt,
};

pub const COLLECTION: &str = "runtime_backend_routes";
pub const VERIFY_LIMIT: Duration = Duration::from_secs(2);

/// The process that owns the routes: its startup observer, the quarantine and the fenced route write.
#[async_trait::async_trait]
pub trait RouteHost: Sync {
    /// Note whether this driver failure may pass by itself, and return that answer.
    fn observe(&self, error: &Error, ambiguous_write: bool) -> bool;
    /// Note whether the latest failure may pass by itself.
    fn record(&self, retryable: bool);
    /// Hold a damaged row for repair, or return its Sandbox when a repair came first.
    async fn quarantine(&self, row: Document) -> Result<Option<Sandbox>, String>;
    /// Record the route of one Sandbox under the fence of its current row.
    async fn reconcile_sandbox(
        &self,
        id: &str,
        native: bool,
        initialized: bool,
    ) -> Result<(), String>;
}

/// The stored routes and Sandboxes of one deployment.
pub struct RetainedRoutes<'a, Host> {
    pub rows: &'a Collection<Document>,
    pub sandboxes: &'a Collection<Document>,
    pub deployment: &'a str,
    pub schema: SandboxRowSchema,
    pub quarantine_field: &'static str,
    pub host: &'a Host,
}

#[derive(Default)]
struct CutoverProof {
    routes: HashSet<String>,
    retired_revisions: HashMap<String, u64>,
}

impl CutoverProof {
    // formal: core — Cover a generation by its recorded route, and a retired Sandbox by the revision that was read. | std collections | Look up the route id and the revision of this Sandbox. Without any record no route id is built. Also decided by sandbox_storage::runtime_selection::rules::cutover_recorded. | sandbox_storage::runtime_selection::rules::cutover_covered
    fn covers(&self, deployment: &str, sandbox: &Sandbox) -> Result<bool, String> {
        // Without any record no route id is built, and the rule below finds nothing.
        let wanted = if cutover_recorded(self.routes.len(), self.retired_revisions.len()) {
            cutover_route_id(deployment, sandbox)?
        } else {
            None
        };
        Ok(cutover_covered(
            wanted.as_deref(),
            wanted
                .as_deref()
                .and_then(|id| self.routes.get(id))
                .map(String::as_str),
            self.retired_revisions.get(sandbox.id.as_str()).copied(),
            sandbox.revision,
        ))
    }
}

impl<Host: RouteHost> RetainedRoutes<'_, Host> {
    // formal: no decision — Address the migration receipt of this deployment.
    pub fn initialization_key(&self) -> Document {
        doc! {"_id": format!("provider-routing-initialized:{}", self.deployment)}
    }

    // formal: no decision — Report the failure to the host and return the given reason.
    pub fn startup_io(&self, error: &Error, reason: &'static str) -> &'static str {
        self.host.observe(error, false);
        reason
    }

    // formal: core — Accept only the exact migration receipt of this deployment. | sandbox_storage::runtime_selection::rules::migration_receipt
    pub async fn initialized(&self) -> Result<bool, String> {
        let marker = self
            .rows
            .find_one(self.initialization_key())
            .max_time(VERIFY_LIMIT)
            .await
            .map_err(|error| self.startup_io(&error, "cannot read provider routing migration"))?;
        let receipt = migration_receipt(
            marker.as_ref().map(|row| {
                (
                    row.get_i64("document_schema_version").ok(),
                    row.get_str("deployment").ok(),
                )
            }),
            self.deployment,
        );
        match receipt {
            MigrationReceipt::Recorded => Ok(true),
            MigrationReceipt::Invalid => {
                self.host.record(false);
                Err("invalid provider routing migration receipt".into())
            }
            MigrationReceipt::Absent => Ok(false),
        }
    }

    // formal: core — Choose the provider of a generation without a recorded route. | sandbox_storage::runtime_selection::rules::allocation_route
    pub async fn allocation_choice(
        &self,
        source: &Document,
        generation: u64,
        default: Backend,
        backfill_pending: bool,
    ) -> layer3_adapter::Result<Backend> {
        let current = read_sandbox(source, self.schema).map_err(|_| {
            AdapterError::Unavailable("retained runtime authority is unreadable".into())
        })?;
        match allocation_route(
            held_runtime(&current),
            current.lifecycle.runtime_generation_high_water,
            generation,
            backfill_pending,
        ) {
            AllocationRoute::Held(backend) => Ok(backend),
            AllocationRoute::Superseded => Err(AdapterError::Rejected(
                "runtime generation has been superseded".into(),
            )),
            AllocationRoute::AskMigration => {
                let initialized = self
                    .initialized()
                    .await
                    .map_err(AdapterError::Unavailable)?;
                Ok(unmigrated_backend(initialized, default))
            }
            AllocationRoute::Default => Ok(default),
        }
    }

    // formal: core — Visit every retained Sandbox once and reconcile each one that still needs a route. | MongoDB driver | Look for the proof of a route only where one is wanted, and rest only after a full batch. Where the first rule asks for no read, the function forwards that no and the last rule still decides from every part. Also decided by sandbox_storage::runtime_selection::rules::route_wanted, sandbox_storage::runtime_selection::rules::batch_pause. | sandbox_storage::runtime_selection::rules::route_missing
    pub async fn reconcile_rows(
        &self,
        allocate_new: bool,
        pause: Option<Duration>,
    ) -> Result<(), String> {
        let initialized = self.initialized().await?;
        let walk = retained_walk(allocate_new, initialized, pause.is_some());
        let mut renewed = Instant::now();
        let mut batches = self
            .sandboxes
            .find(doc! {})
            .sort(doc! {"_id": 1})
            .hint(Hint::Name("_id_".into()))
            .batch_size(walk.batch)
            .await
            .map_err(|error| self.startup_io(&error, "cannot read retained runtime routes"))?
            .try_chunks(walk.batch as usize);
        while let Some(batch) = batches
            .try_next()
            .await
            .map_err(|error| self.startup_io(&error.1, "cannot read retained runtime routes"))?
        {
            if fence_renewal_due(walk.cutover, renewed.elapsed().as_secs()) {
                cma_service_migrations::check_fence()
                    .await
                    .map_err(|error| {
                        self.startup_io(&error, "native cutover migration lease lost")
                    })?;
                renewed = Instant::now();
            }
            let full_batch = batch_is_full(batch.len(), walk.batch);
            let proof = if walk.cutover {
                self.cutover_proof(&batch).await?
            } else {
                CutoverProof::default()
            };
            for row in batch {
                let Some(sandbox) = retained_candidate(self, row).await? else {
                    continue;
                };
                let running = sandbox.runtime.is_some();
                let covered = if route_wanted(allocate_new, initialized, running) {
                    proof.covers(self.deployment, &sandbox)?
                } else {
                    false
                };
                if route_missing(allocate_new, initialized, running, covered) {
                    self.host
                        .reconcile_sandbox(sandbox.id.as_str(), allocate_new, initialized)
                        .await?;
                }
            }
            if let Some(duration) = batch_pause(full_batch, pause) {
                tokio::time::sleep(duration).await;
            }
        }
        let quarantined = self
            .sandboxes
            .count_documents(doc! { (self.quarantine_field): { "$exists": true } })
            .await
            .map_err(|error| self.startup_io(&error, "cannot count quarantined Sandboxes"))?;
        metrics::gauge!("cma_retained_sandbox_quarantined").set(quarantined as f64);
        Ok(())
    }

    /// Recheck the current Sandbox rows in bulk. A durable route covers its
    /// generation, and a Retired Sandbox without a runtime needs no route.
    // formal: core — Collect the recorded routes and the retired revisions of the readable current rows. | sandbox_storage::runtime_selection::rules::retained_route_target
    async fn cutover_proof(&self, batch: &[Document]) -> Result<CutoverProof, String> {
        let mut proof = CutoverProof::default();
        let ids = batch
            .iter()
            .filter_map(|row| row.get_str("_id").ok())
            .collect::<Vec<_>>();
        if ids.is_empty() {
            return Ok(proof);
        }
        let mut current = self
            .sandboxes
            .find(doc! {"_id":{"$in":ids}})
            .max_time(VERIFY_LIMIT)
            .await
            .map_err(|error| {
                self.startup_io(&error, "retained runtime authority is unavailable")
            })?;
        let mut keys = Vec::new();
        while let Some(row) = current
            .try_next()
            .await
            .map_err(|error| self.startup_io(&error, "retained runtime authority is unavailable"))?
        {
            // The reader refuses a quarantined row before it decodes anything.
            let Ok(sandbox) = read_sandbox(&row, self.schema) else {
                continue;
            };
            match cutover_route_id(self.deployment, &sandbox)? {
                Some(key) => keys.push(key),
                None => {
                    proof
                        .retired_revisions
                        .insert(sandbox.id.as_str().to_owned(), sandbox.revision);
                }
            }
        }
        if keys.is_empty() {
            return Ok(proof);
        }
        let mut routes = self
            .rows
            .find(doc! {"_id":{"$in":keys}})
            .projection(doc! {"_id":1,"backend":1})
            .max_time(VERIFY_LIMIT)
            .await
            .map_err(|error| self.startup_io(&error, "runtime routing store is unavailable"))?;
        while let Some(row) = routes
            .try_next()
            .await
            .map_err(|error| self.startup_io(&error, "runtime routing store is unavailable"))?
        {
            read_backend(&row).map_err(|error| error.to_string())?;
            let key = row
                .get_str("_id")
                .map_err(|_| "invalid recorded runtime route key")?;
            proof.routes.insert(key.to_owned());
        }
        Ok(proof)
    }
}

// formal: core — Name the route that the cutover needs for the current generation of a Sandbox. | sandbox_storage::runtime_selection::rules::retained_route_target
fn cutover_route_id(deployment: &str, sandbox: &Sandbox) -> Result<Option<String>, String> {
    route_target(sandbox, true, false)
        .map(|(generation, _)| {
            RouteKey::new(deployment, sandbox.id.as_str(), generation)
                .map(RouteKey::into_id)
                .map_err(|error| error.to_string())
        })
        .transpose()
}

// formal: core — Read the generation and provider of the runtime that a Sandbox holds. | sandbox_storage::runtime_route::rules::allocation_backend
fn held_runtime(sandbox: &Sandbox) -> Option<HeldRuntime> {
    sandbox.runtime.as_ref().map(|runtime| HeldRuntime {
        generation: runtime.provision_generation,
        backend: Backend::from_runtime_id(&runtime.runtime_id),
    })
}

// formal: core — Name the generation whose route must exist, and its provider when that is known. | sandbox_storage::runtime_selection::rules::retained_route_target
pub fn route_target(
    sandbox: &Sandbox,
    native: bool,
    initialized: bool,
) -> Option<(u64, Option<Backend>)> {
    retained_route_target(
        held_runtime(sandbox),
        sandbox.lifecycle.runtime_generation_high_water,
        native,
        initialized,
        sandbox.status,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::sandbox::SandboxStatus;

    const AT: &str = "2020-01-01T00:00:00Z";

    fn retained_sandbox() -> Sandbox {
        mongodb::bson::deserialize_from_document(doc! {
            "id":"sbx_fixture", "owner":"fixture-owner", "name":"retained fixture",
            "status":"active", "origin":{"type":"manual"},
            "profile":{"id":"sbp_fixture","revision":1_i64,"digest":"a".repeat(64),
                "content":{"cpu_millis":1000,"memory_mib":2048,"agent_provider":"codex",
                    "model_access":"chronoai_managed","max_workspaces":4,"max_agents_per_workspace":4}},
            "credential":{"key_generation":0_i64,"delivered":false,"sign_in":"not_required"},
            "work":{"ready_at":AT,"next_fence":1_i64,"attempts":0},
            "limits":{"max_workspaces":4,"max_agents_per_workspace":4},
            "lifecycle":{"next_authority":1_i64,"runtime_generation_high_water":7_i64},
            "runtime":{"runtime_id":"agent-sandbox:fixture:retained","runtime_version":"fixture-image",
                "provision_generation":7_i64,"bound_at":AT},
            "last_activity_at":AT,"created_at":AT,"updated_at":AT,"revision":1_i64,
        }).unwrap()
    }

    #[test]
    fn cutover_requires_the_repaired_sandbox_generation_route() {
        let mut sandbox = retained_sandbox();
        sandbox.validate().unwrap();
        let mut proof = CutoverProof {
            routes: HashSet::from([cutover_route_id("fixture", &sandbox).unwrap().unwrap()]),
            ..Default::default()
        };
        assert!(proof.covers("fixture", &sandbox).unwrap());

        sandbox.revision += 1;
        sandbox.lifecycle.runtime_generation_high_water = 8;
        sandbox.runtime.as_mut().unwrap().provision_generation = Some(8);
        sandbox.validate().unwrap();
        assert!(!proof.covers("fixture", &sandbox).unwrap());

        proof
            .routes
            .insert(cutover_route_id("fixture", &sandbox).unwrap().unwrap());
        assert!(proof.covers("fixture", &sandbox).unwrap());
    }

    #[test]
    fn cutover_skips_only_the_proved_retired_revision_without_a_runtime() {
        let active = retained_sandbox();
        let mut retired = active.clone();
        retired.status = SandboxStatus::Retired;
        retired.retired_at = Some(AT.into());
        retired.runtime = None;
        retired.validate().unwrap();
        let proof = CutoverProof {
            retired_revisions: HashMap::from([(retired.id.as_str().to_owned(), retired.revision)]),
            ..Default::default()
        };
        assert!(proof.covers("fixture", &retired).unwrap());
        assert!(!proof.covers("fixture", &active).unwrap());

        retired.revision += 1;
        assert!(!proof.covers("fixture", &retired).unwrap());
    }
}
