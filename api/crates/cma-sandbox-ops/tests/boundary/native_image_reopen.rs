use std::{future::ready, sync::Mutex, time::Duration};

use cma_auth::SecretValue;
use cma_operation_runner::fenced_timeout::{
    Confirmed, OperationContext, OperationResource, PhaseBError, QuiescenceTarget,
};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_ops::{
    credential_material::{CredentialCustodyError, CredentialMaterial},
    native_image_reopen::{
        publish_image_reopen, reopen_image_update, ImageReopenBoot, ImageReopenReads,
        ImageReopenVerification, ImageReopenWrite, ImageUpdateReceipt,
    },
    worker::lifecycle::{
        conversations::RetainedReopenDispatch,
        image_update_admission::ImageUpdateRefusal,
        image_update_reopen::{
            image_reopen_conversation, image_reopen_publication_millis,
            image_reopen_target_succeeded,
        },
        reopen_owned::ReopenAttempt,
    },
};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{Sandbox, SandboxStatus, SandboxStoreError};
use layer3_adapter::{
    wire::v4::{RetainedDirectoryTombstone, RuntimeIdentity},
    RuntimeHandle, RuntimeStatus,
};

#[test]
fn image_publication_preserves_clock_and_leg() {
    assert_eq!(image_reopen_publication_millis(i64::MIN), None);
    assert_eq!(image_reopen_publication_millis(-1), None);
    assert_eq!(image_reopen_publication_millis(0), Some(0));
    assert_eq!(
        image_reopen_publication_millis(i64::MAX),
        Some(i64::MAX as u64)
    );
    assert!(image_reopen_target_succeeded::<u64>(&None));
    assert!(!image_reopen_target_succeeded(&Some(71)));
    assert_eq!(
        image_reopen_conversation(None),
        Err(ImageUpdateRefusal::Fatal)
    );
    assert_eq!(
        image_reopen_conversation(Some("conversation")),
        Ok("conversation")
    );
    assert_eq!(image_reopen_conversation(Some("")), Ok(""));
}

type FixtureDispatch = (
    RetainedReopenDispatch,
    RuntimeIdentity,
    Vec<RetainedDirectoryTombstone>,
);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Failure {
    Material,
    MissingParticipants,
    LiveExpired,
    StaleDispatch,
    NoReceiver,
}

struct Fixture {
    calls: Mutex<Vec<&'static str>>,
    sandbox: Sandbox,
    context: OperationContext,
    runtime: RuntimeHandle,
    status: RuntimeStatus,
    now_ms: i64,
}

impl Fixture {
    fn new() -> Self {
        let (mut sandbox, mut status) = super::runtime_authority_fixture();
        let now_ms = 1_788_566_401_000;
        let lease = ActiveOpLease::successor(
            None,
            "image-update".into(),
            MajorOpKind::UpdateSandboxImage,
            "member".into(),
            now_ms - 1,
        )
        .unwrap();
        let context = OperationContext {
            sandbox_id: sandbox.id.clone(),
            resource: OperationResource::Sandbox,
            lease,
            owner_epoch: 7,
            runtime_generation: 2,
            attempt: 0,
            quiescence_target: QuiescenceTarget::Allocation {
                allocation_id: "retained-allocation".into(),
                claim: None,
                controller: None,
            },
        };
        sandbox.status = SandboxStatus::Rotating;
        sandbox.hydrate_operation_lease(Some(context.lease.clone()));
        status.generation = 2;
        status.boot_id = "b".repeat(32);
        Self {
            calls: Mutex::new(Vec::new()),
            sandbox,
            context,
            runtime: RuntimeHandle::new("retained-handle"),
            status,
            now_ms,
        }
    }

    fn record(&self, event: &'static str) {
        self.calls.lock().unwrap().push(event);
    }

    async fn reopen(
        &self,
        failure: Option<Failure>,
    ) -> Result<ImageUpdateReceipt<FixtureDispatch>, PhaseBError<Duration, tokio::time::Instant>>
    {
        let adapter = super::reopen::image_reopen_adapter(self.status.clone());
        let adapter = &adapter;
        let renewed = self.context.lease.renew(self.now_ms).unwrap();
        let material = CredentialMaterial {
            source: self.sandbox.credential.source.clone(),
            sandbox_id: self.sandbox.id.clone(),
            owner: self.sandbox.owner.clone(),
            authority: self.sandbox.credential.current.clone().unwrap(),
            value: SecretValue::new("fixture".into()),
            github_route: None,
        };
        reopen_image_update(
            ImageReopenBoot {
                sandbox: &self.sandbox,
                context: &self.context,
                runtime: &self.runtime,
                observed: self.status.clone(),
                attempt: ReopenAttempt::UpdateTarget,
            },
            "image-v2".into(),
            ImageReopenReads {
                material: |generation| {
                    self.record("material");
                    assert_eq!(generation, 1);
                    ready(if failure == Some(Failure::Material) {
                        Err(CredentialCustodyError::Unavailable("read".into()))
                    } else {
                        Ok(Some(material))
                    })
                },
                participants: async {
                    self.record("participants");
                    Ok((failure != Some(Failure::MissingParticipants))
                        .then(|| (self.context.lease.clone(), Vec::new(), Vec::new())))
                },
                clock: async {
                    self.record("clock");
                    Ok(self.now_ms)
                },
                live: async {
                    self.record("live");
                    let mut live = renewed;
                    if failure == Some(Failure::LiveExpired) {
                        live.lease_until_ms = self.now_ms;
                    }
                    Ok(Some(live))
                },
            },
            |identity, receiver, tombstones| {
                self.record("build");
                (identity.clone(), receiver.clone(), tombstones.to_vec())
            },
            async |dispatch: &FixtureDispatch| {
                self.record("record");
                assert_eq!(dispatch.0.runtime_id, "retained-handle");
                assert_eq!(dispatch.0.payload_sha256.len(), 64);
                assert_eq!(dispatch.1.generation, 2);
                assert_eq!(dispatch.1.boot_id, "b".repeat(32));
                assert!(dispatch.2.is_empty());
                Ok(if failure == Some(Failure::StaleDispatch) {
                    Confirmed::StaleFence
                } else {
                    Confirmed::Replayed(())
                })
            },
            |batch, receiver, identity| async move {
                self.record("send");
                assert_eq!(
                    batch.request().provenance.as_ref().unwrap().runtime,
                    receiver
                );
                assert_eq!(identity, batch.dispatch_identity(&self.runtime).unwrap());
                if failure == Some(Failure::NoReceiver) {
                    return Ok(None);
                }
                Ok(Some(batch.send(adapter, &self.runtime, &identity).await))
            },
        )
        .await
    }
}

#[tokio::test]
async fn reopen_records_the_exact_batch_before_sending() {
    let full = &[
        "material",
        "participants",
        "clock",
        "live",
        "build",
        "record",
        "send",
    ];
    for (failure, expected) in [
        (None, &full[..]),
        (Some(Failure::Material), &full[..1]),
        (Some(Failure::MissingParticipants), &full[..2]),
        (Some(Failure::LiveExpired), &full[..4]),
        (Some(Failure::StaleDispatch), &full[..6]),
        (Some(Failure::NoReceiver), &full[..]),
    ] {
        let fixture = Fixture::new();
        let result = fixture.reopen(failure).await;
        assert_eq!(fixture.calls.lock().unwrap().as_slice(), expected);
        match failure {
            None => assert_eq!(result.unwrap().context(), &fixture.context),
            Some(Failure::Material) => assert!(
                matches!(result, Err(PhaseBError::RetryAfter(delay)) if delay == Duration::from_secs(1))
            ),
            _ => assert!(matches!(result, Err(PhaseBError::CustodyLost))),
        }
    }
}

fn publish_fixture<'a>(
    fixture: &'a Fixture,
    write: ImageReopenWrite<'a, FixtureDispatch>,
    verification: ImageReopenVerification<'a>,
) -> BoxFuture<'a, Result<Confirmed<()>, SandboxStoreError>> {
    Box::pin(async move {
        fixture.record("publish");
        assert_eq!(write.context, &fixture.context);
        assert_eq!(write.dispatch.0.runtime_id, "retained-handle");
        assert_eq!(write.dispatch.1.boot_id, "b".repeat(32));
        assert_eq!(write.receipt_sha256.len(), 64);
        assert!(write
            .receipt_sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
        assert_eq!(
            write.credential,
            fixture.sandbox.credential.current.as_ref().unwrap()
        );
        assert!(write.rollback.is_none());
        let (next, agents, attachments, tombstones) =
            verification.verify(fixture.sandbox.clone(), Vec::new())?;
        assert_eq!(next.id, fixture.sandbox.id);
        assert_eq!(next.status, SandboxStatus::Active);
        assert_eq!(next.lifecycle.runtime_generation_high_water, 2);
        let binding = next.runtime.as_ref().unwrap();
        assert_eq!(binding.runtime_id, "retained-handle");
        assert_eq!(binding.runtime_version, "image-v2");
        assert_eq!(
            binding.boot_id.as_deref(),
            Some(write.dispatch.1.boot_id.as_str())
        );
        assert!(agents.is_empty());
        assert!(attachments.is_empty());
        assert!(tombstones.is_empty());
        Ok(Confirmed::Replayed(()))
    })
}

#[tokio::test]
async fn image_publication_keeps_the_original_parent_and_receipt() {
    for (foreign, sampled, expected_calls) in [
        (true, 0, &[][..]),
        (false, -1, &["publication-clock"][..]),
        (false, 0, &["publication-clock", "publish"][..]),
    ] {
        let fixture = Fixture::new();
        let receipt = fixture.reopen(None).await.unwrap();
        fixture.calls.lock().unwrap().clear();
        let mut expected = fixture.context.clone();
        if foreign {
            expected.runtime_generation += 1;
        }
        let result = publish_image_reopen(
            &expected,
            receipt,
            None,
            &fixture,
            async {
                fixture.record("publication-clock");
                Ok(if sampled < 0 { sampled } else { fixture.now_ms })
            },
            |dispatch| (dispatch.0.runtime_id.as_str(), &dispatch.1),
            publish_fixture,
        )
        .await;
        assert_eq!(fixture.calls.lock().unwrap().as_slice(), expected_calls);
        match (foreign, sampled) {
            (true, _) => assert_eq!(result, Ok(Confirmed::Superseded)),
            (false, -1) => assert_eq!(
                result,
                Err(SandboxStoreError::Corrupt(
                    "invalid image update publication time".into()
                ))
            ),
            (false, _) => assert_eq!(result, Ok(Confirmed::Replayed(()))),
        }
    }
}
