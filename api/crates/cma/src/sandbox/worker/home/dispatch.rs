use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
    provision_home_ack_requires_verify, provision_home_prepare, provision_home_send,
    provision_progress_timestamp, ProvisionHomeGrant, ProvisionHomePrepareAction,
    ProvisionHomePrepareObservation, ProvisionHomeReceipt, ProvisionHomeSend,
};
use cma_operation_runner::writer::next_revision;
use layer3_adapter::{HomePreparation, HomeVolumeReceipt};

use super::*;
use crate::store::HomeDispatch;

impl SandboxWorker {
    // formal: blocked — Carry out the original Home preflight, grant and acknowledgement. | MongoDB and provider effects | provision_home_prepare checks placement before planning and again before grant. provision_home_send gates the POST and provision_home_ack_requires_verify selects retained receipt verification. | sandbox::worker_tests::home_tests::preflight_takeover::failed_home_preflight_leaves_the_first_post_for_takeover, sandbox::worker_tests::home_tests::preflight_takeover::outstanding_home_post_and_scoped_absence_never_grant_a_second_post
    pub(super) async fn prepare_original_home(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        parent: &mut Sandbox,
        started: Instant,
    ) -> Result<(), PhaseBError> {
        use ProvisionHomePrepareAction as Action;
        use ProvisionHomePrepareObservation as Observation;

        let failure = |error| self.cold_home_failure(parent, ctx, error, started);
        let mut observed = Observation::Home(parent.lifecycle.home.as_deref());
        let (home, storage, preparation) = loop {
            observed = match provision_home_prepare(observed) {
                Action::CheckPlacement(home) => {
                    Observation::BeforePlan(home, require_sandbox_provider_placement(ctx))
                }
                Action::ReadStorage(home) => {
                    Observation::Storage(home, self.dependencies.adapter.home_volumes())
                }
                Action::Plan(home, storage) => Observation::Plan(
                    home,
                    storage,
                    storage
                        .plan_dispatch(&home.request, &ctx.lease.op_id)
                        .await
                        .map_err(failure),
                ),
                Action::RecheckPlacement(home, storage, plan) => Observation::BeforeGrant(
                    home,
                    storage,
                    plan,
                    require_sandbox_provider_placement(ctx),
                ),
                Action::RequestGrant(home, storage, plan) => break (home, storage, plan),
                Action::MissingHomeOrStorage => return Err(PhaseBError::Fatal),
                Action::Refuse(error) => return Err(error),
            };
        };
        let dispatch = store
            .dispatch_cold_home(ctx, &home.request)
            .await
            .map_err(|_| retry(ctx))
            .map(|grant| {
                grant.map(|grant| match grant {
                    HomeDispatch::First => ProvisionHomeGrant::First,
                    HomeDispatch::Observe => ProvisionHomeGrant::Observe,
                    HomeDispatch::Accepted(ack) => ProvisionHomeGrant::Accepted(ack),
                })
            });
        let (receipt, ack) = match provision_home_send(preparation, dispatch) {
            ProvisionHomeSend::CustodyLost => return Err(PhaseBError::CustodyLost),
            ProvisionHomeSend::Refuse(error) => return Err(error),
            ProvisionHomeSend::Finish(preparation) => {
                preparation.finish().await.map_err(failure)?
            }
            ProvisionHomeSend::Observe(preparation) => {
                (preparation.observed().map_err(failure)?, None)
            }
            ProvisionHomeSend::ReadAcknowledged(preparation, ack) => {
                let acknowledged = &ack.home().receipt;
                verify_acknowledged_home(preparation, acknowledged, || storage.verify(ack.home()))
                    .await
                    .map_err(failure)?;
                (acknowledged.clone(), Some(*ack))
            }
        };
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

// formal: blocked — Execute one verification of the acknowledged attachment when the original observation differs or is absent. | provider future | provision_home_ack_requires_verify selects the only effect. Dropping a Create preparation leaves its POST unpolled. | sandbox::worker::home::dispatch::accepted_home_verifies_only_when_the_existing_receipt_differs
async fn verify_acknowledged_home<F>(
    preparation: HomePreparation<'_>,
    acknowledged: &HomeVolumeReceipt,
    verify: impl FnOnce() -> F,
) -> layer3_adapter::Result<()>
where
    F: std::future::Future<Output = layer3_adapter::Result<()>>,
{
    let needs_verification = match preparation {
        HomePreparation::Existing(current) => provision_home_ack_requires_verify(
            Some(home_receipt(&current)),
            home_receipt(acknowledged),
            current.native_authority == acknowledged.native_authority,
        ),
        HomePreparation::Create(_) => {
            provision_home_ack_requires_verify(None, home_receipt(acknowledged), false)
        }
    };
    if needs_verification {
        verify().await?;
    }
    Ok(())
}

// formal: no decision — Borrow the four plain receipt coordinates. The native authority is read from the same typed receipt.
fn home_receipt(receipt: &HomeVolumeReceipt) -> ProvisionHomeReceipt<'_> {
    ProvisionHomeReceipt {
        volume: &receipt.volume_id,
        request_digest: &receipt.request_sha256,
        storage_reference: &receipt.storage_reference,
        storage_generation: &receipt.storage_generation,
    }
}

// formal: blocked — Save the representable successor and stamp the latest update time. | local clock | Read time only after next_revision accepts the old parent. | sandbox::worker_tests::home_tests::preflight_takeover::outstanding_home_post_and_scoped_absence_never_grant_a_second_post
pub(super) fn advance_revision(parent: &mut Sandbox) -> Result<u64, PhaseBError> {
    let revision = parent.revision;
    parent.revision = next_revision(revision).ok_or(PhaseBError::Fatal)?;
    let now = layer2_core::now_rfc3339();
    parent.updated_at = provision_progress_timestamp(&parent.updated_at, &now).to_owned();
    Ok(revision)
}

#[cfg(test)]
#[tokio::test]
async fn accepted_home_verifies_only_when_the_existing_receipt_differs() {
    use std::cell::Cell;

    let acknowledged = HomeVolumeReceipt {
        native_authority: None,
        volume_id: "original-volume".into(),
        request_sha256: "original-digest".into(),
        storage_reference: "original-reference".into(),
        storage_generation: "original-generation".into(),
    };
    let calls = Cell::new(0);
    let verify = || {
        calls.set(calls.get() + 1);
        std::future::ready(Err(layer3_adapter::AdapterError::Unavailable(
            "fixture verification".into(),
        )))
    };
    verify_acknowledged_home(
        HomePreparation::Existing(acknowledged.clone()),
        &acknowledged,
        verify,
    )
    .await
    .unwrap();
    assert_eq!(calls.get(), 0);

    let mismatched = HomeVolumeReceipt {
        storage_generation: "another-generation".into(),
        ..acknowledged.clone()
    };
    for preparation in [
        HomePreparation::Existing(mismatched),
        HomePreparation::Create(Box::pin(async { panic!("the retained grant cannot POST") })),
    ] {
        let before = calls.get();
        let result = verify_acknowledged_home(preparation, &acknowledged, verify).await;
        assert!(matches!(
            result,
            Err(layer3_adapter::AdapterError::Unavailable(detail))
                if detail == "fixture verification"
        ));
        assert_eq!(calls.get(), before + 1);
    }
}
