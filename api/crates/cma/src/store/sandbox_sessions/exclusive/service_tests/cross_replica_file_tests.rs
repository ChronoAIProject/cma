//! A normal owner request on either replica reads the same admitted native home.
use super::*;
use axum::{body::Body, http::Request};
use layer2_core::{
    resource_access::ResourceAccessService, sandbox::agent_filesystem::AgentFileService, Caller,
};
use layer3_adapter::{wire::ResponseFrame, AgentFileListRequest, SandboxAdapter};
use tower::ServiceExt;

pub(super) async fn assign(
    State(state): State<Arc<ReceiverState>>,
    ws: WebSocketUpgrade,
) -> Response {
    use layer3_adapter::runtime_bootstrap::{RuntimeBootstrapReceipt, RuntimeBootstrapRequest};

    ws.protocols(["v5.channel.k8s.io"])
        .on_upgrade(move |mut socket| async move {
            let mut input = Vec::new();
            while let Some(Ok(Message::Binary(frame))) = socket.recv().await {
                if frame.as_ref() == [255, 0] {
                    break;
                }
                assert_eq!(frame[0], 0);
                input.extend_from_slice(&frame[1..]);
            }
            let request: RuntimeBootstrapRequest = serde_json::from_slice(&input).unwrap();
            assert_eq!(request.pod_uid, "pod-uid");
            let receipt = RuntimeBootstrapReceipt::for_request(&request).unwrap();
            if state.assignments.fetch_add(1, Ordering::SeqCst) == 0 {
                state.assigned.set(receipt.clone()).unwrap();
            } else {
                assert!(
                    state.assigned.get() == Some(&receipt),
                    "conflicting bootstrap"
                );
                state.replay_started.notify_one();
                state.reply_to_replay.notified().await;
            }
            let mut stdout = vec![1];
            stdout.extend(serde_json::to_vec(&receipt).unwrap());
            socket.send(Message::Binary(stdout.into())).await.unwrap();
            let mut status = vec![3];
            status.extend(
                serde_json::to_vec(&json!({"apiVersion":"v1","kind":"Status","status":"Success"}))
                    .unwrap(),
            );
            socket.send(Message::Binary(status.into())).await.unwrap();
        })
}

pub(super) fn list_marker(request: &AgentFileListRequest) -> ResponseFrame {
    assert!(request.owner_access);
    assert_eq!(request.boot_id, BOOT);
    assert_eq!(request.runtime_generation, 1);
    assert_eq!(request.path, "cma/desktop");
    ResponseFrame::ListAgentFiles(
        serde_json::from_value(json!({
            "path": request.path,
            "entries": [{"path":"cma/desktop/marker.txt", "name":"marker.txt", "kind":"file",
                "size_bytes":3, "sha256":null, "hidden":false}]
        }))
        .unwrap(),
    )
}

const MARKER_PATH: &str = "cma/desktop/marker.txt";
const MARKER_BYTES: &str = "abc";
const MARKER_DIGEST: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

pub(super) fn read_marker(
    request: &layer3_adapter::AgentFileReadRequest,
    changed: bool,
) -> ResponseFrame {
    use base64::Engine as _;
    assert!(request.owner_access);
    assert_eq!(request.runtime_generation, 1);
    assert_eq!(request.path, MARKER_PATH);
    assert!(
        request.max_bytes == MARKER_BYTES.len() as u64
            || request.max_bytes == layer3_adapter::MAX_AGENT_FILE_BYTES
    );
    let bytes = if changed { "xyz" } else { MARKER_BYTES };
    ResponseFrame::ReadAgentFile(layer3_adapter::AgentFileReadReceipt {
        path: request.path.clone(),
        size_bytes: MARKER_BYTES.len() as u64,
        sha256: layer2_core::document_artifacts::digest(bytes.as_bytes()),
        content_base64: base64::engine::general_purpose::STANDARD.encode(bytes),
    })
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
async fn delivered_file_reads_from_both_replicas() {
    use crate::agent_manager::relay::tests::{acquire, cluster, public_routes};
    use layer2_core::{
        agent_ownership::OwnershipStore,
        document_artifacts::{
            memory::{MemoryDocumentBlobs, MemoryDocuments},
            DocumentService,
        },
        sandbox::{
            answer_deliverables::{DeliverableReference, DeliverableResource},
            lifecycle::{ActiveOpLease, MajorOpKind},
            store::{AgentLogStore, AgentStore},
            AgentLogKind, AgentReadService, AgentStatus, SandboxStatus,
        },
    };
    use mongodb::bson::{doc, serialize_to_document, DateTime};
    let services = Services::new(true).await;
    let stores = [&services.stores.left, &services.stores.right];
    let mut sandbox = stores[0]
        .get_sandbox(&services.stores.request.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let revision = sandbox.revision;
    sandbox.revision += 1;
    let native = NativeReceiver::start(&mut sandbox).await;
    stores[0]
        .save_sandbox(revision, sandbox.clone())
        .await
        .unwrap();
    let binding = crate::sandbox::runtime_attachment::retained_runtime_request(
        &sandbox,
        sandbox.runtime.as_ref().unwrap(),
        "fixture",
    )
    .unwrap();
    let adopter = native.replica().0;
    adopter.adopt_runtime(&binding).await.unwrap().unwrap();
    let peer = native.replica().0;
    assert!(peer.runtime_status(&binding.handle).await.is_err());
    let agent = &services.agents[0];
    let (ownership, members) = cluster(2).await;
    ownership.set_parent(agent.clone(), sandbox.id.clone());
    let (holder, authority) = acquire(&ownership, &members, agent).await;
    let other = 1 - holder;
    let resource = DeliverableResource::LiveFile {
        path: MARKER_PATH.into(),
    };
    let reference = DeliverableReference {
        agent_id: agent.clone(),
        resource: resource.clone(),
        name: "marker.txt".into(),
        media_type: "application/octet-stream".into(),
        size_bytes: MARKER_BYTES.len() as u64,
        sha256: MARKER_DIGEST.into(),
    };
    let mut answer = None;
    for kind in [
        AgentLogKind::TurnStarted {
            turn_sequence: 2,
            origin_key: None,
            model: None,
        },
        AgentLogKind::OwnerMessage {
            content: "Read the report".into(),
        },
        AgentLogKind::AgentMessage {
            content: reference.marker().unwrap(),
        },
        AgentLogKind::TurnCompleted { turn_sequence: 2 },
    ] {
        let is_answer = matches!(kind, AgentLogKind::AgentMessage { .. });
        let entry = stores[0]
            .append_agent_log(agent, layer2_core::now_rfc3339(), kind)
            .await
            .unwrap();
        if is_answer {
            answer = Some(entry.seq);
        }
    }
    let path = format!(
        "/api/v1/agents/{agent}/answers/event:{}/deliverables/{}",
        answer.unwrap(),
        reference.id().unwrap()
    );
    let turn_sequence = stores[0]
        .get_agent(agent)
        .await
        .unwrap()
        .unwrap()
        .conversation
        .last_seq
        + 1;
    stores[holder]
        .append_agent_log(
            agent,
            layer2_core::now_rfc3339(),
            AgentLogKind::TurnStarted {
                turn_sequence,
                origin_key: None,
                model: None,
            },
        )
        .await
        .unwrap();
    let mut running = stores[holder].get_agent(agent).await.unwrap().unwrap();
    let revision = running.revision;
    running.revision += 1;
    running.status = AgentStatus::Working;
    running.conversation.active_turn = Some(turn_sequence);
    stores[holder]
        .save_agent(revision, running.clone())
        .await
        .unwrap();
    let router = |replica: usize, adapter: Arc<layer3_adapter::codex::CodexAdapter>| {
        let store = Arc::new(stores[replica].clone());
        let access = Arc::new(ResourceAccessService::new(
            store.clone(),
            Arc::new(fixture::NoOrganizations),
        ));
        let reads = AgentReadService::new(store.clone(), Arc::new(fixture::Resources))
            .with_resource_access(access.clone());
        let documents = DocumentService::new(
            Arc::new(MemoryDocuments::default()),
            Arc::new(MemoryDocumentBlobs::default()),
        );
        let routes = layer1_public::rest::answer_deliverables_router(
            crate::composition::deliverables(store, "fixture", reads, access, documents, adapter),
        );
        public_routes(&members[replica].relay, routes)
    };
    let owner = &services.caller;
    let file_reads = || native.state.file_reads.load(Ordering::SeqCst);
    let owner_router = router(holder, adopter);
    let peer_router = router(other, peer);
    let download = format!("{path}/download");
    for (replica, app) in [&owner_router, &peer_router].into_iter().enumerate() {
        let (status, body) = deliverable_request(app, owner, "GET", &download, Body::empty()).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "replica {replica}: {}",
            String::from_utf8_lossy(&body)
        );
        assert_eq!(body.as_ref(), MARKER_BYTES.as_bytes());
    }

    let verify = format!("{path}?verify=true");
    let cold_peer = native.replica().0;
    assert!(cold_peer.runtime_status(&binding.handle).await.is_err());
    let verify_peer = router(other, cold_peer);
    for (replica, app) in [&owner_router, &verify_peer].into_iter().enumerate() {
        let (status, body) = deliverable_request(app, owner, "GET", &verify, Body::empty()).await;
        assert_eq!(status, StatusCode::OK, "verify on replica {replica}");
        let reading: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            reading["item"]["status"], "ready",
            "verify on replica {replica}: {reading}"
        );
    }

    let reads_before_describe = file_reads();
    // The reference request also works as the first file read on a fresh peer.
    let cold_router = router(other, native.replica().0);
    let describe = format!("/api/v1/agents/{agent}/deliverable-references");
    let (status, body) = deliverable_request(
        &cold_router,
        owner,
        "POST",
        &describe,
        Body::from(serde_json::to_vec(&resource).unwrap()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let description: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(description["reference"]["sha256"], MARKER_DIGEST);
    let reads_after_describe = file_reads();

    assert_eq!(
        ownership.owner(agent).await.unwrap().unwrap().token,
        authority.token
    );
    let unchanged_agent = stores[other].get_agent(agent).await.unwrap().unwrap();
    assert_eq!(unchanged_agent.revision, running.revision);
    assert_eq!(unchanged_agent.status, AgentStatus::Working);
    assert_eq!(
        unchanged_agent.conversation.active_turn,
        Some(turn_sequence)
    );
    let unchanged_sandbox = stores[other]
        .get_sandbox(&sandbox.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(unchanged_sandbox.revision, sandbox.revision);
    assert_eq!(unchanged_sandbox.status, SandboxStatus::Active);
    assert!(unchanged_sandbox.runtime == sandbox.runtime);

    let withdrawn = Caller::new(owner.subject.clone(), layer2_core::Authorization::new([]));
    let (status, _) =
        deliverable_request(&peer_router, &withdrawn, "GET", &download, Body::empty()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(file_reads(), reads_after_describe);
    native.state.file_changed.store(true, Ordering::SeqCst);
    let (status, _) =
        deliverable_request(&peer_router, owner, "GET", &download, Body::empty()).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, body) =
        deliverable_request(&peer_router, owner, "GET", &verify, Body::empty()).await;
    assert_eq!(status, StatusCode::OK);
    let reading: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(reading["item"]["status"], "changed");
    native.state.file_changed.store(false, Ordering::SeqCst);

    let reads_before_boot_change = file_reads();
    assert_eq!(reads_before_boot_change, 8);
    eprintln!(
        "Runtime file reads after downloads and verification: {reads_before_describe}, after reference creation: {reads_after_describe}, after changed-content checks: {reads_before_boot_change}"
    );
    *native.state.boot_id.lock().unwrap() = "cccccccccccccccccccccccccccccccc";
    let (status, _) =
        deliverable_request(&peer_router, owner, "GET", &download, Body::empty()).await;
    assert!(!status.is_success(), "the bound boot changed");
    assert_eq!(file_reads(), reads_before_boot_change);
    *native.state.boot_id.lock().unwrap() = BOOT;

    let at = layer2_core::now_rfc3339();
    let at_ms = DateTime::parse_rfc3339_str(&at).unwrap().timestamp_millis();
    let worker = "fixture-lifecycle-worker";
    let pause = ActiveOpLease::successor(
        sandbox.operation_lease(),
        "fixture-pause".into(),
        MajorOpKind::PauseSandbox,
        worker.into(),
        at_ms,
    )
    .unwrap();
    for lifecycle in [
        SandboxStatus::Pausing,
        SandboxStatus::Paused,
        SandboxStatus::Retiring,
    ] {
        let revision = sandbox.revision;
        match lifecycle {
            SandboxStatus::Pausing => sandbox.begin_pause(at.clone(), None, pause.clone()),
            SandboxStatus::Paused => {
                sandbox.complete_lifecycle_runtime_suspension(worker, pause.op_fence, at.clone())
            }
            SandboxStatus::Retiring => {
                let retirement = ActiveOpLease::successor(
                    sandbox.operation_lease(),
                    "fixture-retire".into(),
                    MajorOpKind::RetireSandbox,
                    worker.into(),
                    at_ms,
                )
                .unwrap();
                sandbox.begin_retirement(at.clone(), retirement)
            }
            _ => unreachable!(),
        }
        .unwrap();

        let mut fields = crate::store::sandboxes::sandbox_replacement_fields(&sandbox).unwrap();
        fields.insert(
            "op_lease",
            serialize_to_document(sandbox.operation_lease().unwrap()).unwrap(),
        );
        let update = stores[holder]
            .sandboxes
            .update_one(
                doc! { "_id": sandbox.id.as_str(), "revision": i64::try_from(revision).unwrap() },
                doc! { "$set": fields },
            )
            .await
            .unwrap();
        assert_eq!(update.matched_count, 1);
        assert_eq!(
            stores[other].get_sandbox(&sandbox.id).await.unwrap(),
            Some(sandbox.clone())
        );
        let (status, _) =
            deliverable_request(&peer_router, owner, "GET", &download, Body::empty()).await;
        assert!(
            !status.is_success(),
            "served a file while Sandbox was {lifecycle:?}"
        );
    }
    assert_eq!(file_reads(), reads_before_boot_change);
    assert_eq!(native.state.assignments.load(Ordering::SeqCst), 1);
    services.stores.db.drop().await.unwrap();
}

async fn deliverable_request(
    router: &Router,
    caller: &Caller,
    method: &str,
    path: &str,
    body: Body,
) -> (StatusCode, axum::body::Bytes) {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .extension(layer1_public::AuthenticatedSubject(caller.subject.clone()))
        .extension(caller.authorization.clone())
        .body(body)
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    (
        status,
        axum::body::to_bytes(response.into_body(), 8192)
            .await
            .unwrap(),
    )
}

async fn list(
    router: &Router,
    caller: &Caller,
    agent: &layer2_core::AgentId,
) -> (StatusCode, Value) {
    use layer2_core::resource_access::{
        CallerContext, CredentialContext, CredentialSource, ResourceActor,
    };

    let context = CallerContext {
        caller: caller.clone(),
        credential_source: CredentialSource::Retained,
        credential: CredentialContext {
            issuer: "https://identity.test".into(),
            subject: caller.subject.clone(),
            credential_id: "fixture-files".into(),
        },
        actor: ResourceActor::Api {
            subject: caller.subject.clone(),
            delegation_id: None,
        },
        memberships: vec![],
    };
    let request = Request::builder()
        .uri(format!(
            "/api/v1/agents/{agent}/files/tree?path=cma%2Fdesktop"
        ))
        .extension(layer1_public::AuthenticatedSubject(caller.subject.clone()))
        .extension(caller.authorization.clone())
        .extension(context)
        .body(Body::empty())
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 8192)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

async fn list_from_peer(adopter: usize, replay: bool) {
    let services = Services::new(true).await;
    let stores = [services.stores.left.clone(), services.stores.right.clone()];
    let id = &services.stores.request.sandbox_id;
    let mut sandbox = stores[adopter].get_sandbox(id).await.unwrap().unwrap();
    let rev = sandbox.revision;
    sandbox.revision += 1;
    let native = NativeReceiver::start(&mut sandbox).await;
    let replicas = [native.replica(), native.replica()];
    stores[adopter]
        .save_sandbox(rev, sandbox.clone())
        .await
        .unwrap();
    let adoption = crate::sandbox::runtime_attachment::retained_runtime_request(
        &sandbox,
        sandbox.runtime.as_ref().unwrap(),
        "fixture",
    )
    .unwrap();
    let observed = replicas[adopter]
        .0
        .adopt_runtime(&adoption)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(observed.handle, adoption.handle);
    assert_eq!(native.state.assignments.load(Ordering::SeqCst), 1);

    let routers = std::array::from_fn::<_, 2, _>(|n| {
        let store = Arc::new(stores[n].clone());
        let adapter = replicas[n].0.clone();
        let service = AgentFileService::new(
            Arc::new(ResourceAccessService::new(
                store.clone(),
                Arc::new(fixture::NoOrganizations),
            )),
            adapter.clone(),
        )
        .with_runtime_hydrator(
            crate::sandbox::runtime_attachment::RuntimeHydrator::shared(adapter, "fixture", store),
        );
        layer1_public::rest::agent_filesystem_router(service)
    });
    let agent = &services.agents[0];
    let peer = 1 - adopter;
    if replay {
        let bootless = crate::sandbox::runtime_attachment::hydrate_bound_runtime(
            replicas[peer].0.as_ref(),
            "fixture",
            &stores[peer],
            &sandbox,
            sandbox.runtime.as_ref().unwrap(),
            false,
        );
        bootless.await.unwrap();
        assert!(
            replicas[peer]
                .0
                .runtime_status(&adoption.handle)
                .await
                .is_err(),
            "bootless takeover supplied a native assignment"
        );
        let pending = replicas[peer].0.adopt_runtime(&adoption);
        let during = async {
            native.state.replay_started.notified().await;
            let response = list(&routers[peer], &services.caller, agent).await;
            native.state.reply_to_replay.notify_one();
            response
        };
        let (observed, (status, body)) =
            tokio::time::timeout(std::time::Duration::from_secs(15), async {
                tokio::join!(pending, during)
            })
            .await
            .expect("held bootstrap replay and authorized Files must finish");
        assert_eq!(observed.unwrap().unwrap().handle, adoption.handle);
        assert_eq!(
            status,
            StatusCode::OK,
            "a retained boot answers during identical bootstrap replay: {body}"
        );
        assert_eq!(body["entries"][0]["name"], "marker.txt");
    }
    for n in [adopter, 1 - adopter, adopter, 1 - adopter] {
        let (status, body) = list(&routers[n], &services.caller, agent).await;
        assert_eq!(status, StatusCode::OK, "authorized Files must list the retained marker on replica {n}, adopter {adopter}: {body}");
        assert_eq!(body["entries"][0]["path"], "cma/desktop/marker.txt");
    }
    assert_eq!(
        native.state.assignments.load(Ordering::SeqCst),
        1 + usize::from(replay),
        "a peer must retain the existing boot"
    );
    let stranger = Caller::new(
        layer2_core::SubjectId::new("other-owner"),
        services.caller.authorization.clone(),
    );
    assert!(matches!(
        list(&routers[1 - adopter], &stranger, agent).await.0,
        StatusCode::NOT_FOUND | StatusCode::FORBIDDEN
    ));
    // The stored assignment still names the admitted boot when the receiver restarts.
    *native.state.boot_id.lock().unwrap() = "cccccccccccccccccccccccccccccccc";
    let dispatched = native.state.file_lists.load(Ordering::SeqCst);
    for (n, router) in routers.iter().enumerate() {
        let (status, _) = list(router, &services.caller, agent).await;
        assert!(
            !status.is_success(),
            "replica {n} served Files on the wrong boot"
        );
        assert_eq!(
            native.state.file_lists.load(Ordering::SeqCst),
            dispatched,
            "replica {n} dispatched Files to the wrong boot"
        );
    }
    assert_eq!(
        native.state.file_lists.load(Ordering::SeqCst),
        4 + usize::from(replay),
        "stale or unauthorized Files requests reached the receiver"
    );
    services.stores.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
async fn retained_files_list_after_left_replica_adoption() {
    list_from_peer(0, false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
async fn retained_files_list_after_right_replica_adoption() {
    list_from_peer(1, false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
async fn retained_files_during_acknowledgement_of_same_bootstrap_on_cold_peer() {
    list_from_peer(0, true).await;
}
