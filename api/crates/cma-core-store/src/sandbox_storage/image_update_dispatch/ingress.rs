use crate::CoreStore;
use layer2_core::sandbox::{Sandbox, SandboxStoreError};
use mongodb::{
    bson::{doc, Document},
    options::ReadConcern,
};

pub mod rules;

use rules::image_update_ingress;

/// Render the retained lookup for the original Sandbox and requested image.
// formal: core — Build the exact stored image target read or return its original refusal. | sandbox_storage::image_update_dispatch::ingress::rules::image_update_ingress
pub fn open_image_update_query(
    sandbox: &Sandbox,
    target: &str,
) -> Result<Option<(Document, Document)>, SandboxStoreError> {
    let plan = image_update_ingress(
        sandbox.status,
        sandbox.operation_lease().map(|lease| lease.observe()),
        sandbox.pending_followup_update(),
        target,
        sandbox.id.as_str(),
        sandbox.owner.as_str(),
    )
    .map_err(|error| SandboxStoreError::Corrupt(error.into()))?;
    Ok(plan.map(|plan| {
        let [(operation_field, operation_id), (image_field, image)] = plan.target;
        let [(id_field, id), (owner_field, owner), (status_field, status), (lease_field, lease)] =
            plan.identity;
        (
            doc! { (plan.conjunction): [
                { (operation_field): operation_id, (image_field): image },
                {
                    (id_field): id,
                    (owner_field): owner,
                    (status_field): status,
                    (lease_field): lease,
                    (plan.fence.0): plan.fence.1,
                },
            ] },
            doc! { (plan.projection.0): plan.projection.1 },
        )
    }))
}

impl CoreStore {
    /// Qualify a repeat of the same in-flight target in the numbered store.
    // formal: core — Read an admitted image target and report row presence. | sandbox_storage::image_update_dispatch::ingress::rules::image_update_ingress
    pub async fn matches_open_image_update(
        &self,
        sandbox: &Sandbox,
        target: &str,
    ) -> Result<bool, SandboxStoreError> {
        let Some((filter, projection)) = open_image_update_query(sandbox, target)? else {
            return Ok(false);
        };
        Ok(self
            .sandboxes()
            .find_one(filter)
            .projection(projection)
            .read_concern(ReadConcern::majority())
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            .is_some())
    }
}
