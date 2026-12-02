use super::*;
use futures_util::{future::BoxFuture, stream, StreamExt, TryStreamExt};

impl Plan {
    pub(super) fn role(&self, extra: &Self, db: &str, apply: bool) -> Document {
        let mut grants = vec![
            doc! {"resource":{"db":db,"collection":""},"actions":["listCollections"]},
            doc! {"resource":{"db":db,"collection":atomic_lifecycle::LEDGER},
            "actions":if apply {vec!["find","insert","update","createCollection"]} else {vec!["find"]}},
        ];
        for collection in self.collections.union(&extra.collections) {
            let mut actions = vec!["listIndexes"];
            if apply {
                actions.push("createCollection");
                if self.indexes.contains_key(collection) || extra.indexes.contains_key(collection) {
                    actions.push("createIndex");
                }
            }
            if collection == SETTINGS
                || collection == crate::store::usage_reports::CONTROL
                || PROFILE_SEEDS.iter().any(|(name, _)| *name == collection)
            {
                actions.push("find");
                if apply {
                    actions.extend(["insert", "update"]);
                }
            }
            deployment::migration_actions(collection, &mut actions, apply);
            grants.push(doc! {"resource":{"db":db,"collection":collection},"actions":actions});
        }
        doc! {"createRole":"cma_am_startup_schema_migrator","privileges":grants,"roles":[]}
    }

    pub(super) async fn catalog_present(
        &self,
        db: &Database,
        required: impl Fn(&str) -> bool,
    ) -> Result<bool> {
        let existing: BTreeSet<_> = db
            .list_collection_names()
            .filter(doc! {"type":"collection"})
            .await
            .map_err(startup_io)?
            .into_iter()
            .collect();
        if !self
            .collections
            .iter()
            .filter(|name| required(name))
            .all(|name| existing.contains(name))
        {
            return Ok(false);
        }
        let checks: Vec<BoxFuture<'static, Result<()>>> = self
            .indexes
            .iter()
            .filter(|(collection, _)| required(collection))
            .map(|(collection, models)| {
                let database = db.clone();
                let collection = collection.clone();
                let models = models.clone();
                let check: BoxFuture<'static, Result<()>> = Box::pin(async move {
                    cma_service_migrations::indexes(&database, &collection, models)
                        .await
                        .map_err(startup_io)
                });
                check
            })
            .collect();
        cma_service_migrations::inspect(async {
            stream::iter(checks)
                .buffer_unordered(12)
                .try_collect::<Vec<_>>()
                .await?;
            Ok(())
        })
        .await
    }

    pub(super) async fn apply_catalog(
        &self,
        db: &Database,
        required: impl Fn(&str) -> bool,
    ) -> Result<()> {
        let existing: BTreeSet<_> = db
            .list_collection_names()
            .filter(doc! {"type":"collection"})
            .await
            .map_err(startup_io)?
            .into_iter()
            .collect();
        for collection in self
            .collections
            .difference(&existing)
            .filter(|name| required(name))
        {
            cma_service_migrations::command(db, doc! {"create": collection})
                .await
                .map_err(startup_io)?;
        }
        for (collection, indexes) in self.indexes.iter().filter(|(name, _)| required(name)) {
            cma_service_migrations::indexes(db, collection, indexes.clone())
                .await
                .map_err(startup_io)?;
        }
        Ok(())
    }
}
