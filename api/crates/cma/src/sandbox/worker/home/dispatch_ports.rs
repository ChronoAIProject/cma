use super::*;
use crate::store::HomeDispatch;
use cma_sandbox_ops::worker::{
    cold_home_dispatch::{advance_cold_home_revision, complete_original_home_dispatch},
    home::ColdHomeStoreDispatch,
};

impl SandboxWorker {
    // formal: blocked — Plan provider preparation, recheck placement, read the Store dispatch and bind the selected receipt before publishing. | HomeVolumeStore and MongoDB | cold_home_receipt_action, accepted_home_needs_provider_check, credential_revision, cold_home_publish_result | home_worker::cold_home_dispatch_keeps_original_receipt_and_effect
    pub(super) async fn prepare_original_home(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        parent: &mut Sandbox,
        started: Instant,
    ) -> Result<(), PhaseBError> {
        let home = parent.lifecycle.home.as_deref().ok_or(PhaseBError::Fatal)?;
        require_sandbox_provider_placement(ctx)?;
        let storage = self
            .dependencies
            .adapter
            .home_volumes()
            .ok_or(PhaseBError::Fatal)?;
        let failure = |error| self.cold_home_failure(parent, ctx, error, started);
        let preparation = storage
            .plan_dispatch(&home.request, &ctx.lease.op_id)
            .await
            .map_err(failure)?;
        require_sandbox_provider_placement(ctx)?;
        let dispatch = store
            .dispatch_cold_home(ctx, &home.request)
            .await
            .map_err(|_| retry(ctx))?
            .ok_or(PhaseBError::CustodyLost)?;
        let (receipt, ack) = complete_original_home_dispatch(
            storage,
            cold_home_store_dispatch(dispatch),
            preparation,
        )
        .await
        .map_err(failure)?;
        parent
            .lifecycle
            .home
            .as_mut()
            .ok_or(PhaseBError::Fatal)?
            .bind(receipt)
            .map_err(|_| PhaseBError::Fatal)?;
        let revision = advance_revision(parent)?;
        confirmed_dispatch(
            ctx,
            store
                .save_dispatched_home(ctx, revision, parent, ack.as_ref())
                .await,
        )
    }
}

// formal: core — Advance the original revision and timestamp with the existing wall clock. | advance_cold_home_revision
pub(super) fn advance_revision(parent: &mut Sandbox) -> Result<u64, PhaseBError> {
    advance_cold_home_revision(
        &mut parent.revision,
        &mut parent.updated_at,
        layer2_core::now_rfc3339,
    )
    .ok_or(PhaseBError::Fatal)
}

// formal: blocked — Carry the exact Store dispatch and its original acknowledgement to the receipt rule. | MongoDB HomeDispatch | cold_home_receipt_action | sandbox::worker::home::dispatch::tests::raw_home_dispatch_preserves_observation_and_acknowledgement
fn cold_home_store_dispatch(
    dispatch: HomeDispatch,
) -> ColdHomeStoreDispatch<Box<layer3_adapter::HomeProvisionReceipt>> {
    match dispatch {
        HomeDispatch::First => ColdHomeStoreDispatch::First,
        HomeDispatch::Observe => ColdHomeStoreDispatch::Observe,
        HomeDispatch::Accepted(ack) => ColdHomeStoreDispatch::Accepted(ack),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cma_sandbox_ops::worker::home::{cold_home_receipt_action, ColdHomeReceiptAction};

    #[test]
    fn raw_home_dispatch_preserves_observation_and_acknowledgement() {
        use ColdHomeReceiptAction::{FinishOriginal, KeepAccepted, ReadObserved};
        use layer3_adapter::{HomeVolumeAttachment, HomeVolumeScope};

        let scope = HomeVolumeScope::from_authority("fixture", &["home-dispatch"]).unwrap();
        let sandbox = MongoSandboxStore::retained_pause_fixture_sandbox();
        let home = sandbox.lifecycle.home.unwrap();
        let mut request = home.request;
        request.scope = Some(scope.clone());
        let receipt = layer3_adapter::HomeVolumeReceipt {
            native_authority: None,
            volume_id: request.volume_id.clone(),
            request_sha256: request.computed_sha256(),
            storage_reference: "fixture-home".into(),
            storage_generation: "original-disk".into(),
        };
        let acknowledgement: layer3_adapter::HomeProvisionReceipt = serde_json::from_value(serde_json::json!({
            "provider_scope": scope,
            "home": HomeVolumeAttachment { request, receipt },
            "operation_id": "fixture-create",
            "creation_resource_version": "23",
            "creation_response_sha256": "a".repeat(64),
        }))
        .unwrap();

        assert_eq!(
            cold_home_receipt_action(cold_home_store_dispatch(HomeDispatch::First)),
            FinishOriginal,
        );
        assert_eq!(
            cold_home_receipt_action(cold_home_store_dispatch(HomeDispatch::Observe)),
            ReadObserved,
        );
        let accepted = HomeDispatch::Accepted(Box::new(acknowledgement.clone()));
        assert_eq!(
            cold_home_receipt_action(cold_home_store_dispatch(accepted)),
            KeepAccepted(Box::new(acknowledgement)),
        );
    }
}
