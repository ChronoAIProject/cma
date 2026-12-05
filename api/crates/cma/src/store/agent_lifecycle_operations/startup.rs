use super::*;

impl MongoAgentLifecycleStore {
    pub(in crate::store) async fn prepare_schema(
        database: &mongodb::Database,
    ) -> Result<(), StoreError> {
        schema::ensure_collections(database, &[COLLECTION]).await?;
        let operations: Collection<LifecycleRecord> = majority_collection(database, COLLECTION);
        admission::ensure_scope_index(&operations).await?;
        crate::store::schema::startup_indexes(
            &operations,
            [IndexModel::builder()
                .keys(doc! { "owner": 1, "key": 1 })
                .options(
                    IndexOptions::builder()
                        .name(OWNER_KEY_INDEX.to_owned())
                        .unique(true)
                        .build(),
                )
                .build()],
        )
        .await
        .map_err(|error| StoreError::Unavailable(format!("lifecycle operation index: {error}")))?;
        crate::store::schema::startup_indexes(
            &operations,
            [IndexModel::builder()
                .keys(doc! { "status": 1, "lease_expires_at": 1, "created_at": 1 })
                .build()],
        )
        .await
        .map_err(driver)?;
        crate::store::schema::startup_indexes(
            &operations,
            [IndexModel::builder()
                .keys(doc! { "status": 1, "retry_at": 1, "created_at": 1 })
                .build()],
        )
        .await
        .map_err(driver)?;
        crate::store::schema::startup_indexes(
            &operations,
            [IndexModel::builder()
                .keys(doc! {"status":1,"creation_fence.epoch":1,"_id":1})
                .options(
                    IndexOptions::builder()
                        .name("creation_terminal_recovery".to_owned())
                        .build(),
                )
                .build()],
        )
        .await
        .map_err(driver)?;
        crate::store::schema::startup_indexes(
            &operations,
            [IndexModel::builder()
                .keys(doc! { "op_lease.holder": 1, "status": 1, "shard_id": 1, "created_at": 1 })
                .options(
                    IndexOptions::builder()
                        .name("agent_lifecycle_member_claim".to_owned())
                        .partial_filter_expression(doc! { "op_lease.member_bound": true })
                        .build(),
                )
                .build()],
        )
        .await
        .map_err(driver)?;
        canary_admission::ensure_admission_indexes(&operations).await?;
        Ok(())
    }
}
