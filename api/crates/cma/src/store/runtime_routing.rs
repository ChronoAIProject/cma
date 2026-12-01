//! Durable provider choice per Sandbox generation, recorded before external dispatch.
use futures_util::TryStreamExt;
use layer3_adapter::{hosted::RuntimeRoutingStore, AdapterError};
use mongodb::{
    bson::{doc, Bson, Document},
    error::Error,
    options::{ClientOptions, Hint, ReturnDocument},
    Client, Collection, Database,
};
use std::{sync::Arc, time::Duration};

use crate::{startup::Dependency, warm_pools::DefaultPoolHolds};

use super::{
    sandbox_mongo::{
        commit_transaction, is_duplicate_key, is_transient, start_transaction, CommitOutcome,
        TRANSACTION_ATTEMPTS,
    },
    transaction_terminal::GuardedTerminal as _,
};

mod route;

use route::{Backend, RouteKey};

const COLLECTION: &str = "runtime_backend_routes";
const RECONCILE_BATCH: u32 = 16;
const RECONCILE_INTERVAL: Duration = Duration::from_millis(100);
const RECONCILE_RETRY: Duration = Duration::from_secs(5);
const VERIFY_LIMIT: Duration = Duration::from_secs(2);
const LEGACY_CHOICE_REQUIRED: &str =
    "a retained Sandbox has no durable provider choice; first deploy this version with opensandbox allocation before switching providers";
pub(crate) struct MongoRuntimeRouting {
    rows: Collection<Document>,
    sandboxes: Collection<Document>,
    deployment: String,
    legacy_backfill_pending: bool,
    default_pool_holds: Arc<DefaultPoolHolds>,
}
impl MongoRuntimeRouting {
    #[cfg(test)]
    pub(crate) async fn open(
        db: &Database,
        deployment: &str,
        allocate_new: bool,
    ) -> Result<Arc<Self>, String> {
        let store =
            Self::open_with_default_pool_holds(db, deployment, allocate_new, Arc::default())
                .await?;
        store.reconcile_retained(allocate_new, None).await?;
        Ok(store)
    }

    pub(crate) async fn open_with_default_pool_holds(
        db: &Database,
        deployment: &str,
        allocate_new: bool,
        default_pool_holds: Arc<DefaultPoolHolds>,
    ) -> Result<Arc<Self>, String> {
        super::schema::initialize_collections(db, &[COLLECTION])
            .await
            .map_err(|e| e.to_string())?;
        let mut store = Self::for_database(db, deployment, default_pool_holds);
        let initialized = store.initialized().await?;
        if allocate_new && !initialized {
            // Resolve an interrupted first cutover before enabling native allocation.
            if store
                .sandboxes
                .find_one(doc! {})
                .hint(Hint::Name("_id_".into()))
                .projection(doc! {"_id": 1})
                .max_time(VERIFY_LIMIT)
                .await
                .map_err(|error| startup_io(&error, "cannot verify first provider allocation"))?
                .is_some()
            {
                store.reconcile_retained(true, None).await?;
            } else {
                store.record_initialization().await?;
            }
        }
        store.legacy_backfill_pending = !allocate_new && !initialized;
        Ok(Arc::new(store))
    }

    fn for_database(
        db: &Database,
        deployment: &str,
        default_pool_holds: Arc<DefaultPoolHolds>,
    ) -> Self {
        Self {
            rows: super::durability::majority_collection(db, COLLECTION),
            sandboxes: super::durability::majority_collection(db, "sandboxes"),
            deployment: deployment.into(),
            legacy_backfill_pending: false,
            default_pool_holds,
        }
    }

    fn initialization_key(&self) -> Document {
        doc! {"_id": format!("provider-routing-initialized:{}", self.deployment)}
    }

    async fn initialized(&self) -> Result<bool, String> {
        let marker = self
            .rows
            .find_one(self.initialization_key())
            .max_time(VERIFY_LIMIT)
            .await
            .map_err(|error| startup_io(&error, "cannot read provider routing migration"))?;
        match marker {
            Some(row)
                if row.get_i64("document_schema_version").ok() == Some(1)
                    && row.get_str("deployment").ok() == Some(self.deployment.as_str()) =>
            {
                Ok(true)
            }
            Some(_) => {
                Dependency::record_startup_io(false);
                Err("invalid provider routing migration receipt".into())
            }
            None => Ok(false),
        }
    }

    async fn record_initialization(&self) -> Result<(), String> {
        let write = self.rows
            .update_one(
                self.initialization_key(),
                doc! {"$setOnInsert":{"document_schema_version":1_i64,"deployment":&self.deployment}},
            )
            .upsert(true)
            .await;
        if let Err(error) = write {
            let ambiguous = Dependency::observe_bounded_startup_io(&error, true);
            if !ambiguous && !is_duplicate_key(&error) {
                return Err("cannot record provider routing migration".into());
            }
            Dependency::record_startup_io(true);
            tokio::time::timeout(Duration::from_millis(500), async {
                while !self.initialized().await? {
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
                Ok::<(), String>(())
            })
            .await
            .map_err(|_| "cannot record provider routing migration")??;
            Dependency::record_startup_io(false);
        }
        Ok(())
    }

    pub(crate) fn start_reconciliation(
        config: &crate::config::Config,
        shutdown: &mut crate::shutdown::ShutdownCoordinator,
    ) {
        let uri = config.mongodb_uri.clone();
        let database = config.mongodb_database.clone();
        let deployment = config.deployment_id.clone();
        let allocate_new = config.runtime.allocate_agent_sandbox;
        let stop = shutdown.subscribe();
        shutdown.push("runtime_routing_reconciliation", tokio::spawn(async move {
            let reconcile = async {
                loop {
                    let attempt = async {
                        let mut options = ClientOptions::parse(&uri).await
                            .map_err(|_| "runtime routing database unavailable")?;
                        options.server_selection_timeout = Some(VERIFY_LIMIT);
                        options.connect_timeout = Some(VERIFY_LIMIT);
                        super::transaction_barrier::bind(&mut options, &database);
                        let client = Client::with_options(options)
                            .map_err(|_| "runtime routing database unavailable")?;
                        let routing = Self::for_database(&client.database(&database), &deployment, Arc::default());
                        routing.reconcile_retained(allocate_new, Some(RECONCILE_INTERVAL)).await
                    };
                    match attempt.await {
                        Ok(()) => break,
                        Err(error) => {
                            tracing::warn!(%error, "retained runtime routing reconciliation will retry");
                            tokio::time::sleep(RECONCILE_RETRY).await;
                        }
                    }
                }
            };
            tokio::select! {
                biased;
                () = crate::shutdown::signalled(stop) => (),
                () = reconcile => (),
            }
        }));
    }

    #[cfg(test)]
    pub(crate) async fn migrate_legacy_for_test(
        db: &Database,
        deployment: &str,
    ) -> Result<(), String> {
        Self::open(db, deployment, false).await.map(|_| ())
    }

    async fn reconcile_retained(
        &self,
        allocate_new: bool,
        pause: Option<Duration>,
    ) -> Result<(), String> {
        let initialized = self.initialized().await?;
        let mut rows = self
            .sandboxes
            .find(doc! {})
            .sort(doc! {"_id": 1})
            .hint(Hint::Name("_id_".into()))
            .batch_size(RECONCILE_BATCH)
            .await
            .map_err(|error| startup_io(&error, "cannot read retained runtime routes"))?;
        let mut processed = 0;
        while let Some(row) = rows
            .try_next()
            .await
            .map_err(|error| startup_io(&error, "cannot read retained runtime routes"))?
        {
            if let Some(sandbox) = super::sandbox_quarantine::retained(&self.sandboxes, row).await?
            {
                if !allocate_new || !initialized || sandbox.runtime.is_some() {
                    self.reconcile_sandbox(sandbox.id.as_str(), allocate_new, initialized)
                        .await?;
                }
            }
            processed += 1;
            if processed == RECONCILE_BATCH {
                if let Some(duration) = pause {
                    tokio::time::sleep(duration).await;
                }
                processed = 0;
            }
        }
        let quarantined = self
            .sandboxes
            .count_documents(doc! { (super::sandbox_quarantine::FIELD): { "$exists": true } })
            .await
            .map_err(|error| startup_io(&error, "cannot count quarantined Sandboxes"))?;
        metrics::gauge!("cma_retained_sandbox_quarantined").set(quarantined as f64);
        self.record_initialization().await
    }

    async fn recorded(&self, key: &RouteKey<'_>) -> layer3_adapter::Result<Option<Backend>> {
        self.rows
            .find_one(key.filter())
            .max_time(VERIFY_LIMIT)
            .await
            .map_err(|error| {
                AdapterError::Unavailable(
                    startup_io(&error, "runtime routing store is unavailable").into(),
                )
            })?
            .as_ref()
            .map(route::read_backend)
            .transpose()
    }

    async fn persist(&self, key: &RouteKey<'_>, backend: Backend) -> layer3_adapter::Result<bool> {
        let query = key.filter();
        let update = doc! {"$setOnInsert": key.insert_fields(backend)?};
        match self
            .rows
            .find_one_and_update(query, update)
            .upsert(true)
            .return_document(ReturnDocument::After)
            .await
        {
            Ok(Some(row)) => route::read_backend(&row).map(Backend::is_agent_sandbox),
            _ => self
                .recorded(key)
                .await?
                .map(Backend::is_agent_sandbox)
                .ok_or_else(|| {
                    AdapterError::Unavailable("runtime provider choice is not durable".into())
                }),
        }
    }

    async fn read_source(&self, id: &str) -> layer3_adapter::Result<Option<Document>> {
        self.sandboxes
            .find_one(doc! {"_id": id})
            .max_time(VERIFY_LIMIT)
            .await
            .map_err(|error| {
                AdapterError::Unavailable(
                    startup_io(&error, "retained runtime authority is unavailable").into(),
                )
            })
    }

    async fn reconcile_sandbox(
        &self,
        id: &str,
        native: bool,
        initialized: bool,
    ) -> Result<(), String> {
        for _ in 0..TRANSACTION_ATTEMPTS {
            let Some(source) = self
                .read_source(id)
                .await
                .map_err(|error| error.to_string())?
            else {
                return Ok(());
            };
            if super::sandbox_quarantine::contains(&source) {
                return Ok(());
            }
            let sandbox =
                super::sandboxes::read_sandbox(&source).map_err(|error| error.to_string())?;
            let high_water = sandbox.lifecycle.runtime_generation_high_water.max(1);
            let (generation, backend) = match &sandbox.runtime {
                Some(runtime) => (
                    runtime.provision_generation.unwrap_or(high_water),
                    Some(Backend::from_runtime_id(&runtime.runtime_id)),
                ),
                None if !native => (high_water, Some(Backend::Opensandbox)),
                None if initialized
                    || sandbox.status == layer2_core::sandbox::SandboxStatus::Retired =>
                {
                    return Ok(())
                }
                None => (high_water, None),
            };
            let key = RouteKey::new(&self.deployment, id, generation)
                .map_err(|error| error.to_string())?;
            if self
                .recorded(&key)
                .await
                .map_err(|error| error.to_string())?
                .is_some()
            {
                return Ok(());
            }
            let backend = backend.ok_or_else(|| {
                Dependency::record_startup_io(false);
                LEGACY_CHOICE_REQUIRED
            })?;
            if self
                .persist_fenced(&key, backend, &source)
                .await
                .map_err(|error| error.to_string())?
                .is_some()
            {
                return Ok(());
            }
        }
        Dependency::record_startup_io(true);
        Err("retained runtime authority kept changing".into())
    }

    async fn persist_fenced(
        &self,
        key: &RouteKey<'_>,
        backend: Backend,
        source: &Document,
    ) -> layer3_adapter::Result<Option<bool>> {
        let record = source
            .get_document("record")
            .map_err(|_| route_unavailable())?;
        let high_water = record
            .get_document("lifecycle")
            .ok()
            .and_then(|lifecycle| lifecycle.get("runtime_generation_high_water"));
        let fence = super::sandbox_quarantine::exclude(doc! {
            "_id": source.get("_id").ok_or_else(route_unavailable)?,
            "revision": source.get("revision").ok_or_else(route_unavailable)?,
            "record.runtime": record.get("runtime").unwrap_or(&Bson::Null),
            "record.lifecycle.runtime_generation_high_water": high_water.unwrap_or(&Bson::Null),
        });
        let update = doc! {"$setOnInsert": key.insert_fields(backend)?};
        let mut session = self.rows.client().start_session().await.map_err(route_io)?;
        start_transaction(&mut session).await.map_err(route_io)?;
        let result = async {
            let guard = self
                .sandboxes
                .update_one(
                    fence,
                    doc! {"$inc": {"runtime_routing_progress_guard": 1_i64}},
                )
                .session(&mut session)
                .await?;
            if guard.matched_count != 1 {
                return Ok::<_, Error>(None);
            }
            self.rows
                .find_one_and_update(key.filter(), update)
                .upsert(true)
                .return_document(ReturnDocument::After)
                .session(&mut session)
                .await
        }
        .await;
        let row = match result {
            Ok(Some(row)) => row,
            result => {
                let _ = session.abort_guarded().await;
                return match result {
                    Ok(None) => Ok(None),
                    Err(error) if is_transient(&error) || is_duplicate_key(&error) => Ok(None),
                    Err(error) => Err(route_io(error)),
                    Ok(Some(_)) => unreachable!(),
                };
            }
        };
        let backend = match route::read_backend(&row) {
            Ok(backend) => backend.is_agent_sandbox(),
            Err(error) => {
                let _ = session.abort_guarded().await;
                return Err(error);
            }
        };
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => Ok(Some(backend)),
            CommitOutcome::Retry(_) => Ok(None),
            CommitOutcome::Unknown(_) => {
                Ok(self.recorded(key).await?.map(Backend::is_agent_sandbox))
            }
            CommitOutcome::Failed(error) => Err(route_io(error)),
        }
    }
}
#[async_trait::async_trait]
impl RuntimeRoutingStore for MongoRuntimeRouting {
    fn require_allocation_image(&self, image: &str) -> layer3_adapter::Result<()> {
        if self.default_pool_holds.image(image) {
            return Err(AdapterError::Unavailable(
                "runtime allocation is held because the configured image conflicts with durable pool authority".into(),
            ));
        }
        Ok(())
    }

    async fn select(
        &self,
        sandbox: &str,
        generation: u64,
        default_new: bool,
    ) -> layer3_adapter::Result<bool> {
        let key = RouteKey::new(&self.deployment, sandbox, generation)?;
        let default = Backend::from_allocation_choice(default_new);
        for _ in 0..TRANSACTION_ATTEMPTS {
            if let Some(backend) = self.recorded(&key).await? {
                return Ok(backend.is_agent_sandbox());
            }
            let Some(source) = self.read_source(sandbox).await? else {
                return self.persist(&key, default).await;
            };
            let current = super::sandboxes::read_sandbox(&source).map_err(|_| {
                AdapterError::Unavailable("retained runtime authority is unreadable".into())
            })?;
            let high_water = current.lifecycle.runtime_generation_high_water.max(1);
            let mut backend = current.runtime.as_ref().and_then(|runtime| {
                (runtime.provision_generation.unwrap_or(high_water) == generation)
                    .then(|| Backend::from_runtime_id(&runtime.runtime_id))
            });
            if backend.is_none() && generation < high_water {
                return Err(AdapterError::Rejected(
                    "runtime generation has been superseded".into(),
                ));
            }
            if backend.is_none()
                && self.legacy_backfill_pending
                && generation == high_water
                && !self
                    .initialized()
                    .await
                    .map_err(AdapterError::Unavailable)?
            {
                backend = Some(Backend::Opensandbox);
            }
            if let Some(selected) = self
                .persist_fenced(&key, backend.unwrap_or(default), &source)
                .await?
            {
                return Ok(selected);
            }
        }
        Err(route_unavailable())
    }
}

fn startup_io(error: &Error, reason: &'static str) -> &'static str {
    Dependency::observe_bounded_startup_io(error, false);
    reason
}

fn route_unavailable() -> AdapterError {
    AdapterError::Unavailable("runtime provider choice is not durable".into())
}

fn route_io(error: Error) -> AdapterError {
    startup_io(&error, "runtime provider choice is not durable");
    route_unavailable()
}
