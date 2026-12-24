//! Definitions that move to `cma-core-store`.

use super::*;

pub(in crate::store) const SANDBOX_PROFILE_ID: &str = "canary_admission.profiles.sandbox.id";

pub(in crate::store) const MANIFEST_DIGEST: &str = "canary_manifest_digest";

pub(super) const REQUEST_KEY_DIGEST: &str = "canary_redemption_key.sha256";

pub(in super::super) async fn ensure_admission_indexes(
    operations: &Collection<LifecycleRecord>,
) -> Result<(), StoreError> {
    crate::store::schema::startup_indexes(
        operations,
        [IndexModel::builder()
            .keys(doc! { SANDBOX_PROFILE_ID: 1 })
            .options(
                IndexOptions::builder()
                    .name("agent_lifecycle_canary_sandbox_profile".to_owned())
                    .unique(true)
                    .partial_filter_expression(doc! { SANDBOX_PROFILE_ID: {"$exists": true} })
                    .build(),
            )
            .build()],
    )
    .await
    .map_err(driver)?;
    crate::store::schema::startup_indexes(
        operations,
        [IndexModel::builder()
            .keys(doc! { MANIFEST_DIGEST: 1, "owner": 1 })
            .options(
                IndexOptions::builder()
                    .name("agent_lifecycle_canary_manifest_owner".to_owned())
                    .unique(true)
                    .partial_filter_expression(doc! { MANIFEST_DIGEST: {"$exists": true} })
                    .build(),
            )
            .build()],
    )
    .await
    .map_err(driver)?;
    crate::store::schema::startup_indexes(
        operations,
        [IndexModel::builder()
            .keys(doc! { "owner": 1, REQUEST_KEY_DIGEST: 1 })
            .options(
                IndexOptions::builder()
                    .name("agent_lifecycle_canary_owner_request".to_owned())
                    .unique(true)
                    .partial_filter_expression(doc! { REQUEST_KEY_DIGEST: {"$exists": true} })
                    .build(),
            )
            .build()],
    )
    .await
    .map_err(driver)?;
    Ok(())
}
