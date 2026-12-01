//! Durable provider choice per Sandbox generation, recorded before external dispatch.
use futures_util::TryStreamExt;
use layer3_adapter::{hosted::RuntimeRoutingStore, AdapterError};
use mongodb::{
    bson::{doc, Document},
    options::{ClientOptions, Hint, ReturnDocument},
    Client, Collection, Database,
};
use std::{sync::Arc, time::Duration};

use crate::warm_pools::DefaultPoolHolds;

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
        Self::open_with_default_pool_holds(db, deployment, allocate_new, Arc::default()).await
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
            // A missing receipt permits native allocation only on an empty install.
            // A retained deployment completes reconciliation while legacy allocation is enabled.
            if store
                .sandboxes
                .find_one(doc! {})
                .hint(Hint::Name("_id_".into()))
                .projection(doc! {"_id": 1})
                .max_time(VERIFY_LIMIT)
                .await
                .map_err(|_| "cannot verify first provider allocation")?
                .is_some()
            {
                return Err(LEGACY_CHOICE_REQUIRED.into());
            }
            store.record_initialization().await?;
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
            .map_err(|_| "cannot read provider routing migration")?;
        match marker {
            Some(row)
                if row.get_i64("document_schema_version").ok() == Some(1)
                    && row.get_str("deployment").ok() == Some(self.deployment.as_str()) =>
            {
                Ok(true)
            }
            Some(_) => Err("invalid provider routing migration receipt".into()),
            None => Ok(false),
        }
    }

    async fn record_initialization(&self) -> Result<(), String> {
        self.rows
            .update_one(
                self.initialization_key(),
                doc! {"$setOnInsert":{"document_schema_version":1_i64,"deployment":&self.deployment}},
            )
            .upsert(true)
            .await
            .map(|_| ())
            .map_err(|_| "cannot record provider routing migration".into())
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
                let mut options = ClientOptions::parse(&uri)
                    .await
                    .map_err(|_| "runtime routing database unavailable")?;
                options.server_selection_timeout = Some(VERIFY_LIMIT);
                options.connect_timeout = Some(VERIFY_LIMIT);
                super::transaction_barrier::bind(&mut options, &database);
                let client = Client::with_options(options)
                    .map_err(|_| "runtime routing database unavailable")?;
                let routing = Self::for_database(&client.database(&database), &deployment, Arc::default());
                while let Err(error) = routing.reconcile_retained(allocate_new, Some(RECONCILE_INTERVAL)).await {
                    tracing::warn!(%error, "retained runtime routing reconciliation will retry");
                    tokio::time::sleep(RECONCILE_RETRY).await;
                }
                Ok::<(), &str>(())
            };
            tokio::select! {
                biased;
                () = crate::shutdown::signalled(stop) => (),
                result = reconcile => {
                    if let Err(error) = result {
                        tracing::warn!(%error, "cannot start retained runtime routing reconciliation");
                    }
                }
            }
        }));
    }

    #[cfg(test)]
    pub(crate) async fn migrate_legacy_for_test(
        db: &Database,
        deployment: &str,
    ) -> Result<(), String> {
        let routing = Self::open(db, deployment, false).await?;
        routing.reconcile_retained(false, None).await
    }

    async fn reconcile_retained(
        &self,
        allocate_new: bool,
        pause: Option<Duration>,
    ) -> Result<(), String> {
        let mut rows = self
            .sandboxes
            .find(doc! {})
            .sort(doc! {"_id": 1})
            .hint(Hint::Name("_id_".into()))
            .batch_size(RECONCILE_BATCH)
            .await
            .map_err(|_| "cannot read retained runtime routes")?;
        let mut processed = 0;
        while let Some(row) = rows
            .try_next()
            .await
            .map_err(|_| "cannot read retained runtime routes")?
        {
            if let Some(sandbox) = super::sandbox_quarantine::retained(&self.sandboxes, row).await?
            {
                let generation = sandbox.lifecycle.runtime_generation_high_water.max(1);
                let route = match sandbox.runtime.as_ref() {
                    Some(runtime) => Some((
                        runtime.provision_generation.unwrap_or(generation),
                        Backend::from_runtime_id(&runtime.runtime_id),
                    )),
                    None if !allocate_new => Some((generation, Backend::Opensandbox)),
                    None => None,
                };
                if let Some((generation, backend)) = route {
                    let key = RouteKey::new(&self.deployment, sandbox.id.as_str(), generation)
                        .map_err(|error| error.to_string())?;
                    if self
                        .recorded(&key)
                        .await
                        .map_err(|error| error.to_string())?
                        .is_none()
                    {
                        self.persist(&key, backend)
                            .await
                            .map_err(|error| error.to_string())?;
                    }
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
            .map_err(|_| "cannot count quarantined Sandboxes")?;
        metrics::gauge!("cma_retained_sandbox_quarantined").set(quarantined as f64);
        self.record_initialization().await
    }

    async fn recorded(&self, key: &RouteKey<'_>) -> layer3_adapter::Result<Option<Backend>> {
        self.rows
            .find_one(key.filter())
            .await
            .map_err(|_| AdapterError::Unavailable("runtime routing store is unavailable".into()))?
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

    async fn retained_backend(
        &self,
        sandbox_id: &str,
        generation: u64,
    ) -> layer3_adapter::Result<Option<Backend>> {
        let Some(row) = self
            .sandboxes
            .find_one(doc! {"_id": sandbox_id})
            .await
            .map_err(|_| {
                AdapterError::Unavailable("retained runtime authority is unavailable".into())
            })?
        else {
            return Ok(None);
        };
        let sandbox = super::sandboxes::read_sandbox(&row).map_err(|_| {
            AdapterError::Unavailable("retained runtime authority is unreadable".into())
        })?;
        let latest_generation = sandbox.lifecycle.runtime_generation_high_water.max(1);
        if let Some(backend) = sandbox.runtime.as_ref().and_then(|runtime| {
            let bound = runtime.provision_generation.unwrap_or(latest_generation);
            (bound == generation).then(|| Backend::from_runtime_id(&runtime.runtime_id))
        }) {
            return Ok(Some(backend));
        }
        if self.legacy_backfill_pending
            && generation == latest_generation
            && !self
                .initialized()
                .await
                .map_err(AdapterError::Unavailable)?
        {
            // Reserve the legacy provider even if the reconciliation cursor
            // has yet to reach this Sandbox.
            return Ok(Some(Backend::Opensandbox));
        }
        Ok(None)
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
        if let Some(backend) = self.recorded(&key).await? {
            return Ok(backend.is_agent_sandbox());
        }
        let backend = self
            .retained_backend(sandbox, generation)
            .await?
            .unwrap_or_else(|| Backend::from_allocation_choice(default_new));
        self.persist(&key, backend).await
    }
}
