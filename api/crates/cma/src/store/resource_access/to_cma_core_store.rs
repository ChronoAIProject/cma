//! Definitions that move to `cma-core-store`.

use super::*;

pub(in super::super) async fn ensure_indexes(
    store: &MongoSandboxStore,
) -> Result<(), layer2_core::StoreError> {
    for (collection, name, keys) in [
        (
            &store.resource_policies,
            "resource_policy_owner",
            mongodb::bson::doc! {"owner_kind":1,"owner_subject":1,"_id":1},
        ),
        (
            &store.resource_shares,
            "resource_share_selector",
            mongodb::bson::doc! {"sandbox_id":1,"revoked":1,"selector_kind":1,"selector_id":1},
        ),
        (
            &store.resource_shares,
            "resource_share_link_recipient",
            mongodb::bson::doc! {"accepted_subjects":1,"revoked":1,"selector_kind":1,"selector_id":1},
        ),
        (
            &store.resource_shares,
            "resource_share_recipient",
            mongodb::bson::doc! {"target_org_id":1,"revoked":1,"_id":1},
        ),
    ] {
        ensure_index(collection, name, keys).await?;
    }
    Ok(())
}

pub(super) async fn ensure_index(
    collection: &mongodb::Collection<Document>,
    name: &str,
    keys: Document,
) -> Result<(), layer2_core::StoreError> {
    crate::store::schema::startup_indexes(
        collection,
        [IndexModel::builder()
            .keys(keys)
            .options(IndexOptions::builder().name(name.to_owned()).build())
            .build()],
    )
    .await
    .map(|_| ())
    .map_err(|_| {
        layer2_core::StoreError::Unavailable("create resource authorization indexes".into())
    })
}
