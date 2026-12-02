use super::*;

impl MongoRuntimeRouting {
    pub(in crate::store) async fn cutover_prepared(
        db: &Database,
        deployment: &str,
    ) -> Result<bool, String> {
        Self::for_database(db, deployment, Arc::default())
            .initialized()
            .await
    }

    pub(crate) async fn prepare_native_cutover(
        db: &Database,
        deployment: &str,
    ) -> Result<(), String> {
        let store = Self::for_database(db, deployment, Arc::default());
        if store.initialized().await? {
            return Ok(());
        }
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
            store.reconcile_retained_rows(true, None).await?;
        }
        store.record_initialization().await
    }

    #[cfg(test)]
    pub(crate) async fn prepare_predecessor_routes(
        db: &Database,
        deployment: &str,
    ) -> Result<(), String> {
        Self::for_database(db, deployment, Arc::default())
            .reconcile_retained_rows(false, None)
            .await
    }

    pub(super) async fn retained_candidate(
        &self,
        row: Document,
    ) -> Result<Option<layer2_core::sandbox::Sandbox>, String> {
        if super::super::sandbox_quarantine::contains(&row) {
            return Ok(None);
        }
        if let Ok(sandbox) = super::super::sandboxes::read_sandbox(&row) {
            return Ok(Some(sandbox));
        }
        let id = row
            .get("_id")
            .ok_or("retained Sandbox is missing its Mongo identity")?;
        let database = self
            .sandboxes
            .client()
            .database(&self.sandboxes.namespace().db);
        cma_service_migrations::effect(
            &database,
            doc! {"holdRetainedSandbox":{"collection":"sandboxes","id":id}},
            async {
                super::super::sandbox_quarantine::retained(&self.sandboxes, row)
                    .await
                    .map_err(mongodb::error::Error::custom)
            },
        )
        .await
        .map_err(|error| error.to_string())
    }

    pub(super) async fn record_initialization(&self) -> Result<(), String> {
        let filter = self.initialization_key();
        let update =
            doc! {"$setOnInsert":{"document_schema_version":1_i64,"deployment":&self.deployment}};
        cma_service_migrations::effect(
            &self.rows.client().database(&self.rows.namespace().db),
            doc! {"prepareRuntimeRouting":{"collection":COLLECTION,"filter":&filter,"update":&update}},
            async {
                let write = self.rows.update_one(filter, update).upsert(true).await;
                let ambiguous = match write {
                    Ok(result) if result.upserted_id.is_some() => return Ok(()),
                    Ok(_) => None,
                    Err(error) if Dependency::observe_bounded_startup_io(&error, true)
                        || is_duplicate_key(&error) => Some(error),
                    Err(error) => return Err(error),
                };
                Dependency::record_startup_io(true);
                let confirmed = tokio::time::timeout(Duration::from_millis(500), async {
                    while !self.initialized().await? {
                        tokio::time::sleep(Duration::from_millis(25)).await;
                    }
                    Ok::<(), String>(())
                }).await;
                match confirmed {
                    Ok(Ok(())) => {
                        Dependency::record_startup_io(false);
                        Ok(())
                    }
                    Ok(Err(reason)) => Err(mongodb::error::Error::custom(reason)),
                    Err(_) => Err(ambiguous.unwrap_or_else(|| {
                        mongodb::error::Error::custom("cannot record provider routing migration")
                    })),
                }
            },
        ).await.map_err(|error| {
            tracing::warn!(%error, "provider routing migration marker write failed");
            error.get_custom::<String>()
                .cloned()
                .unwrap_or_else(|| "cannot record provider routing migration".into())
        })
    }
}
