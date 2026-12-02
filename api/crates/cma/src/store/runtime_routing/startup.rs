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
            store.reconcile_retained(true, None).await
        } else {
            store.record_initialization().await
        }
    }
}
