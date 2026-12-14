//! Fenced browser status on a member that did not admit the native runtime.
use super::*;
use crate::agent_manager::relay::tests::{acquire, cluster};
use layer3_adapter::{
    owner_control::{OwnerControlRoute, OwnerControlRouter},
    owner_protocol::{OwnerConfirmation, TransportOwner, OWNER_HEADER},
    wire::{RequestFrame, ResponseFrame},
    AgentSlot, BrowserObservation, BrowserOperation, BrowserReceipt, BrowserRequest, BrowserState,
    SandboxAdapter,
};
use std::sync::Mutex;

#[derive(Default)]
pub(super) struct ControlWitness {
    challenge: Mutex<Option<(TransportOwner, String)>>,
    confirmed: Mutex<Option<TransportOwner>>,
    deliveries: AtomicUsize,
}

impl ControlWitness {
    pub(super) fn ownership(&self, head: &str, body: &[u8]) -> Option<Value> {
        let path = head.lines().next().unwrap();
        if path.ends_with("/challenge HTTP/1.1") {
            let nonce = uuid::Uuid::new_v4().to_string();
            let owner: TransportOwner = serde_json::from_slice(body).unwrap();
            owner.validate().unwrap();
            *self.challenge.lock().unwrap() = Some((owner, nonce.clone()));
            return Some(json!({"protocol":1,"nonce":nonce,"valid_for_ms":10000}));
        }
        if path.ends_with("/confirm HTTP/1.1") {
            let confirmation: OwnerConfirmation = serde_json::from_slice(body).unwrap();
            assert_eq!(
                self.challenge.lock().unwrap().take(),
                Some((confirmation.owner.clone(), confirmation.nonce))
            );
            *self.confirmed.lock().unwrap() = Some(confirmation.owner.clone());
            return Some(json!({"protocol":1,"owner":confirmation.owner}));
        }
        None
    }

    pub(super) fn browser(&self, head: &str, request: BrowserRequest) -> ResponseFrame {
        let token = head
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.eq_ignore_ascii_case(OWNER_HEADER))
            .unwrap()
            .1;
        let owner = TransportOwner::from_header(token.trim()).unwrap();
        assert_eq!(self.confirmed.lock().unwrap().as_ref(), Some(&owner));
        assert_eq!(owner.agent_id, request.agent_id.as_str());
        assert_eq!(request.operation, BrowserOperation::Status);
        assert_eq!(request.boot_id, BOOT);
        assert_eq!(request.runtime_generation, 1);
        self.deliveries.fetch_add(1, Ordering::SeqCst);
        ResponseFrame::Browser(BrowserReceipt {
            agent_id: request.agent_id,
            boot_id: request.boot_id,
            observation: BrowserObservation::idle(BrowserState::Ready),
        })
    }
}

async fn signed_browser_status(prebind_owner: bool) {
    let services = Services::new(true).await;
    let store = Arc::new(services.stores.left.clone());
    let id = &services.stores.request.sandbox_id;
    let agent = &services.agents[0];
    let mut sandbox = store.get_sandbox(id).await.unwrap().unwrap();
    let revision = sandbox.revision;
    sandbox.revision += 1;
    let native = NativeReceiver::start(&mut sandbox).await;
    store.save_sandbox(revision, sandbox.clone()).await.unwrap();
    let runtime = sandbox.runtime.as_ref().unwrap();
    let handle = RuntimeHandle::new(&runtime.runtime_id);
    let (ownership, members) = cluster(2).await;
    ownership.set_parent(agent.clone(), id.clone());
    let (owner, authority) = acquire(&ownership, &members, agent).await;
    let peer = 1 - owner;
    let replicas = [native.replica(), native.replica()];
    let adoption =
        crate::sandbox::runtime_attachment::retained_runtime_request(&sandbox, runtime, "fixture")
            .unwrap();
    replicas[peer]
        .0
        .adopt_runtime(&adoption)
        .await
        .unwrap()
        .unwrap();
    let frame = BrowserRequest {
        agent_id: AgentSlot::new(agent.to_string()),
        sandbox_id: id.to_string(),
        runtime_generation: runtime.provision_generation.unwrap(),
        boot_id: BOOT.into(),
        operation: BrowserOperation::Status,
        observer: None,
        context_id: None,
    };
    let request = RequestFrame::Browser(frame.clone());
    for (member, (adapter, transport)) in members.iter().zip(&replicas) {
        let hydrator = crate::sandbox::runtime_attachment::RuntimeHydrator::shared(
            adapter.clone(),
            "fixture",
            store.clone(),
        );
        member.relay.install_controls(
            store.clone(),
            hydrator,
            vec![(OwnerControlRoute::new("native"), transport.clone())],
        );
    }
    let witness = &native.state.controls;
    let cold = authority
        .run(replicas[owner].1.exchange(&handle, request.clone()))
        .await
        .unwrap();
    assert!(
        matches!(&cold, Err(layer3_adapter::AdapterError::Rejected(reason)) if reason == "native Agent receiver identity is incomplete"),
        "{cold:?}"
    );
    assert!(witness.challenge.lock().unwrap().is_none());
    assert!(witness.confirmed.lock().unwrap().is_none());
    assert_eq!(witness.deliveries.load(Ordering::SeqCst), 0);
    if prebind_owner {
        crate::sandbox::runtime_attachment::hydrate_bound_runtime(
            replicas[owner].0.as_ref(),
            "fixture",
            store.as_ref(),
            &sandbox,
            runtime,
            true,
        )
        .await
        .unwrap();
    }
    let relay = &members[peer].relay;
    assert!(relay
        .route("native", &RuntimeHandle::new("other"), &request)
        .await
        .unwrap()
        .is_err());
    assert!(relay
        .route("unregistered", &handle, &request)
        .await
        .unwrap()
        .is_err());
    assert_eq!(witness.deliveries.load(Ordering::SeqCst), 0);

    let result = relay.route("native", &handle, &request).await.unwrap();
    assert_eq!(
        result.expect("signed remote owner must serve the retained native boot"),
        ResponseFrame::Browser(BrowserReceipt {
            agent_id: frame.agent_id,
            boot_id: frame.boot_id,
            observation: BrowserObservation::idle(BrowserState::Ready),
        })
    );
    let confirmed = witness.confirmed.lock().unwrap().clone().unwrap();
    assert_eq!(confirmed.agent_id, agent.as_str());
    assert_eq!(confirmed.instance_id, authority.token.instance_id);
    assert_eq!(confirmed.epoch, authority.token.epoch);
    assert_eq!(witness.deliveries.load(Ordering::SeqCst), 1);
    if !prebind_owner {
        *native.state.boot_id.lock().unwrap() = "cccccccccccccccccccccccccccccccc";
        assert!(relay
            .route("native", &handle, &request)
            .await
            .unwrap()
            .is_err());
        assert_eq!(
            witness.deliveries.load(Ordering::SeqCst),
            1,
            "a replaced boot received the control"
        );
    }
    assert_eq!(native.state.assignments.load(Ordering::SeqCst), 1);
    services.stores.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
async fn signed_control_on_verified_owner_delivers_one_fenced_browser_status() {
    signed_browser_status(true).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
async fn signed_control_on_cold_owner_verifies_existing_boot_before_delivery() {
    signed_browser_status(false).await;
}
