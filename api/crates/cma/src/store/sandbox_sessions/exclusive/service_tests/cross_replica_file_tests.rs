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
