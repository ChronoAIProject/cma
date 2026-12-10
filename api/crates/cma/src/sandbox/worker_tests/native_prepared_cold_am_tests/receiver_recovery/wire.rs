//! Production port-forward ownership transport. The server supplies only Pod and runtime replies.
use super::super::fixture::k8s_config;
use super::super::k8s_api::{K8sEndpoint, NativePoolApi, MEMBER, POD};
use axum::{
    extract::State,
    http::{StatusCode, Uri},
    routing::post,
    Json, Router,
};
use layer2_core::sandbox::Sandbox;
use layer3_adapter::{
    agent_sandbox::AgentSandboxClient,
    hosted::{HostedControlTransport, NativeRuntimeTransport, ProviderHostedControlTransport},
    owner_protocol::{TransportOwner, OWNER_PROTOCOL_VERSION, RECEIVER_LEASE_MS},
    wire::{RequestFrame, ResponseFrame},
    RuntimeHandle, RuntimeStatus,
};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Boot {
    held: std::collections::BTreeMap<
        &'static str,
        (
            tokio::sync::oneshot::Sender<()>,
            tokio::sync::oneshot::Receiver<()>,
        ),
    >,
    challenge: Option<(TransportOwner, String)>,
    status: Option<RuntimeStatus>,
    confirmed: Vec<(TransportOwner, u64)>,
}
pub(super) struct Wire {
    pub transport: ProviderHostedControlTransport,
    pub handle: RuntimeHandle,
    api: NativePoolApi,
    _endpoint: K8sEndpoint,
    boot: Arc<Mutex<Boot>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Wire {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Wire {
    pub async fn start(sandbox: &Sandbox) -> Self {
        let api = NativePoolApi::new().await;
        let boot = Arc::new(Mutex::new(Boot::default()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let router = Router::new().fallback(post(reply)).with_state(boot.clone());
        let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let endpoint = api.spawn_endpoint(address).await;
        let client =
            AgentSandboxClient::new(endpoint.kube_client(), k8s_config(), "fixture").unwrap();
        let transport = ProviderHostedControlTransport::for_agent_sandbox_with_transport(
            client,
            NativeRuntimeTransport::KubernetesPortforward,
        )
        .unwrap();
        let handle = RuntimeHandle::new(&sandbox.runtime.as_ref().unwrap().runtime_id);
        assert_eq!(handle.as_str(), "agent-sandbox:warm-member:member-uid");
        transport
            .bind_native_runtime(&handle, sandbox.id.as_str(), &"a".repeat(64))
            .await
            .unwrap();
        let wire = Self {
            transport,
            handle,
            api,
            _endpoint: endpoint,
            boot,
            task,
        };
        wire.reflect(sandbox);
        wire
    }

    pub fn hold_reply(
        &self,
        path: &'static str,
    ) -> (
        tokio::sync::oneshot::Receiver<()>,
        tokio::sync::oneshot::Sender<()>,
    ) {
        let (arrived, received) = tokio::sync::oneshot::channel();
        let (release, wait) = tokio::sync::oneshot::channel();
        assert!(self
            .boot
            .lock()
            .unwrap()
            .held
            .insert(path, (arrived, wait))
            .is_none());
        (received, release)
    }

    pub async fn bind(&self, sandbox: &Sandbox) {
        self.reflect(sandbox);
        self.transport
            .bind_native_runtime(&self.handle, sandbox.id.as_str(), &"a".repeat(64))
            .await
            .unwrap();
    }

    pub fn reflect(&self, sandbox: &Sandbox) {
        let runtime = sandbox
            .runtime
            .as_ref()
            .or(sandbox.lifecycle.suspended_runtime.as_deref())
            .unwrap();
        let generation = runtime.provision_generation.unwrap();
        let running = sandbox.runtime.is_some();
        let mut boot = self.boot.lock().unwrap();
        boot.status = running.then(|| serde_json::from_value(json!({
            "sandbox_id": sandbox.id.as_str(), "generation":generation,
            "home_identity": sandbox.lifecycle.home.as_ref().unwrap().attachment().unwrap().identity().unwrap(),
            "boot_id":runtime.boot_id.as_deref().unwrap(), "installation_ready":true,
            "credential_ready":true, "restore_pending":false,"agent_processes":1,
        })).unwrap());
        let mut api = self.api.state.lock().unwrap();
        api.rows.insert(MEMBER.into(), json!({
            "apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
            "metadata":{"name":"warm-member","namespace":"cma-test","uid":"member-uid",
                "generation":generation,"resourceVersion":generation.to_string(),
                "labels":{"cma/control-plane":"test"},
                "annotations":{"cma/sandbox":sandbox.id.as_str(),"cma/runtime-generation":generation.to_string()}},
            "spec":{"operatingMode":if running {"Running"} else {"Suspended"}},
            "status":{"conditions":[{"type":"Ready","status":if running {"True"} else {"False"},"observedGeneration":generation}]}
        }));
        if !running {
            api.rows.remove(POD);
            return;
        }
        let hash = "warm-member".bytes().fold(2_166_136_261u32, |h, b| {
            (h ^ u32::from(b)).wrapping_mul(16_777_619)
        });
        api.rows.insert(POD.into(), json!({
            "apiVersion":"v1","kind":"Pod",
            "metadata":{"name":"warm-member","namespace":"cma-test","uid":format!("pod-{generation}"),
                "labels":{"cma/control-plane":"test","agents.x-k8s.io/sandbox-name-hash":format!("{hash:08x}")},
                "ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox","name":"warm-member","uid":"member-uid","controller":true}]},
            "spec":{"containers":[{"name":"runtime"}]},
            "status":{"phase":"Running","podIP":"192.0.2.10","conditions":[{"type":"Ready","status":"True"}],
                "containerStatuses":[{"name":"runtime","image":"fixture","imageID":"fixture-image","ready":true,
                    "restartCount":0,"containerID":format!("containerd://fixture-{generation}"),"state":{"running":{}}}]}
        }));
    }

    pub fn original_pod(&self) -> Value {
        self.api.state.lock().unwrap().rows[POD].clone()
    }
    pub fn set_pod(&self, value: Value) {
        self.api
            .state
            .lock()
            .unwrap()
            .rows
            .insert(POD.into(), value);
    }
    pub fn replace_member_uid(&self) {
        self.api.state.lock().unwrap().rows.get_mut(MEMBER).unwrap()["metadata"]["uid"] =
            json!("different-member");
    }
    pub fn confirmed_boots(&self, owner: &TransportOwner) -> usize {
        self.boot
            .lock()
            .unwrap()
            .confirmed
            .iter()
            .filter_map(|(confirmed, generation)| (confirmed == owner).then_some(*generation))
            .collect::<std::collections::BTreeSet<_>>()
            .len()
    }
}

async fn reply(
    State(state): State<Arc<Mutex<Boot>>>,
    uri: Uri,
    bytes: axum::body::Bytes,
) -> (StatusCode, Json<Value>) {
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    let path = uri.path().rsplit('/').next().unwrap();
    let (reply, held) = {
        let mut boot = state.lock().unwrap();
        let reply = match path {
            "challenge" => {
                let owner: TransportOwner = serde_json::from_value(body).unwrap();
                owner.validate().unwrap();
                let nonce = uuid::Uuid::new_v4().to_string();
                boot.challenge = Some((owner, nonce.clone()));
                json!({"protocol":OWNER_PROTOCOL_VERSION,"nonce":nonce,"valid_for_ms":RECEIVER_LEASE_MS})
            }
            "confirm" => {
                let req: layer3_adapter::owner_protocol::OwnerConfirmation =
                    serde_json::from_value(body).unwrap();
                assert_eq!(boot.challenge.take(), Some((req.owner.clone(), req.nonce)));
                let generation = boot.status.as_ref().unwrap().generation;
                boot.confirmed.push((req.owner.clone(), generation));
                json!({"protocol":OWNER_PROTOCOL_VERSION,"owner":req.owner})
            }
            "revoke" => return (StatusCode::CONFLICT, Json(json!({}))),
            "control" => match serde_json::from_value::<RequestFrame>(body).unwrap() {
                RequestFrame::Resources => json!(ResponseFrame::Resources(Default::default())),
                RequestFrame::RuntimeStatus(_) => {
                    json!(ResponseFrame::RuntimeStatus(boot.status.clone().unwrap()))
                }
                other => panic!("unexpected command {:?}", other.operation()),
            },
            path => panic!("unexpected runtime path {path}"),
        };
        (reply, boot.held.remove(path))
    };
    if let Some((arrived, wait)) = held {
        let _ = arrived.send(());
        let _ = wait.await;
    }
    (StatusCode::OK, Json(reply))
}
