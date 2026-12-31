use std::{future::ready, sync::Mutex, time::Duration};

use cma_operation_runner::fenced_timeout::{
    OperationContext, OperationResource, PhaseBError, QuiescenceTarget,
};
use cma_sandbox_ops::worker::lifecycle::{
    image_stopped_source::{
        inspect_stopped_image_source, prove_stopped_image_source, StoppedImageTarget,
    },
    image_update_admission::{ImageProbeBinding, ImageStoppedRollback, ImageUnlaunchedSource},
};
use layer2_core::sandbox::{store::SandboxStoreError, RuntimeBinding};
use layer3_adapter::{
    AdapterError, RetainedStartupPolicyControl, RetainedStartupPolicyPredecessor,
    RetainedStartupPolicyReadback, RetainedStartupPolicyUpgrade, RuntimeAdoptionRequest,
    RuntimeHandle, RuntimeProvisionRequest, RuntimeStartupPolicyObservation, SandboxSpec,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Primary {
    Exact,
    ForeignUid,
    Unavailable,
}

struct RecordingPolicy {
    calls: Mutex<Vec<(u64, String)>>,
    home: String,
    primary: Primary,
}

#[async_trait::async_trait]
impl RetainedStartupPolicyControl for RecordingPolicy {
    async fn inspect_retained_startup_policy(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> layer3_adapter::Result<RetainedStartupPolicyPredecessor> {
        assert_eq!(request.handle.as_str(), "original-runtime");
        let image = request.expected_image.as_deref().unwrap();
        assert_eq!(request.spec.runtime_image.as_deref(), Some(image));
        self.calls
            .lock()
            .unwrap()
            .push((request.generation, image.into()));
        let primary = request.generation == 7;
        if primary && self.primary == Primary::Unavailable {
            return Err(AdapterError::Unavailable("fixture inspect".into()));
        }
        let uid = if primary && self.primary == Primary::ForeignUid {
            "foreign-member"
        } else {
            "member-uid"
        };
        Ok(RetainedStartupPolicyPredecessor {
            uid: uid.into(),
            resource_version: format!("version-{}", request.generation),
            request_sha256: "fixture-digest".into(),
            home_identity: self.home.clone(),
            image: image.into(),
            generation: request.generation,
            journal_recovery: false,
        })
    }

    async fn upgrade_retained_runtime_policy(
        &self,
        _: &RuntimeAdoptionRequest,
        _: &RuntimeProvisionRequest,
        _: &RetainedStartupPolicyUpgrade<'_>,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        panic!("observing a stopped predecessor does not start an image")
    }

    async fn verify_retained_startup_policy(
        &self,
        _: &RuntimeHandle,
        _: &RetainedStartupPolicyReadback<'_>,
    ) -> layer3_adapter::Result<RuntimeStartupPolicyObservation> {
        panic!("stopped predecessor lookup uses inspect")
    }
}

#[tokio::test]
async fn stopped_probe_uses_parked_source_only_when_primary_cannot_qualify() {
    let (mut sandbox, _) = super::runtime_authority_fixture();
    super::runtime_mapping::add_pool_home(&mut sandbox);
    let home = sandbox
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    let identity = home.identity().unwrap();
    let original = RuntimeAdoptionRequest::new(
        1,
        RuntimeHandle::new("original-runtime"),
        SandboxSpec {
            sandbox_id: sandbox.id.to_string(),
            runtime_image: Some("original-image".into()),
            home_volume: Some(Box::new(home)),
            ..SandboxSpec::default()
        },
    )
    .with_expected_image("original-image");

    for (primary, parked, expected_generation) in [
        (Primary::Exact, true, Some(7)),
        (Primary::ForeignUid, true, Some(11)),
        (Primary::Unavailable, true, Some(11)),
        (Primary::ForeignUid, false, None),
    ] {
        let policy = RecordingPolicy {
            calls: Mutex::new(Vec::new()),
            home: identity.clone(),
            primary,
        };
        let probe = ImageUnlaunchedSource {
            primary_override: Some(ImageProbeBinding {
                image: "target-image",
                generation: 7,
            }),
            parked_fallback: parked.then_some(ImageProbeBinding {
                image: "original-image",
                generation: 11,
            }),
        };
        let actual = inspect_stopped_image_source(&original, probe, || {
            Some(&policy as &dyn RetainedStartupPolicyControl)
        })
        .await;
        let mut expected = vec![(7, "target-image".to_string())];
        if expected_generation == Some(11) {
            expected.push((11, "original-image".to_string()));
        }
        assert_eq!(*policy.calls.lock().unwrap(), expected);
        assert_eq!(actual.as_ref().map(|p| p.generation), expected_generation);
        if let Some(observed) = actual {
            assert_eq!(observed.uid, "member-uid");
            assert_eq!(observed.home_identity, identity);
            assert_eq!(
                observed.resource_version,
                format!("version-{}", observed.generation)
            );
        }
        assert!(inspect_stopped_image_source(&original, probe, || None)
            .await
            .is_none());
        assert_eq!(*policy.calls.lock().unwrap(), expected);
    }
}

#[tokio::test]
async fn stopped_source_rereads_the_entire_admission_only_after_provider_confirmation() {
    enum Readback {
        Exact,
        Absent,
        SandboxChanged,
        TargetChanged,
        RollbackChanged,
        StoreUnavailable,
        NoPolicy,
    }
    fn require_send<T: Send>(value: T) -> T {
        value
    }

    let (mut sandbox, _) = super::runtime_authority_fixture();
    super::runtime_mapping::add_pool_home(&mut sandbox);
    let original = sandbox.runtime.as_mut().unwrap();
    original.runtime_id = "original-runtime".into();
    let original = original.clone();
    let identity = sandbox
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap()
        .identity()
        .unwrap();
    let context = OperationContext {
        sandbox_id: sandbox.id.clone(),
        resource: OperationResource::Sandbox,
        lease: serde_json::from_value(serde_json::json!({
            "op_id": "update-image", "op_kind": "update_sandbox_image", "op_fence": 7,
            "owner_member": "member", "lease_until_ms": 100, "deadline_at_ms": 150,
            "phase": "fencing_rollback",
        }))
        .unwrap(),
        owner_epoch: 2,
        runtime_generation: 7,
        attempt: 0,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: "retained-allocation".into(),
            claim: None,
            controller: None,
        },
    };

    for readback in [
        Readback::Exact,
        Readback::Absent,
        Readback::SandboxChanged,
        Readback::TargetChanged,
        Readback::RollbackChanged,
        Readback::StoreUnavailable,
        Readback::NoPolicy,
    ] {
        let policy = RecordingPolicy {
            calls: Mutex::new(Vec::new()),
            home: identity.clone(),
            primary: Primary::Exact,
        };
        let rollback = (7, 11, 150);
        let admission = (sandbox.clone(), original.clone(), Some(rollback));
        let mut observed = admission.clone();
        let reread = match readback {
            Readback::Absent => Ok(None),
            Readback::SandboxChanged => {
                observed.0.revision += 1;
                Ok(Some(observed))
            }
            Readback::TargetChanged => {
                observed.1.bound_at.push_str("-changed");
                Ok(Some(observed))
            }
            Readback::RollbackChanged => {
                observed.2 = Some((7, 11, 151));
                Ok(Some(observed))
            }
            Readback::StoreUnavailable => Err(SandboxStoreError::Unavailable("readback".into())),
            Readback::Exact | Readback::NoPolicy => Ok(Some(observed)),
        };
        let reads = Mutex::new([Ok(Some(admission)), reread].into_iter().enumerate());
        let result = require_send(prove_stopped_image_source(
            &context,
            "mapping",
            || {
                let (index, outcome) = reads.lock().unwrap().next().unwrap();
                assert_eq!(policy.calls.lock().unwrap().len(), index);
                ready(outcome)
            },
            |binding: &RuntimeBinding| StoppedImageTarget {
                request_id: "image-request",
                operation_id: "update-image",
                origin_fence: 7,
                image: "target-image",
                original: binding,
                generation: 7,
            },
            |&(suspended_generation, parked_generation, _)| ImageStoppedRollback {
                suspended_generation,
                parked_generation,
            },
            || {
                (!matches!(readback, Readback::NoPolicy))
                    .then_some(&policy as &dyn RetainedStartupPolicyControl)
            },
        ))
        .await;
        match readback {
            Readback::Exact => {
                let exact = result.unwrap().unwrap();
                assert_eq!(exact.generation, 7);
                assert_eq!(exact.resource_version, "version-7");
                assert_eq!(exact.home_identity, identity);
            }
            Readback::StoreUnavailable => assert_eq!(
                result.unwrap_err(),
                PhaseBError::RetryAfter(Duration::from_secs(1))
            ),
            _ => assert!(result.unwrap().is_none()),
        }
        let expected_reads_left = usize::from(matches!(readback, Readback::NoPolicy));
        assert_eq!(reads.lock().unwrap().len(), expected_reads_left);
    }
}
