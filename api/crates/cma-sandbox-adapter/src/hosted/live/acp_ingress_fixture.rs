use super::super::{Mutex, Shared};
use super::*;
use crate::hosted::live::{retained_json::JsonPools, update_relay::UpdateRelay};
use crate::ingress_budget::{AllocationPlan, IngressBudget, IngressClass, IngressOwnershipPolicy};
use std::collections::HashMap;
use std::sync::{
    atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicU8, AtomicUsize},
    Arc, Mutex as StdMutex,
};

type Writes = Arc<StdMutex<Vec<SharedOwned<Message>>>>;

pub(in crate::hosted::live) struct SyntheticSocket(pub(in crate::hosted::live) Writes);

impl Stream for SyntheticSocket {
    type Item = Result<SharedOwned<Message>, crate::ingress_budget::AdmittedError>;
    fn poll_next(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Poll::Pending
    }
}

impl Sink<SharedOwned<Message>> for SyntheticSocket {
    type Error = crate::ingress_budget::AdmittedError;
    fn poll_ready(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }
    fn start_send(self: Pin<&mut Self>, frame: SharedOwned<Message>) -> Result<(), Self::Error> {
        self.0.lock().unwrap().push(frame);
        Ok(())
    }
    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }
    fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }
}

pub(in crate::hosted::live) struct Fixture {
    pub(in crate::hosted::live) bridge: super::super::Bridge,
    pub(in crate::hosted::live) policy: IngressOwnershipPolicy,
    pub(in crate::hosted::live) root: IngressBudget,
    pub(in crate::hosted::live) stream: uuid::Uuid,
    pub(in crate::hosted::live) acknowledgements: crate::runtime_output::AdmittedAckReceiver,
    pub(in crate::hosted::live) writes: Writes,
}

pub(in crate::hosted::live) fn fixture() -> Fixture {
    let root = IngressBudget::new(128 * 1024 * 1024);
    let plan = |bytes| AllocationPlan::new("bridge fixture", &[bytes]).unwrap();
    let bounds =
        crate::ingress_budget::conversation_bounds(root.capacity_bytes(), 200, plan(0), plan(0))
            .unwrap();
    let policy = IngressOwnershipPolicy::new(root.clone(), bounds).unwrap();
    build(
        root,
        policy,
        JsonPools::new(32 * 1024 * 1024, 13 * 1024 * 1024),
    )
}

pub(in crate::hosted::live) fn attached_fixture(
    root: &IngressBudget,
    process: &IngressOwnershipPolicy,
) -> Fixture {
    let attachment = process.admit_attachment().unwrap();
    build(root.clone(), attachment.into_policy(), JsonPools::process())
}

fn build(root: IngressBudget, policy: IngressOwnershipPolicy, pools: JsonPools) -> Fixture {
    use super::super::{
        output::ReliableOutput, recovery::PromptRecovery, Bridge, ConversationState,
    };
    let data = policy.budget(IngressClass::Data);
    let pools = pools.with_ownership(&policy);
    let stream = uuid::Uuid::from_u128(1);
    let writes = Arc::new(StdMutex::new(Vec::with_capacity(16)));
    let (sink, _) = admitted(Box::new(SyntheticSocket(writes.clone())), policy.clone())
        .split()
        .unwrap();
    let (sender, acknowledgements) =
        crate::RuntimeOutputReceipt::admitted_channel(policy.clone(), 128).unwrap();
    let identity_storage = super::identity::bridge_identity_storage(Some(&policy)).unwrap();
    let bridge = Bridge {
        ingress: Some(policy.clone()),
        authority: None,
        json_pools: Some(pools.clone()),
        bounded_raw_output: true,
        output_json_budget: true,
        shared_runtime_output: true,
        permission_state: Some(
            Mutex::new(
                crate::hosted::live::permission_state::PermissionState::new(Some(data.clone())).unwrap(),
                Some(&policy),
            )
            .unwrap(),
        ),
        agent_correlation_digest: "fixture".into(),
        subscription: None,
        sink: Shared::new(
            Mutex::new(sink, Some(&policy)).unwrap(),
            Some(&policy),
            "shared fixture sink",
        )
        .unwrap(),
        pending: Shared::new(
            Mutex::new(
                super::identity::PendingCalls::new(Some(&policy)).unwrap(),
                Some(&policy),
            )
            .unwrap(),
            Some(&policy),
            "shared fixture calls",
        )
        .unwrap(),
        request_namespace: "fixture".into(),
        next_id: AtomicI64::new(1),
        recovery: Mutex::new(
            PromptRecovery::new(None, Some(&policy)).unwrap(),
            Some(&policy),
        )
        .unwrap(),
        conversation: Mutex::new(ConversationState::default(), Some(&policy)).unwrap(),
        output: Some(
            Mutex::new(
                ReliableOutput::new(
                    stream,
                    AckSender::Admitted(sender),
                    true,
                    Some(pools),
                    Some(data),
                    Some(&policy),
                )
                .unwrap(),
                Some(&policy),
            )
            .unwrap(),
        ),
        blocked: Mutex::new(HashMap::new(), Some(&policy)).unwrap(),
        answered: Shared::new(
            Mutex::new(HashMap::new(), Some(&policy)).unwrap(),
            Some(&policy),
            "shared fixture answers",
        )
        .unwrap(),
        owned_prompt_waiters: Shared::new(
            AtomicUsize::new(0),
            Some(&policy),
            "shared fixture waiters",
        )
        .unwrap(),
        orphaned_prompt_response: AtomicBool::new(false),
        retired: AtomicBool::new(false),
        instructions_support: AtomicU8::new(0),

        context_refresh: None,
        context_goal: Mutex::new(None, Some(&policy)).unwrap(),
        recovering_context: AtomicU64::new(0),
        retained_history_deadline: super::super::progress::ProgressSender::new(None, Some(&policy))
            .unwrap(),
        _identity_storage: identity_storage,
    };
    Fixture {
        bridge,
        policy,
        root,
        stream,
        acknowledgements,
        writes,
    }
}

impl Fixture {
    pub(in crate::hosted::live) async fn activate(&self) {
        self.activate_as("conversation").await;
    }

    pub(in crate::hosted::live) async fn activate_as(&self, session: &str) {
        let (relay, captured) = UpdateRelay::capture_admitted(&self.policy).unwrap();
        self.bridge
            .activate_session(session.into(), &relay)
            .await
            .unwrap();
        self.bridge.activate_output(session, &relay).await.unwrap();
        assert!(captured.take().unwrap().is_none());
    }

    pub(in crate::hosted::live) fn retained(&self, value: &serde_json::Value, cursor: u64) -> Vec<u8> {
        let mut wire = self.stream.as_bytes().to_vec();
        wire.extend_from_slice(&cursor.to_be_bytes());
        wire.extend_from_slice(&serde_json::to_vec(value).unwrap());
        wire
    }
}
