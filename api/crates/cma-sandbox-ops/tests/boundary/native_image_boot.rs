use std::{
    future::ready,
    sync::Mutex,
    time::{Duration, SystemTime},
};

use cma_core_store::sandbox_transactions::image_update_permit::ImageUpdateEffect;
use cma_operation_runner::fenced_timeout::{
    OperationContext, OperationResource, PhaseBError, QuiescenceTarget,
};
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use cma_sandbox_ops::{
    funding::{FundingError, SandboxFundingAdapter},
    native_image_anchor::close_image_launch,
    native_image_boot::{
        boot_image_update, image_launch_permit_view, ImageBootPermit, ImageBootPorts,
        ImageBootRequest,
    },
    native_image_boot_rules::{boot_funded_until, image_boot_effect},
    worker::lifecycle::{
        home_recovery::RetainedReceiverTarget,
        image_update_admission::ImageUpdateRefusal,
        image_update_refusal::{
            image_update_phase_refusal, image_update_provider_error, image_update_store_error,
        },
    },
};
use layer2_core::sandbox::{Sandbox, SandboxStoreError};
use layer3_adapter::{
    AdapterCapabilities, AdapterError, AgentOpenRequest, ConversationChannel, ConversationUpdate,
    ResourceReading, RetainedAgentSettings, RetainedStartupPolicyControl,
    RetainedStartupPolicyPredecessor, RetainedStartupPolicyReadback, RetainedStartupPolicyUpgrade,
    RuntimeAdoptionRequest, RuntimeHandle, RuntimeProvisionRequest,
    RuntimeStartupPolicyObservation, RuntimeStatus, RuntimeTransitionAction,
    RuntimeTransitionPermit, SandboxAdapter, SandboxSpec,
};
use tokio::sync::mpsc;

#[test]
fn boot_routes_target_anchor_and_funding() {
    let update = MajorOpKind::UpdateSandboxImage;
    assert!(matches!(
        image_boot_effect(update, OpExecPhase::Executing),
        Some(ImageUpdateEffect::StartTarget)
    ));
    assert!(matches!(
        image_boot_effect(update, OpExecPhase::FencingRollback),
        Some(ImageUpdateEffect::StartAnchor)
    ));
    assert!(image_boot_effect(MajorOpKind::ReviveSandbox, OpExecPhase::Executing).is_none());
    assert_eq!(boot_funded_until::<()>(Ok(Some(47))), Ok(Some(47)));
    assert_eq!(boot_funded_until::<()>(Ok(None)), Ok(None));
    assert_eq!(
        boot_funded_until(Err("funding read failed")),
        Err(ImageUpdateRefusal::RetryAfterSeconds(1))
    );
}

#[test]
fn boot_refusal_preserves_clock_and_custody() {
    assert_eq!(
        image_update_phase_refusal(ImageUpdateRefusal::CustodyLost),
        PhaseBError::CustodyLost
    );
    assert_eq!(
        image_update_phase_refusal(ImageUpdateRefusal::RetryAfterSeconds(17)),
        PhaseBError::RetryAfter(Duration::from_secs(17))
    );
    assert_eq!(
        image_update_phase_refusal(ImageUpdateRefusal::Fatal),
        PhaseBError::Fatal
    );
    assert_eq!(
        image_update_provider_error(&AdapterError::StaleFence { current_fence: 4 }),
        PhaseBError::CustodyLost
    );
    assert_eq!(
        image_update_provider_error(&AdapterError::Unavailable("provider".into())),
        PhaseBError::RetryAfter(Duration::from_secs(1))
    );
    assert_eq!(
        image_update_provider_error(&AdapterError::Rejected("provider".into())),
        PhaseBError::Fatal
    );
    assert_eq!(
        image_update_store_error(SandboxStoreError::Conflict),
        PhaseBError::CustodyLost
    );
    assert_eq!(
        image_update_store_error(SandboxStoreError::Unavailable("store".into())),
        PhaseBError::RetryAfter(Duration::from_secs(1))
    );
    assert_eq!(
        image_update_store_error(SandboxStoreError::Corrupt("store".into())),
        PhaseBError::Fatal
    );
}

#[test]
fn permit_view_preserves_the_original_transition_and_predecessor() {
    let mut transition = RuntimeTransitionPermit {
        runtime: RuntimeHandle::new("runtime"),
        generation: 12,
        controller_uid: "transition-uid".into(),
        resource_version: "transition-revision".into(),
        operation_id: "operation".into(),
        action: RuntimeTransitionAction::Resume,
    };
    let predecessor = RetainedStartupPolicyPredecessor {
        uid: "prior-uid".into(),
        resource_version: "prior-revision".into(),
        request_sha256: "prior-digest".into(),
        home_identity: "prior-home".into(),
        image: "prior-image".into(),
        generation: 11,
        journal_recovery: true,
    };
    let view = image_launch_permit_view(ImageBootPermit {
        transition: &transition,
        predecessor: Some(&predecessor),
    });
    assert_eq!(view.runtime, "runtime");
    assert_eq!(view.generation, 12);
    assert_eq!(view.uid, "transition-uid");
    assert_eq!(view.revision, "transition-revision");
    assert_eq!(view.operation, "operation");
    assert!(view.resume);
    let prior = view.predecessor.unwrap();
    assert_eq!(prior.uid, "prior-uid");
    assert_eq!(prior.revision, "prior-revision");
    assert_eq!(prior.digest, "prior-digest");
    assert_eq!(prior.home, "prior-home");
    assert_eq!(prior.image, "prior-image");
    assert_eq!(prior.generation, 11);
    assert!(prior.journal_recovery);

    transition.action = RuntimeTransitionAction::Suspend;
    let view = image_launch_permit_view(ImageBootPermit {
        transition: &transition,
        predecessor: None,
    });
    assert!(!view.resume);
    assert!(view.predecessor.is_none());
}

struct RecordedBoot {
    calls: Mutex<Vec<&'static str>>,
    status: RuntimeStatus,
    returned_handle: &'static str,
    funding_fails: bool,
}

#[async_trait::async_trait]
impl SandboxFundingAdapter for RecordedBoot {
    async fn ensure_coverage(
        &self,
        sandbox: &Sandbox,
        _: SystemTime,
    ) -> Result<Option<u64>, FundingError> {
        self.calls.lock().unwrap().push("funding");
        assert!(sandbox.runtime.is_none());
        assert_eq!(sandbox.lifecycle.runtime_generation_high_water, 2);
        if self.funding_fails {
            Err(FundingError::Conflict)
        } else {
            Ok(Some(497))
        }
    }

    async fn settle(&self, _: &Sandbox, _: SystemTime) -> Result<(), FundingError> {
        panic!("a boot does not settle funding")
    }

    async fn renew_due(&self, _: SystemTime) -> Result<usize, FundingError> {
        panic!("a boot does not scan funding")
    }
}

#[async_trait::async_trait]
impl RetainedStartupPolicyControl for RecordedBoot {
    async fn inspect_retained_startup_policy(
        &self,
        _: &RuntimeAdoptionRequest,
    ) -> layer3_adapter::Result<RetainedStartupPolicyPredecessor> {
        panic!("a boot already has the stored predecessor")
    }

    async fn upgrade_retained_runtime_policy(
        &self,
        original: &RuntimeAdoptionRequest,
        next: &RuntimeProvisionRequest,
        admission: &RetainedStartupPolicyUpgrade<'_>,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        self.calls.lock().unwrap().push("upgrade");
        assert_eq!(original.handle.as_str(), "runtime-old");
        assert_eq!(next.generation, 2);
        assert_eq!(next.spec.runtime_image.as_deref(), Some("next-image"));
        assert_eq!(next.spec.retained_journal_recovery, Some(true));
        assert_eq!(next.funded_until, Some(497));
        assert_eq!(admission.operation_id, "start-image");
        assert_eq!(admission.predecessor.uid, "controller");
        assert_eq!(
            admission.predecessor.home_identity,
            self.status.home_identity
        );
        assert_eq!(admission.target_image, "next-image");
        assert_eq!(admission.successor_generation, 2);
        assert!(admission.journal_recovery);
        Ok(RuntimeHandle::new(self.returned_handle))
    }

    async fn verify_retained_startup_policy(
        &self,
        _: &RuntimeHandle,
        _: &RetainedStartupPolicyReadback<'_>,
    ) -> layer3_adapter::Result<RuntimeStartupPolicyObservation> {
        panic!("a boot reads its new runtime status")
    }
}

#[async_trait::async_trait]
impl SandboxAdapter for RecordedBoot {
    fn capabilities(&self) -> AdapterCapabilities {
        AdapterCapabilities::default()
    }

    fn retained_startup_policy(&self) -> Option<&dyn RetainedStartupPolicyControl> {
        Some(self)
    }

    async fn fence_runtime_transition(
        &self,
        request: &RuntimeAdoptionRequest,
        permit: &RuntimeTransitionPermit,
    ) -> layer3_adapter::Result<()> {
        self.calls.lock().unwrap().push("fence");
        assert_eq!(request.handle, permit.runtime);
        assert_eq!(request.generation, permit.generation);
        assert_eq!(permit.controller_uid, "controller");
        assert_eq!(permit.resource_version, "held-version");
        assert_eq!(permit.operation_id, "start-image");
        assert_eq!(permit.action, RuntimeTransitionAction::Resume);
        Ok(())
    }

    async fn runtime_status(
        &self,
        handle: &RuntimeHandle,
    ) -> layer3_adapter::Result<RuntimeStatus> {
        self.calls.lock().unwrap().push("status");
        assert_eq!(handle.as_str(), "runtime-old");
        Ok(self.status.clone())
    }

    async fn provision(&self, _: &SandboxSpec) -> layer3_adapter::Result<RuntimeHandle> {
        panic!("a boot of a retained image does not provision another runtime")
    }

    async fn reconnect_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &AgentOpenRequest,
        _: RetainedAgentSettings,
        _: &str,
        _: mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<ConversationChannel> {
        panic!("reopen starts after the receiver is bound")
    }

    async fn resources(&self, _: &RuntimeHandle) -> layer3_adapter::Result<ResourceReading> {
        Err(AdapterError::Unsupported("fixture resources".into()))
    }

    async fn teardown(&self, _: &RuntimeHandle) -> layer3_adapter::Result<()> {
        panic!("a boot retains the runtime")
    }
}

#[tokio::test]
async fn rollback_closes_only_the_retained_launch_permit() {
    let (sandbox, status) = super::runtime_authority_fixture();
    let original = RuntimeAdoptionRequest::new(
        1,
        RuntimeHandle::new("runtime-old"),
        SandboxSpec {
            sandbox_id: sandbox.id.to_string(),
            ..SandboxSpec::default()
        },
    );
    let held = RuntimeTransitionPermit {
        runtime: original.handle.clone(),
        generation: 1,
        controller_uid: "controller".into(),
        resource_version: "held-version".into(),
        operation_id: "start-image".into(),
        action: RuntimeTransitionAction::Resume,
    };
    let different = RuntimeTransitionPermit {
        resource_version: "replacement".into(),
        ..held.clone()
    };
    let adapter = RecordedBoot {
        calls: Mutex::new(Vec::new()),
        status,
        returned_handle: "runtime-old",
        funding_fails: false,
    };
    for (durable, replay, placement, expected, events) in [
        (
            Err(PhaseBError::Fatal),
            Ok(None),
            Ok(()),
            Err(PhaseBError::Fatal),
            &["store"][..],
        ),
        (
            Ok(Some(held.clone())),
            Err(PhaseBError::CustodyLost),
            Ok(()),
            Err(PhaseBError::CustodyLost),
            &["store", "replay"],
        ),
        (Ok(None), Ok(None), Ok(()), Ok(None), &["store", "replay"]),
        (
            Ok(None),
            Ok(Some(held.clone())),
            Ok(()),
            Err(PhaseBError::CustodyLost),
            &["store", "replay"],
        ),
        (
            Ok(Some(held.clone())),
            Ok(Some(different)),
            Ok(()),
            Err(PhaseBError::CustodyLost),
            &["store", "replay"],
        ),
        (
            Ok(Some(held.clone())),
            Ok(Some(held.clone())),
            Err(PhaseBError::CustodyLost),
            Err(PhaseBError::CustodyLost),
            &["store", "replay", "placement"],
        ),
        (
            Ok(Some(held.clone())),
            Ok(Some(held.clone())),
            Ok(()),
            Ok(Some(held.clone())),
            &["store", "replay", "placement", "fence"],
        ),
        (
            Ok(Some(held.clone())),
            Ok(None),
            Ok(()),
            Ok(Some(held.clone())),
            &["store", "replay", "placement", "fence"],
        ),
    ] {
        let result = close_image_launch(
            &original,
            &adapter,
            async {
                adapter.calls.lock().unwrap().push("store");
                durable
            },
            || {
                adapter.calls.lock().unwrap().push("replay");
                replay
            },
            |permit| ImageBootPermit {
                transition: permit,
                predecessor: None,
            },
            || {
                adapter.calls.lock().unwrap().push("placement");
                placement
            },
        )
        .await;
        assert_eq!(result, expected);
        assert_eq!(std::mem::take(&mut *adapter.calls.lock().unwrap()), events);
    }
}

#[tokio::test]
async fn boot_checks_permit_and_observed_receiver_in_order() {
    use OpExecPhase::{Executing, FencingRollback};

    let (sandbox, original_status) = super::runtime_authority_fixture();
    let ctx = OperationContext {
        sandbox_id: sandbox.id.clone(),
        resource: OperationResource::Sandbox,
        lease: serde_json::from_value(serde_json::json!({
            "op_id": "update-image", "op_kind": "update_sandbox_image", "op_fence": 7,
            "owner_member": "member", "lease_until_ms": 100, "deadline_at_ms": 150,
            "phase": "executing",
        }))
        .unwrap(),
        owner_epoch: 2,
        runtime_generation: 2,
        attempt: 0,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: "retained-allocation".into(),
            claim: None,
            controller: None,
        },
    };
    let original = RuntimeAdoptionRequest::new(
        1,
        RuntimeHandle::new("runtime-old"),
        SandboxSpec {
            sandbox_id: sandbox.id.to_string(),
            runtime_image: Some("original-image".into()),
            ..SandboxSpec::default()
        },
    );
    let transition = RuntimeTransitionPermit {
        runtime: original.handle.clone(),
        generation: 1,
        controller_uid: "controller".into(),
        resource_version: "41".into(),
        operation_id: "start-image".into(),
        action: RuntimeTransitionAction::Resume,
    };
    let predecessor = RetainedStartupPolicyPredecessor {
        uid: "controller".into(),
        resource_version: "41".into(),
        request_sha256: "a".repeat(64),
        home_identity: original_status.home_identity.clone(),
        image: "original-image".into(),
        generation: 1,
        journal_recovery: true,
    };
    let admitted = (transition, Some(predecessor));
    let mut changed = admitted.clone();
    changed.0.resource_version = "42".into();
    let full = &[
        "funding",
        "replay",
        "live",
        "reserve",
        "placement",
        "upgrade",
        "status",
        "bind",
    ];
    for (phase, refusal, expected) in [
        (Executing, None, &full[..]),
        (FencingRollback, None, &full[..]),
        (Executing, Some("funding"), &full[..1]),
        (Executing, Some("replay"), &full[..2]),
        (Executing, Some("live"), &full[..3]),
        (Executing, Some("placement"), &full[..5]),
        (Executing, Some("handle"), &full[..6]),
        (Executing, Some("boot"), &full[..7]),
        (Executing, Some("restore"), &full[..7]),
        (Executing, Some("installation"), &full[..7]),
    ] {
        let mut ctx = ctx.clone();
        ctx.lease.phase = phase;
        let mut status = original_status.clone();
        status.generation = 2;
        if refusal != Some("boot") {
            status.boot_id = "b".repeat(32);
        }
        if matches!(refusal, Some("restore" | "installation")) {
            status.installation_ready = false;
            status.credential_ready = false;
            status.agent_processes = 0;
        }
        status.restore_pending = refusal == Some("restore");
        let recorder = RecordedBoot {
            calls: Mutex::new(Vec::new()),
            status,
            returned_handle: if refusal == Some("handle") {
                "foreign"
            } else {
                "runtime-old"
            },
            funding_fails: refusal == Some("funding"),
        };
        let result = boot_image_update(
            ImageBootRequest {
                context: &ctx,
                sandbox: &sandbox,
                original: &original,
                permit: &admitted,
                image: "next-image",
                generation: 2,
            },
            &recorder,
            &recorder,
            |permit| ImageBootPermit {
                transition: &permit.0,
                predecessor: permit.1.as_ref(),
            },
            ImageBootPorts {
                replay: |effect: ImageUpdateEffect| {
                    recorder.calls.lock().unwrap().push("replay");
                    assert_eq!(
                        effect.key(),
                        if phase == Executing {
                            "update.start_target"
                        } else {
                            "update.start_anchor"
                        }
                    );
                    Ok((refusal == Some("replay")).then(|| changed.clone()))
                },
                read: |effect: ImageUpdateEffect| {
                    recorder.calls.lock().unwrap().push("live");
                    assert_eq!(
                        effect.key(),
                        if phase == Executing {
                            "update.start_target"
                        } else {
                            "update.start_anchor"
                        }
                    );
                    ready(Ok((refusal != Some("live")).then(|| admitted.clone())))
                },
                reserve: |target: RetainedReceiverTarget| {
                    recorder.calls.lock().unwrap().push("reserve");
                    assert_eq!(target.revision, sandbox.revision);
                    assert_eq!(target.runtime_id, "runtime-old");
                    assert_eq!(target.generation, 2);
                    assert_eq!(target.home_identity, original_status.home_identity);
                    ready(Ok(51))
                },
                placement: || {
                    recorder.calls.lock().unwrap().push("placement");
                    if refusal == Some("placement") {
                        Err(PhaseBError::CustodyLost)
                    } else {
                        Ok(())
                    }
                },
                bind: |reservation, runtime: RuntimeHandle, status: RuntimeStatus| {
                    recorder.calls.lock().unwrap().push("bind");
                    assert_eq!(reservation, 51);
                    assert_eq!(runtime.as_str(), "runtime-old");
                    assert_eq!(status.boot_id, "b".repeat(32));
                    let mut bound = ctx.clone();
                    bound.owner_epoch = 8;
                    ready(Ok((runtime, status, bound)))
                },
            },
        )
        .await;
        assert_eq!(
            recorder.calls.lock().unwrap().as_slice(),
            expected,
            "{refusal:?}"
        );
        match refusal {
            None => assert_eq!(result.unwrap().2.owner_epoch, 8),
            Some("funding") => assert_eq!(
                result.unwrap_err(),
                PhaseBError::RetryAfter(Duration::from_secs(1))
            ),
            Some("replay" | "live" | "placement") => {
                assert_eq!(result.unwrap_err(), PhaseBError::CustodyLost)
            }
            _ => assert_eq!(result.unwrap_err(), PhaseBError::Fatal),
        }
    }
}
