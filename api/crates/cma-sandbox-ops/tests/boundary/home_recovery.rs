use std::sync::Mutex;

use cma_operation_runner::fenced_timeout::{
    Confirmed, OperationContext, OperationResource, QuiescenceTarget,
};
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::SandboxStatus,
};
use cma_sandbox_ops::worker::lifecycle::{
    home_recovery, home_recovery_rules::*, support::RetainedEffectError,
};
use layer2_core::sandbox::{
    RetainedReopenAccepted, RetainedReopenProof, RetainedReopenReceipt, Sandbox,
    SandboxHomeRecovery, SandboxStoreError, TypedFailure,
};
use layer3_adapter::{
    AdapterCapabilities, AdapterError, AgentOpenRequest, ConversationChannel, ConversationUpdate,
    ResourceReading, Result, RetainedStartupPolicyPredecessor, RuntimeAdoptionRequest,
    RuntimeHandle, RuntimeInspection, RuntimeLifecycle, RuntimeObservation,
    RuntimeProvisionRequest, RuntimeStatus, RuntimeTransitionAction, RuntimeTransitionPermit,
    SandboxAdapter, SandboxSpec,
};

#[test]
fn retained_home_rules_cover_identity_edges() {
    assert!(revive_home_authority(
        SandboxStatus::Reviving,
        "id",
        "id",
        7,
        7,
        7,
        false
    ));
    assert!(!revive_home_authority(
        SandboxStatus::Paused,
        "id",
        "id",
        7,
        7,
        7,
        false
    ));
    assert!(!revive_home_authority(
        SandboxStatus::Reviving,
        "id",
        "other",
        7,
        7,
        7,
        false
    ));
    assert!(!revive_home_authority(
        SandboxStatus::Reviving,
        "id",
        "id",
        7,
        8,
        8,
        false
    ));
    assert!(!revive_home_authority(
        SandboxStatus::Reviving,
        "id",
        "id",
        7,
        7,
        8,
        false
    ));
    assert!(!revive_home_authority(
        SandboxStatus::Reviving,
        "id",
        "id",
        7,
        7,
        7,
        true
    ));
    assert!(matches!(
        retained_transition_action(true, Some(31)),
        RetainedTransitionAction::Replay(31)
    ));
    assert!(matches!(
        retained_transition_action(false, Some(32)),
        RetainedTransitionAction::Replay(32)
    ));
    assert!(matches!(
        retained_transition_action::<u32>(true, None),
        RetainedTransitionAction::Resume
    ));
    assert!(matches!(
        retained_transition_action::<u32>(false, None),
        RetainedTransitionAction::Suspend
    ));
    assert!(matches!(
        retained_scope_read(true, 7, 8),
        RetainedScopeRead::Resume(7)
    ));
    assert!(matches!(
        retained_scope_read(false, 7, 8),
        RetainedScopeRead::Suspend(8)
    ));
    let target = QuiescenceTarget::Allocation {
        allocation_id: "allocation".into(),
        claim: None,
        controller: None,
    };
    let wrong = QuiescenceTarget::RetainedRuntime {
        runtime_id: "allocation".into(),
        boot_id: "boot".into(),
        home_identity: "home".into(),
    };
    assert!(revive_receiver_eligible(
        MajorOpKind::ReviveSandbox,
        OpExecPhase::Executing,
        &target
    ));
    assert!(!revive_receiver_eligible(
        MajorOpKind::ReviveSandbox,
        OpExecPhase::Executing,
        &wrong
    ));
    assert!(!revive_receiver_eligible(
        MajorOpKind::ReviveSandbox,
        OpExecPhase::FencingRollback,
        &target
    ));
    assert!(!revive_receiver_eligible(
        MajorOpKind::PauseSandbox,
        OpExecPhase::Executing,
        &target
    ));
    assert!(revive_receiver_receipt("op", "op", Some("old"), "new"));
    assert!(revive_receiver_receipt("op", "op", None, "new"));
    assert!(!revive_receiver_receipt("op", "other", None, "new"));
    assert!(!revive_receiver_receipt("op", "op", Some("new"), "new"));
    assert!(revive_receiver_binding(
        "runtime",
        7,
        "boot",
        "runtime",
        Some(7),
        Some("boot")
    ));
    assert!(!revive_receiver_binding(
        "runtime",
        7,
        "boot",
        "other",
        Some(7),
        Some("boot")
    ));
    assert!(!revive_receiver_binding(
        "runtime",
        7,
        "boot",
        "runtime",
        Some(8),
        Some("boot")
    ));
    assert!(!revive_receiver_binding(
        "runtime",
        7,
        "boot",
        "runtime",
        Some(7),
        None
    ));
    assert!(!revive_receiver_binding(
        "runtime",
        7,
        "boot",
        "runtime",
        Some(7),
        Some("new")
    ));
}

struct Provider {
    status: RuntimeStatus,
    calls: Mutex<Vec<&'static str>>,
    inspect_foreign: bool,
    include_inline_status: bool,
}

impl Provider {
    fn record(&self, event: &'static str) {
        self.calls.lock().unwrap().push(event);
    }
}

#[async_trait::async_trait]
impl SandboxAdapter for Provider {
    fn capabilities(&self) -> AdapterCapabilities {
        AdapterCapabilities::default()
    }

    async fn provision(&self, _: &SandboxSpec) -> Result<RuntimeHandle> {
        panic!("retained Home never provisions")
    }

    async fn reconnect_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &AgentOpenRequest,
        _: layer3_adapter::RetainedAgentSettings,
        _: &str,
        _: tokio::sync::mpsc::Sender<ConversationUpdate>,
    ) -> Result<ConversationChannel> {
        panic!("retained Home does not reconnect an Agent here")
    }

    async fn resources(&self, _: &RuntimeHandle) -> Result<ResourceReading> {
        panic!("retained Home does not read resources")
    }

    async fn teardown(&self, _: &RuntimeHandle) -> Result<()> {
        panic!("retained Home does not release the runtime")
    }

    async fn prepare_runtime_transition(
        &self,
        request: &RuntimeAdoptionRequest,
        key: &str,
        action: RuntimeTransitionAction,
    ) -> Result<RuntimeTransitionPermit> {
        self.record("prepare");
        Ok(RuntimeTransitionPermit {
            runtime: request.handle.clone(),
            generation: request.generation,
            controller_uid: "controller".into(),
            resource_version: "41".into(),
            operation_id: key.into(),
            action,
        })
    }

    async fn resume_runtime_with_permit(
        &self,
        previous: &RuntimeAdoptionRequest,
        launch: &RuntimeProvisionRequest,
        permit: &RuntimeTransitionPermit,
    ) -> Result<RuntimeHandle> {
        assert_eq!(permit.runtime, previous.handle);
        assert_eq!(launch.generation, 2);
        assert_eq!(previous.spec.runtime_image.as_deref(), Some("image-v1"));
        assert_eq!(launch.spec.runtime_image.as_deref(), Some("image-v1"));
        assert_eq!(launch.funded_until, Some(90));
        self.record("resume");
        Ok(previous.handle.clone())
    }

    async fn inspect_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> Result<Option<RuntimeInspection>> {
        assert_eq!(request.handle.as_str(), "runtime-old");
        assert_eq!(request.generation, 2);
        self.record("inspect");
        Ok(Some(RuntimeInspection {
            observation: RuntimeObservation {
                sandbox_id: self.status.sandbox_id.clone(),
                generation: if self.inspect_foreign { 1 } else { 2 },
                handle: request.handle.clone(),
                image_sha256: String::new(),
                spec_fingerprint: String::new(),
                runtime_contract: String::new(),
                lifecycle: RuntimeLifecycle {
                    state: "Running".into(),
                    reason: None,
                },
            },
            status: self.include_inline_status.then(|| self.status.clone()),
        }))
    }

    async fn runtime_status(&self, handle: &RuntimeHandle) -> Result<RuntimeStatus> {
        assert_eq!(handle.as_str(), "runtime-old");
        self.record("status");
        Ok(self.status.clone())
    }
}

fn setup() -> (Sandbox, OperationContext, Provider) {
    let (mut sandbox, mut status) = super::runtime_authority_fixture();
    let lease = serde_json::from_value(serde_json::json!({
        "op_id": "revive", "op_kind": "revive_sandbox", "op_fence": 7,
        "owner_member": "member", "lease_until_ms": 100, "deadline_at_ms": 150, "phase": "executing",
    })).unwrap();
    let ctx = OperationContext {
        sandbox_id: sandbox.id.clone(),
        resource: OperationResource::Sandbox,
        lease,
        owner_epoch: 2,
        runtime_generation: 2,
        attempt: 0,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: "allocation".into(),
            claim: None,
            controller: None,
        },
    };
    sandbox.status = SandboxStatus::Reviving;
    sandbox.hydrate_operation_lease(Some(ctx.lease.clone()));
    sandbox.lifecycle.runtime_generation_high_water = 2;
    sandbox.lifecycle.suspended_runtime = sandbox.runtime.take().map(Box::new);
    sandbox.lifecycle.home_recovery = Some(Box::new(SandboxHomeRecovery {
        home_identity: status.home_identity.clone(),
        source_generation: 1,
        resume_pause: None,
    }));
    status.boot_id = "b".repeat(32);
    status.generation = 2;
    (
        sandbox,
        ctx,
        Provider {
            status,
            calls: Mutex::new(Vec::new()),
            inspect_foreign: false,
            include_inline_status: false,
        },
    )
}

fn stopped(version: &str) -> RetainedStartupPolicyPredecessor {
    RetainedStartupPolicyPredecessor {
        uid: "controller".into(),
        resource_version: version.into(),
        request_sha256: "request".into(),
        home_identity: "home".into(),
        image: "image-v1".into(),
        generation: 1,
        journal_recovery: false,
    }
}

#[tokio::test]
async fn transition_permit_keeps_scope_order() {
    let (sandbox, ctx, adapter) = setup();
    let source = cma_sandbox_ops::runtime_attachment::retained_runtime_request(
        &sandbox,
        sandbox.retained_runtime_binding().unwrap(),
        "fixture",
    )
    .unwrap();
    let adapter = &adapter;
    let ctx = &ctx;
    for (version, expected_calls) in [
        (
            "41",
            &[
                "placement",
                "replay",
                "stopped",
                "prepare",
                "placement",
                "store",
            ][..],
        ),
        ("42", &["placement", "replay", "stopped", "prepare"][..]),
    ] {
        adapter.calls.lock().unwrap().clear();
        let observed = home_recovery::retained_transition_permit(
            adapter,
            ctx,
            &source,
            RuntimeTransitionAction::Resume,
            "revive.resume",
            || {
                adapter.record("placement");
                Ok(())
            },
            || {
                adapter.record("replay");
                Ok(None)
            },
            || {
                adapter.record("stopped");
                Ok(Some(stopped(version)))
            },
            |proposed| async move {
                adapter.record("store");
                let proposed = proposed.expect("the fresh Store write uses the prepared permit");
                assert_eq!(proposed.resource_version, "41");
                assert_eq!(
                    proposed.operation_id,
                    ctx.keys()
                        .supervisor_operation_key("revive.resume")
                        .as_str()
                );
                Ok(Confirmed::Applied(Some(proposed)))
            },
        )
        .await;
        assert_eq!(*adapter.calls.lock().unwrap(), expected_calls);
        if version == "41" {
            let original = observed.unwrap();
            adapter.calls.lock().unwrap().clear();
            let readback = &original;
            let replayed = home_recovery::retained_transition_permit(
                adapter,
                ctx,
                &source,
                RuntimeTransitionAction::Resume,
                "revive.resume",
                || {
                    adapter.record("placement");
                    Ok(())
                },
                || {
                    adapter.record("replay");
                    Ok(Some(original.clone()))
                },
                || panic!("replay never reads stopped evidence"),
                |proposed| async move {
                    adapter.record("store");
                    assert!(proposed.is_none());
                    Ok(Confirmed::Replayed(Some(readback.clone())))
                },
            )
            .await
            .unwrap();
            assert_eq!(replayed, original);
            assert_eq!(
                *adapter.calls.lock().unwrap(),
                ["placement", "replay", "store"]
            );
            let wrong = RuntimeTransitionPermit {
                resource_version: "42".into(),
                ..original.clone()
            };
            assert!(!home_recovery::provider_replay_authorized(
                &original,
                Ok(Some(wrong)),
                || panic!("foreign permit cannot check placement")
            )
            .unwrap());
            assert!(home_recovery::provider_replay_authorized(
                &original,
                Ok(Some(original.clone())),
                || Ok(true)
            )
            .unwrap());
        } else {
            assert!(
                matches!(observed, Err(RetainedEffectError::Adapter(AdapterError::Rejected(message)))
              if message == "Op 7 retained provider revision changed before Resume admission")
            );
        }
    }
}

#[tokio::test]
async fn revive_provider_preserves_original_effect_order() {
    for (foreign, inline, calls) in [
        (false, false, &["inspect", "status"][..]),
        (false, true, &["inspect"][..]),
        (true, false, &["inspect"][..]),
    ] {
        let (sandbox, ctx, mut adapter) = setup();
        assert!(sandbox.profile.content.runtime_image.is_none());
        adapter.inspect_foreign = foreign;
        adapter.include_inline_status = inline;
        let adapter = &adapter;
        let result = home_recovery::resume_retained_sandbox(
            "fixture",
            &ctx,
            &sandbox,
            "image-v1",
            2,
            Some(90),
            |source, successor| async move {
                assert_eq!(
                    source.previous().spec.runtime_image.as_deref(),
                    Some("image-v1")
                );
                assert_eq!(successor.spec.runtime_image.as_deref(), Some("image-v1"));
                let dispatch = ("runtime-old".into(), "b".repeat(32));
                let observed = source
                    .inspect_dispatched(adapter, &successor, &dispatch)
                    .await?;
                source.verify_successor(Some(&dispatch), observed)
            },
        )
        .await;
        assert_eq!(*adapter.calls.lock().unwrap(), calls);
        if foreign {
            assert!(
                matches!(result, Err(RetainedEffectError::Adapter(AdapterError::Rejected(message))) if message == "retained runtime identity changed")
            );
        } else {
            assert_eq!(result.unwrap().1.boot_id, "b".repeat(32));
        }
    }
    let (sandbox, ctx, adapter) = setup();
    let adapter = &adapter;
    let result = home_recovery::resume_retained_sandbox(
        "fixture",
        &ctx,
        &sandbox,
        "image-v1",
        2,
        Some(90),
        |source, successor| async move {
            let permit = adapter
                .prepare_runtime_transition(
                    source.previous(),
                    "fixture-key",
                    RuntimeTransitionAction::Resume,
                )
                .await?;
            let launch = source.prepare_resume(successor);
            let observed = source.resume(adapter, launch, permit).await?;
            source.verify_successor(None, observed)
        },
    )
    .await
    .unwrap();
    assert_eq!(result.0.as_str(), "runtime-old");
    assert_eq!(
        *adapter.calls.lock().unwrap(),
        ["prepare", "resume", "status"]
    );
}

#[tokio::test]
async fn receiver_qualification_reserves_then_reads_then_binds() {
    for (foreign, expected_calls) in [
        (
            false,
            &["receipt", "sandbox", "reserve", "status", "bind"][..],
        ),
        (true, &["receipt"][..]),
    ] {
        let (mut sandbox, ctx, adapter) = setup();
        let original = sandbox.retained_runtime_binding().unwrap().clone();
        let mut live = original.clone();
        live.provision_generation = Some(2);
        live.boot_id = Some(adapter.status.boot_id.clone());
        sandbox.runtime = Some(live);
        let receipt = RetainedReopenReceipt {
            version: 1,
            owner: sandbox.owner.clone(),
            sandbox_id: sandbox.id.clone(),
            expected_revision: sandbox.revision,
            key_sha256: String::new(),
            snapshot_sha256: String::new(),
            result_sha256: String::new(),
            original_failure: TypedFailure {
                class: "fixture".into(),
                detail: String::new(),
            },
            proof: RetainedReopenProof {
                expected_runtime: original,
                observed_boot: adapter.status.boot_id.clone(),
                home_identity: adapter.status.home_identity.clone(),
                provider_plan: serde_json::json!({}),
                provider_plan_sha256: String::new(),
                histories: vec![],
            },
            accepted: RetainedReopenAccepted {
                operation_id: if foreign { "foreign" } else { &ctx.lease.op_id }.into(),
                revision: sandbox.revision,
                accepted_at: "2026-09-05T00:00:00Z".into(),
            },
        };
        let revision = sandbox.revision;
        let result = home_recovery::qualify_retained_receiver(
            &adapter,
            &ctx,
            async {
                adapter.record("receipt");
                Ok(Some(receipt))
            },
            async {
                adapter.record("sandbox");
                Ok(Some(sandbox))
            },
            |target| {
                adapter.record("reserve");
                assert_eq!(target.revision, revision);
                assert_eq!(target.runtime_id, "runtime-old");
                assert_eq!(target.generation, 2);
                assert_eq!(target.home_identity, adapter.status.home_identity);
                std::future::ready(Ok(31))
            },
            |reservation, handle, status| {
                adapter.record("bind");
                assert_eq!(reservation, 31);
                assert_eq!(handle.as_str(), "runtime-old");
                assert_eq!(status.boot_id, adapter.status.boot_id);
                let mut bound = ctx.clone();
                bound.owner_epoch += 1;
                std::future::ready(Ok(bound))
            },
        )
        .await
        .unwrap();
        assert_eq!(result.owner_epoch, if foreign { 2 } else { 3 });
        assert_eq!(*adapter.calls.lock().unwrap(), expected_calls);
    }
    let (_, mut ctx, adapter) = setup();
    ctx.lease.phase = OpExecPhase::FencingRollback;
    let result = home_recovery::qualify_retained_receiver(
        &adapter,
        &ctx,
        async { panic!("fencing must skip the receipt read") },
        async { panic!("fencing must skip the Sandbox read") },
        |_| std::future::ready(Err::<(), _>(SandboxStoreError::Conflict)),
        |(), _, _| std::future::ready(Err(SandboxStoreError::Conflict)),
    )
    .await
    .unwrap();
    assert_eq!(result, ctx);
}
