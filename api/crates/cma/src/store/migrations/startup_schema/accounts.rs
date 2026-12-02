use super::*;

impl Plan {
    async fn account_indexes_ready(&self, db: &Database) -> Result<bool> {
        cma_service_migrations::inspect(async {
            for collection in [
                crate::store::auth::ACTOR_LINKS,
                crate::store::request_limits::COLLECTION,
            ] {
                let indexes = self
                    .indexes
                    .get(collection)
                    .ok_or("missing account index definition")?;
                cma_service_migrations::indexes(db, collection, indexes.clone())
                    .await
                    .map_err(startup_io)?;
            }
            Ok(())
        })
        .await
    }
}

pub(crate) async fn verify_accounts(db: &Database) -> Result<()> {
    if !Plan::load(db).await?.account_indexes_ready(db).await? {
        return Err("Agent Manager startup account indexes are incomplete");
    }
    Ok(())
}
