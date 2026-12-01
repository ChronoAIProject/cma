use crate::sandbox::credential::CredentialError;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, FencedTimeoutGuard, Outcome, PhaseBError, RollbackCause,
};
use crate::sandbox::worker_tests::harness::fenced_mongo::{allocation_proof, Fixture, LeaseTiming};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::ServiceId;
use layer3_adapter::AdapterError;
use mongodb::bson::{self, doc};

use super::install_failure::install_failure;
use super::support::credential_failure;

pub(in crate::sandbox) async fn assert_typed_create_failures() {
    let install = install_failure(AdapterError::Rejected("command 0 failed".into()));
    let service = credential_failure(CredentialError::ServiceNotGranted(ServiceId::new(
        "missing-service",
    )));
    for (failure, class, detail) in [
        (
            install,
            "terminal_validation",
            "sandbox install command 0 failed",
        ),
        (service, "service_not_granted", "missing-service"),
    ] {
        assert!(!failure.is_retryable());
        let failure = failure.typed();
        assert_eq!(failure.class, class);
        assert_eq!(failure.detail, detail);

        let fixture = Fixture::open("CHRONO_TEST_MONGODB_URI", LeaseTiming::ActiveBudget).await;
        let mut ctx = fixture.ctx.clone();
        ctx.lease = ActiveOpLease::successor(
            None,
            "fixture-create".into(),
            MajorOpKind::ProvisionSandbox,
            "fixture-owner-a".into(),
            fixture.now_ms,
        )
        .unwrap();
        let key = doc! { "_id": ctx.resource_id() };
        fixture
            .rows
            .update_one(
                key.clone(),
                doc! { "$set": {
                    "status": "provisioning",
                    "op_lease": bson::serialize_to_document(&ctx.lease).unwrap(),
                }},
            )
            .await
            .unwrap();
        let phases = fixture.store.sandbox_phases("provisioning");
        let clock = || fixture.now_ms;
        let guard = FencedTimeoutGuard::new(&phases, &clock);
        let mut rollback = ctx.clone();
        rollback.lease.phase = OpExecPhase::FencingRollback;
        let terminal = doc! { "$set": {
            "status": "failed",
            "record.failure": bson::serialize_to_document(&failure).unwrap(),
        }};
        assert_eq!(
            guard
                .run(
                    &ctx,
                    async { Err::<(), _>(PhaseBError::Fatal) },
                    async |ctx| {
                        assert_eq!(
                            fixture.read_lease().await.phase,
                            OpExecPhase::FencingRollback
                        );
                        Ok(allocation_proof(ctx, 0))
                    },
                    async |()| panic!(
                        "terminal create failure must not deliver a credential or publish success"
                    ),
                    async |proof, cause| {
                        assert_eq!(cause, RollbackCause::EffectRefused);
                        phases
                            .commit_rollback_phase(&rollback, proof, cause, terminal.clone())
                            .await
                    },
                )
                .await
                .unwrap(),
            Outcome::RolledBack,
        );
        let result = fixture.rows.find_one(key.clone()).await.unwrap().unwrap();
        assert_eq!(result.get_str("status").unwrap(), "failed");
        assert_eq!(
            result
                .get_document("record")
                .unwrap()
                .get_document("failure")
                .unwrap(),
            &bson::serialize_to_document(&failure).unwrap(),
        );
        assert_eq!(
            phases
                .commit_rollback_phase(
                    &rollback,
                    allocation_proof(&rollback, 0).unwrap(),
                    RollbackCause::EffectRefused,
                    terminal,
                )
                .await
                .unwrap(),
            Confirmed::Replayed(()),
        );
        assert_eq!(fixture.rows.find_one(key).await.unwrap(), Some(result));
        fixture.drop_database().await;
    }
}
