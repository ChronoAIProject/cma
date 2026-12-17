use super::{coverage::CoverageHealth, *};
use mongodb::{options::IndexOptions, IndexModel};

impl CreationOutcomes {
    #[cfg(test)]
    pub(crate) async fn open(
        database: Database,
        config: CreationOutcomesConfig,
    ) -> Result<Self, StoreError> {
        Self::prepare_schema(&database).await?;
        Self::open_with_containment(database, config, false).await
    }

    pub(in crate::store) async fn prepare_schema(database: &Database) -> Result<(), StoreError> {
        schema::ensure_collections(database, &[COLLECTION]).await?;
        let records = majority_collection::<Document>(database, COLLECTION);
        crate::store::schema::startup_indexes(
            &records,
            [IndexModel::builder()
                .keys(doc! { "owner": 1, "_id": 1 })
                .options(
                    IndexOptions::builder()
                        .name("creation_proof_owner".to_owned())
                        .build(),
                )
                .build()],
        )
        .await
        .map_err(driver)?;
        crate::store::schema::startup_indexes(
            &records,
            [IndexModel::builder()
                .keys(doc! {"epoch":1,"state.kind":1,"lease_until":1})
                .options(
                    IndexOptions::builder()
                        .name("creation_proof_pending_lease".to_owned())
                        .build(),
                )
                .build()],
        )
        .await
        .map_err(driver)?;
        Ok(())
    }

    fn handles(
        database: Database,
        config: CreationOutcomesConfig,
        contain_documents: bool,
    ) -> Self {
        let records = majority_collection(&database, COLLECTION);
        Self {
            database,
            config,
            records,
            coverage_held: false,
            pending_coverage_hold: false,
            contain_documents,
        }
    }

    pub(in crate::store) async fn prepare_coverage(
        db: &Database,
        config: CreationOutcomesConfig,
        contain_documents: bool,
    ) -> Result<(), StoreError> {
        let store = Self::handles(db.clone(), config, contain_documents);
        store.initialize_coverage(contain_documents).await?;
        Ok(())
    }

    pub(in crate::store) async fn coverage_prepared(
        db: &Database,
        config: CreationOutcomesConfig,
        contain_documents: bool,
    ) -> Result<bool, StoreError> {
        let store = Self::handles(db.clone(), config, contain_documents);
        Ok(matches!(
            store.read_coverage_health(contain_documents).await?,
            CoverageHealth::Healthy | CoverageHealth::Held
        ))
    }

    pub(in crate::store) async fn open_existing(
        database: Database,
        config: CreationOutcomesConfig,
        contain_documents: bool,
    ) -> Result<Self, StoreError> {
        let mut store = Self::handles(database, config, contain_documents);
        match store.read_coverage_health(contain_documents).await? {
            CoverageHealth::Missing => {
                return Err(StoreError::Unavailable(
                    "creation coverage activation is missing".into(),
                ));
            }
            CoverageHealth::Healthy => (),
            CoverageHealth::Held => store.coverage_held = true,
            CoverageHealth::Invalid => {
                store.coverage_held = true;
                store.pending_coverage_hold = true;
            }
        }
        Ok(store)
    }

    #[cfg(test)]
    pub(crate) async fn open_with_containment(
        database: Database,
        config: CreationOutcomesConfig,
        contain_documents: bool,
    ) -> Result<Self, StoreError> {
        let mut store = Self::handles(database, config, contain_documents);
        store.coverage_held = !store.initialize_coverage(contain_documents).await?;
        tracing::info!(
            terminal_settlement_enabled = store.config.terminal_settlement,
            coverage_held = store.coverage_held,
            "Sandbox creation outcome store initialized"
        );
        Ok(store)
    }
}
