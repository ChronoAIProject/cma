use super::*;

impl Plan {
    async fn account_indexes_ready(&self, db: &Database) -> Result<bool> {
        let required = crate::store::auth::AUTH_COLLECTIONS.iter().copied().chain([
            crate::store::request_limits::COLLECTION,
            crate::store::directory::USERS,
        ]);
        let present: BTreeSet<_> = db
            .list_collection_names()
            .filter(doc! {"type":"collection"})
            .await
            .map_err(startup_io)?
            .into_iter()
            .collect();
        if !required
            .clone()
            .all(|collection| present.contains(collection))
        {
            return Ok(false);
        }
        cma_service_migrations::inspect(async {
            for collection in required {
                let Some(indexes) = self.indexes.get(collection) else {
                    continue;
                };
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
