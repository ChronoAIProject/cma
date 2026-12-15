use super::*;
use mongodb::bson::Bson;

impl MongoSandboxStore {
    pub(crate) async fn recorded_cold_home_dispatch(
        &self,
        ctx: &OperationContext,
        request: &HomeVolumeRequest,
    ) -> Result<bool, SandboxStoreError> {
        let expected = super::progress::cold_home_dispatch(ctx, request)?;
        let authority = sandbox_phase_filter("provisioning", ctx, OpExecPhase::Executing, true)?;
        let row = self
            .sandboxes
            .find_one(authority)
            .projection(doc! {HOME_DISPATCH: 1})
            .read_concern(mongodb::options::ReadConcern::majority())
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            .ok_or(SandboxStoreError::Conflict)?;
        match row.get(HOME_DISPATCH) {
            None => Ok(false),
            Some(Bson::Document(marker)) if home_dispatch_matches(marker, &expected) => Ok(true),
            _ => Err(SandboxStoreError::Conflict),
        }
    }
}
