use super::MongoSandboxStore;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use mongodb::bson::doc;

impl MongoSandboxStore {
    /// Qualify a repeat of the same in-flight target in the numbered store.
    pub(in crate::store) async fn matches_open_image_update(
        &self,
        sandbox: &Sandbox,
        target: &str,
    ) -> Result<bool, SandboxStoreError> {
        let Some(lease) = sandbox.in_flight_operation() else {
            return Ok(false);
        };
        let pin = match lease.op_kind {
            MajorOpKind::UpdateSandboxImage => doc! {
                "op_image_update_target.operation_id": &lease.op_id,
                "op_image_update_target.target_image": target,
            },
            MajorOpKind::ReviveSandbox if sandbox.pending_followup_update() == Some(target) => {
                doc! {
                    "op_image_update_intent.first_leg_id": &lease.op_id,
                    "op_image_update_intent.target_image": target,
                }
            }
            _ => return Ok(false),
        };
        let fence = super::signed(lease.op_fence, "in-flight image update fence")
            .map_err(SandboxStoreError::Corrupt)?;
        Ok(self
            .sandboxes
            .find_one(doc! { "$and": [pin, {
                "_id": sandbox.id.as_str(),
                "owner": sandbox.owner.as_str(),
                "status": sandbox.status.as_str(),
                "op_lease.op_id": &lease.op_id,
                "op_lease.op_fence": fence,
            }] })
            .projection(doc! { "_id": 1 })
            .read_concern(mongodb::options::ReadConcern::majority())
            .await
            .map_err(unavailable)?
            .is_some())
    }
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
