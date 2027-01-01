//! Durable provider choice per Sandbox generation, recorded before external dispatch.
use layer3_adapter::{hosted::RuntimeRoutingStore, AdapterError};
use mongodb::{
    bson::{doc, Bson, Document},
    error::Error,
    options::{ClientOptions, ReturnDocument},
    Client, Collection, Database,
};
use std::{sync::Arc, time::Duration};

use crate::startup::Dependency;

use super::{
    sandbox_mongo::{
        commit_transaction, is_duplicate_key, is_transient, start_transaction, CommitOutcome,
        TRANSACTION_ATTEMPTS,
    },
    transaction_terminal::GuardedTerminal as _,
};

use cma_core_store::sandbox_storage::{
    runtime_cutover::{self, record_initialization},
    runtime_route::{self as route, Backend, RouteKey},
    runtime_selection::{
        route_target,
        rules::{routing_start, RoutingStart},
        RetainedRoutes, RouteHost, COLLECTION, VERIFY_LIMIT,
    },
};

const RECONCILE_INTERVAL: Duration = Duration::from_millis(100);
const RECONCILE_RETRY: Duration = Duration::from_secs(5);
const LEGACY_CHOICE_REQUIRED: &str =
    "a retained Sandbox has no durable provider choice; first deploy this version with opensandbox allocation before switching providers";
pub(crate) struct MongoRuntimeRouting {
    rows: Collection<Document>,
    sandboxes: Collection<Document>,
    deployment: String,
    legacy_backfill_pending: bool,
}
impl MongoRuntimeRouting {
    #[cfg(test)]
    pub(crate) const CUTOVER_BATCH: u32 =
        cma_core_store::sandbox_storage::runtime_selection::rules::CUTOVER_BATCH;

    fn routes(&self) -> RetainedRoutes<'_, Self> {
        RetainedRoutes {
            rows: &self.rows,
            sandboxes: &self.sandboxes,
            deployment: &self.deployment,
            schema: super::sandboxes::SCHEMA,
            quarantine_field: super::sandbox_quarantine::FIELD,
            host: self,
        }
    }

    pub(in crate::store) async fn cutover_prepared(
        db: &Database,
        deployment: &str,
    ) -> Result<bool, String> {
        Self::for_database(db, deployment)
            .routes()
            .initialized()
            .await
    }

    pub(crate) async fn prepare_native_cutover(
        db: &Database,
        deployment: &str,
    ) -> Result<(), String> {
        let store = Self::for_database(db, deployment);
        runtime_cutover::prepare_native_cutover(&store.routes()).await
    }

    #[cfg(test)]
    pub(crate) async fn prepare_predecessor_routes(
        db: &Database,
        deployment: &str,
    ) -> Result<(), String> {
        Self::for_database(db, deployment)
            .routes()
            .reconcile_rows(false, None)
            .await
    }

    #[cfg(test)]
    pub(crate) async fn open(
        db: &Database,
        deployment: &str,
        allocate_new: bool,
    ) -> Result<Arc<Self>, String> {
        Self::prepare_schema(db)
            .await
            .map_err(|error| error.to_string())?;
        if allocate_new {
            Self::prepare_native_cutover(db, deployment).await?;
        }
        let store = Self::open_prepared(db, deployment, allocate_new).await?;
        store.reconcile_retained(allocate_new, None).await?;
        Ok(store)
    }

    pub(crate) async fn open_prepared(
        db: &Database,
        deployment: &str,
        allocate_new: bool,
    ) -> Result<Arc<Self>, String> {
        let mut store = Self::for_database(db, deployment);
        let initialized = store.routes().initialized().await?;
        let start = routing_start(allocate_new, initialized);
        if start == RoutingStart::Refuse {
            return Err(LEGACY_CHOICE_REQUIRED.into());
        }
        store.legacy_backfill_pending = start == RoutingStart::Backfill;
        Ok(Arc::new(store))
    }

    pub(super) async fn prepare_schema(db: &Database) -> Result<(), layer2_core::StoreError> {
        super::schema::ensure_collections(db, &[COLLECTION]).await
    }

    fn for_database(db: &Database, deployment: &str) -> Self {
        Self {
            rows: super::durability::majority_collection(db, COLLECTION),
            sandboxes: super::durability::majority_collection(db, "sandboxes"),
            deployment: deployment.into(),
            legacy_backfill_pending: false,
        }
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
                        let routing = Self::for_database(&client.database(&database), &deployment);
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

    async fn reconcile_retained(
        &self,
        allocate_new: bool,
        pause: Option<Duration>,
    ) -> Result<(), String> {
        let routes = self.routes();
        routes.reconcile_rows(allocate_new, pause).await?;
        record_initialization(&routes).await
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
                .find_one_and_update(key.filter(), update.clone())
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
        let migration = cma_service_migrations::applying();
        let database = self.rows.client().database(&self.rows.namespace().db);
        cma_service_migrations::effect(
            &database,
            doc! {"writeRetainedRuntimeRoute":{
                "collection":COLLECTION, "deployment":&self.deployment, "route":key.filter(),
                "update":update,
            }},
            async {
                match commit_transaction(&mut session).await {
                    CommitOutcome::Committed => Ok(Some(backend)),
                    CommitOutcome::Retry(_) => Ok(None),
                    // A competing writer's route does not prove this migration's
                    // Sandbox progress guard committed.
                    CommitOutcome::Unknown(error) if migration => Err(Error::custom(format!(
                        "retained runtime route commit remains unconfirmed: {error}"
                    ))),
                    CommitOutcome::Unknown(_) => self
                        .recorded(key)
                        .await
                        .map(|recorded| recorded.map(Backend::is_agent_sandbox))
                        .map_err(|error| Error::custom(error.to_string())),
                    CommitOutcome::Failed(error) => Err(error),
                }
            },
        )
        .await
        .map_err(route_io)
    }
}

#[async_trait::async_trait]
impl RouteHost for MongoRuntimeRouting {
    fn observe(&self, error: &Error, ambiguous_write: bool) -> bool {
        Dependency::observe_bounded_startup_io(error, ambiguous_write)
    }

    fn record(&self, retryable: bool) {
        Dependency::record_startup_io(retryable);
    }

    async fn quarantine(
        &self,
        row: Document,
    ) -> Result<Option<layer2_core::sandbox::Sandbox>, String> {
        super::sandbox_quarantine::retained(&self.sandboxes, row).await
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
            let Some((generation, backend)) = route_target(&sandbox, native, initialized) else {
                return Ok(());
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
            let persisted = self
                .persist_fenced(&key, backend, &source)
                .await
                .map_err(|error| error.to_string())?;
            if persisted.is_some() {
                return Ok(());
            }
        }
        Dependency::record_startup_io(true);
        Err("retained runtime authority kept changing".into())
    }
}

#[async_trait::async_trait]
impl RuntimeRoutingStore for MongoRuntimeRouting {
    async fn preview(
        &self,
        sandbox: &str,
        generation: u64,
        default_new: bool,
    ) -> layer3_adapter::Result<Option<bool>> {
        let key = RouteKey::new(&self.deployment, sandbox, generation)?;
        if let Some(backend) = self.recorded(&key).await? {
            return Ok(Some(backend.is_agent_sandbox()));
        }
        let Some(source) = self.read_source(sandbox).await? else {
            return Ok(None);
        };
        let default = Backend::from_allocation_choice(default_new);
        Ok(Some(
            self.routes()
                .allocation_choice(&source, generation, default, self.legacy_backfill_pending)
                .await?
                .is_agent_sandbox(),
        ))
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
            let backend = self
                .routes()
                .allocation_choice(&source, generation, default, self.legacy_backfill_pending)
                .await?;
            if let Some(selected) = self.persist_fenced(&key, backend, &source).await? {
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
