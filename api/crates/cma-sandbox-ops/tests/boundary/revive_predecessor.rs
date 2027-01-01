use std::{collections::VecDeque, future::ready, sync::Mutex, time::Duration};

use cma_operation_runner::fenced_timeout::{
    OperationContext, OperationResource, PhaseBError, QuiescenceTarget,
};
use cma_sandbox_ops::{
    runtime_attachment::retained_runtime_request,
    worker::lifecycle::revive_predecessor::prove_stopped_without_revive_launch,
};
use layer2_core::sandbox::{Sandbox, SandboxStatus, SandboxStoreError};
use layer3_adapter::{
    AdapterCapabilities, AdapterError, AgentOpenRequest, ConversationChannel, ConversationUpdate,
    ResourceReading, Result, RetainedAgentSettings, RetainedStartupPolicyControl,
    RetainedStartupPolicyPredecessor, RetainedStartupPolicyReadback, RetainedStartupPolicyUpgrade,
    RuntimeAdoptionRequest, RuntimeHandle, RuntimeInspection, RuntimeLifecycle, RuntimeObservation,
    RuntimeProvisionRequest, RuntimeStartupPolicyObservation, RuntimeStatus,
    RuntimeTransitionAction, RuntimeTransitionPermit, SandboxAdapter, SandboxSpec,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    AlreadyStopped,
    Fallback,
    OrdinaryRevive,
    LostCustody,
    MissingBoot,
    ForeignPermit,
    OldBoot,
    ForeignStatus,
    ForeignStopped,
    VerifyFailed,
    RenewedBeforeSuspend,
    LostBeforeSuspend,
    RenewedBeforeReply,
    FailedFinalRead,
}

struct Provider {
    events: Mutex<Vec<&'static str>>,
    case: Case,
    source: RuntimeAdoptionRequest,
    permit: RuntimeTransitionPermit,
    status: RuntimeStatus,
    stopped: RetainedStartupPolicyPredecessor,
}

impl Provider {
    fn record(&self, event: &'static str) {
        self.events.lock().unwrap().push(event);
    }
}

#[async_trait::async_trait]
impl RetainedStartupPolicyControl for Provider {
    async fn inspect_retained_startup_policy(
        &self,
        source: &RuntimeAdoptionRequest,
    ) -> Result<RetainedStartupPolicyPredecessor> {
        assert_eq!(*source, self.source);
        let mut events = self.events.lock().unwrap();
        let first = !events.contains(&"inspect-stopped");
        events.push("inspect-stopped");
        if first && self.case != Case::AlreadyStopped {
            return Err(AdapterError::Unavailable("still running".into()));
        }
        Ok(self.stopped.clone())
    }

    async fn upgrade_retained_runtime_policy(
        &self,
        _: &RuntimeAdoptionRequest,
        _: &RuntimeProvisionRequest,
        _: &RetainedStartupPolicyUpgrade<'_>,
    ) -> Result<RuntimeHandle> {
        panic!("predecessor observation does not start a runtime")
    }

    async fn verify_retained_startup_policy(
        &self,
        _: &RuntimeHandle,
        _: &RetainedStartupPolicyReadback<'_>,
    ) -> Result<RuntimeStartupPolicyObservation> {
        panic!("predecessor observation reads the stopped policy")
    }
}

#[async_trait::async_trait]
impl SandboxAdapter for Provider {
    fn capabilities(&self) -> AdapterCapabilities {
        AdapterCapabilities::default()
    }

    async fn provision(&self, _: &SandboxSpec) -> Result<RuntimeHandle> {
        panic!("predecessor observation does not provision")
    }

    async fn reconnect_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &AgentOpenRequest,
        _: RetainedAgentSettings,
        _: &str,
        _: tokio::sync::mpsc::Sender<ConversationUpdate>,
    ) -> Result<ConversationChannel> {
        panic!("predecessor observation does not reconnect an Agent")
    }

    async fn resources(&self, _: &RuntimeHandle) -> Result<ResourceReading> {
        panic!("predecessor observation does not read resources")
    }

    async fn teardown(&self, _: &RuntimeHandle) -> Result<()> {
        panic!("predecessor observation does not tear down a runtime")
    }

    fn retained_startup_policy(&self) -> Option<&dyn RetainedStartupPolicyControl> {
        self.record("policy");
        Some(self)
    }

    async fn prepare_runtime_transition(
        &self,
        source: &RuntimeAdoptionRequest,
        key: &str,
        action: RuntimeTransitionAction,
    ) -> Result<RuntimeTransitionPermit> {
        assert_eq!(*source, self.source);
        assert_eq!(key, self.permit.operation_id);
        assert_eq!(action, RuntimeTransitionAction::Suspend);
        self.record("prepare");
        Ok(self.permit.clone())
    }

    async fn inspect_runtime(
        &self,
        source: &RuntimeAdoptionRequest,
    ) -> Result<Option<RuntimeInspection>> {
        assert_eq!(*source, self.source);
        self.record("inspect-running");
        Ok(Some(RuntimeInspection {
            observation: RuntimeObservation {
                sandbox_id: source.spec.sandbox_id.clone(),
                generation: source.generation,
                handle: source.handle.clone(),
                image_sha256: String::new(),
                spec_fingerprint: String::new(),
                runtime_contract: String::new(),
                lifecycle: RuntimeLifecycle {
                    state: "Running".into(),
                    reason: None,
                },
            },
            status: Some(self.status.clone()),
        }))
    }

    async fn suspend_runtime_with_permit(
        &self,
        source: &RuntimeAdoptionRequest,
        permit: &RuntimeTransitionPermit,
    ) -> Result<()> {
        assert_eq!(*source, self.source);
        assert_eq!(*permit, self.permit);
        self.record("suspend");
        Ok(())
    }

    async fn verify_suspended_runtime(&self, source: &RuntimeAdoptionRequest) -> Result<()> {
        assert_eq!(*source, self.source);
        self.record("verify-suspended");
        if self.case == Case::VerifyFailed {
            return Err(AdapterError::Unavailable("verify stop".into()));
        }
        Ok(())
    }
}

fn fixture(case: Case) -> (Sandbox, OperationContext, Provider) {
    let (mut sandbox, mut status) = super::runtime_authority_fixture();
    super::runtime_mapping::add_pool_home(&mut sandbox);
    let operation = if case == Case::OrdinaryRevive {
        "user-revive".into()
    } else {
        sandbox.runtime_loss_operation_id(sandbox.revision)
    };
    let ctx = OperationContext {
        sandbox_id: sandbox.id.clone(),
        resource: OperationResource::Sandbox,
        lease: serde_json::from_value(serde_json::json!({
            "op_id": operation, "op_kind": "revive_sandbox", "op_fence": 7,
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
    if case == Case::MissingBoot {
        sandbox.runtime.as_mut().unwrap().boot_id = None;
    }
    sandbox.status = SandboxStatus::Reviving;
    sandbox.hydrate_operation_lease(Some(ctx.lease.clone()));
    sandbox.lifecycle.runtime_generation_high_water = 2;
    sandbox.lifecycle.suspended_runtime = sandbox.runtime.take().map(Box::new);
    let binding = sandbox.retained_runtime_binding().unwrap();
    let source = retained_runtime_request(&sandbox, binding, "mapping-test").unwrap();
    let home = source.spec.home_volume.as_ref().unwrap();
    status.home_identity = home.identity().unwrap();
    status.generation = source.generation;
    if case != Case::OldBoot {
        status.boot_id = "b".repeat(32);
    }
    if case == Case::ForeignStatus {
        status.generation += 1;
    }
    let uid = &home.receipt.native_authority.as_ref().unwrap().sandbox_uid;
    let permit = RuntimeTransitionPermit {
        runtime: source.handle.clone(),
        generation: source.generation,
        controller_uid: if case == Case::ForeignPermit {
            "replaced-member".into()
        } else {
            uid.clone()
        },
        resource_version: "41".into(),
        operation_id: ctx
            .keys()
            .supervisor_operation_key("revive.suspend_predecessor")
            .as_str()
            .into(),
        action: RuntimeTransitionAction::Suspend,
    };
    let stopped = RetainedStartupPolicyPredecessor {
        uid: if case == Case::ForeignStopped {
            "replaced-member".into()
        } else {
            uid.clone()
        },
        resource_version: "42".into(),
        request_sha256: "fixture-digest".into(),
        home_identity: status.home_identity.clone(),
        image: binding.runtime_version.clone(),
        generation: source.generation,
        journal_recovery: false,
    };
    let provider = Provider {
        events: Mutex::new(Vec::new()),
        case,
        source,
        permit,
        status,
        stopped,
    };
    (sandbox, ctx, provider)
}

#[tokio::test]
async fn stopped_revive_predecessor_keeps_original_custody_and_provider_order() {
    use Case::*;

    fn require_send<T: Send>(value: T) -> T {
        value
    }

    let initial = ["read", "policy", "inspect-stopped"];
    let prepared = [&initial[..], &["current", "prepare"]].concat();
    let running = [&prepared[..], &["inspect-running"]].concat();
    let reread = [&running[..], &["read"]].concat();
    let last_custody = [&reread[..], &["current"]].concat();
    let verifying = [&last_custody[..], &["suspend", "verify-suspended"]].concat();
    let foreign_stopped = [&verifying[..], &["inspect-stopped"]].concat();
    let fallback = [
        &last_custody[..],
        &["suspend", "verify-suspended", "inspect-stopped", "read"],
    ]
    .concat();
    for (case, expected) in [
        (AlreadyStopped, [&initial[..], &["read"]].concat()),
        (Fallback, fallback.clone()),
        (OrdinaryRevive, initial.to_vec()),
        (LostCustody, [&initial[..], &["current"]].concat()),
        (MissingBoot, [&initial[..], &["current"]].concat()),
        (ForeignPermit, prepared.clone()),
        (OldBoot, running.clone()),
        (ForeignStatus, running),
        (ForeignStopped, foreign_stopped),
        (VerifyFailed, verifying),
        (RenewedBeforeSuspend, reread),
        (LostBeforeSuspend, last_custody),
        (RenewedBeforeReply, fallback.clone()),
        (FailedFinalRead, fallback),
    ] {
        let (sandbox, ctx, provider) = fixture(case);
        let mut renewed = sandbox.clone();
        let mut lease = ctx.lease.clone();
        lease.lease_until_ms += 1;
        renewed.hydrate_operation_lease(Some(lease));
        assert_ne!(sandbox, renewed);
        let exact = || Ok(Some(sandbox.clone()));
        let reads = Mutex::new(VecDeque::from(match case {
            AlreadyStopped => vec![exact(), exact()],
            Fallback => vec![exact(), exact(), exact()],
            RenewedBeforeSuspend => vec![exact(), Ok(Some(renewed))],
            LostBeforeSuspend | ForeignStopped | VerifyFailed => vec![exact(), exact()],
            RenewedBeforeReply => vec![exact(), exact(), Ok(Some(renewed))],
            FailedFinalRead => vec![
                exact(),
                exact(),
                Err(SandboxStoreError::Unavailable("final read".into())),
            ],
            _ => vec![exact()],
        }));
        let result = require_send(prove_stopped_without_revive_launch(
            &provider,
            "mapping-test",
            &ctx,
            || {
                let mut events = provider.events.lock().unwrap();
                let first = !events.contains(&"current");
                events.push("current");
                match case {
                    LostCustody => false,
                    LostBeforeSuspend => first,
                    _ => true,
                }
            },
            || {
                provider.record("read");
                ready(
                    reads
                        .lock()
                        .unwrap()
                        .pop_front()
                        .expect("unexpected Store read"),
                )
            },
        ))
        .await;
        match case {
            AlreadyStopped | Fallback => {
                assert_eq!(result.unwrap(), Some(provider.stopped.clone()))
            }
            FailedFinalRead | VerifyFailed => assert_eq!(
                result.unwrap_err(),
                PhaseBError::RetryAfter(Duration::from_secs(1))
            ),
            _ => assert!(result.unwrap().is_none()),
        }
        assert_eq!(*provider.events.lock().unwrap(), expected);
        assert!(reads.lock().unwrap().is_empty());
    }
}
