use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
async fn ready_agent_file_reads_survive_owner_admission_closing() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let admin = Client::with_uri_str(&uri).await.unwrap();
    let name = format!("cma_file_handoff_{}", uuid::Uuid::new_v4().simple());
    let db = admin.database(&name);
    let agent = resources(&admin, &name).await;
    let replicas = [
        Replica::bind(&uri, &db, &agent, 0, None).await,
        Replica::bind(&uri, &db, &agent, 1, None).await,
    ];
    let membership = replicas[0]
        .instance
        .coordinator
        .store
        .membership()
        .await
        .unwrap();
    let selected = &candidates(&agent.id, &membership, None).unwrap()[0].instance_id;
    let owner_index = replicas
        .iter()
        .position(|replica| replica.instance.coordinator.instance_id == *selected)
        .unwrap();
    let owner = &replicas[owner_index];
    let peer = &replicas[1 - owner_index];
    let authority = owner
        .instance
        .coordinator
        .acquire(&agent.id)
        .await
        .unwrap()
        .unwrap();

    assert_reads(&reads(peer, &agent.id, "before").await);
    assert_eq!(owner.runtime.reads.load(SeqCst), 3);
    assert_eq!(peer.runtime.reads.load(SeqCst), 0);
    let authority = withdrawal::revoke_admitted_read(owner, peer, &agent.id, authority).await;
    owner.instance.coordinator.stop_admission();
    assert!(!owner.instance.coordinator.is_ready());
    assert_eq!(
        peer.instance
            .relay
            .destination(&agent.id)
            .await
            .unwrap()
            .token,
        authority.token
    );
    let during = reads(peer, &agent.id, "while_owner_drains").await;
    assert_reads(&during);
    peer.relay_log.assert_correlated(
        &owner.relay_log,
        "read",
        "peer_owner_handoff",
        StatusCode::OK,
    );
    assert_eq!(peer.runtime.reads.load(SeqCst), 4);
    assert_eq!(owner.runtime.reads.load(SeqCst), 4);
    assert_eq!(owner.probe.requests.load(SeqCst), 7);
    assert_eq!(peer.probe.requests.load(SeqCst), 0);
    assert_eq!(
        peer.instance
            .relay
            .destination(&agent.id)
            .await
            .unwrap()
            .token,
        authority.token
    );

    let make_request = |method, suffix: &str| {
        client().request(
            method,
            format!(
                "{}/api/v1/agents/{}/files{suffix}",
                peer.instance.address, agent.id
            ),
        )
    };
    let head = make_request(Method::HEAD, "/download")
        .query(&[("path", FILE_PATH)])
        .send()
        .await
        .unwrap();
    assert_eq!(head.status(), StatusCode::OK);
    assert!(!head.headers().contains_key(file_read::HANDOFF_HEADER));
    assert!(head.bytes().await.unwrap().is_empty());
    assert_eq!(peer.runtime.reads.load(SeqCst), 5);

    *owner.probe.mode.lock().unwrap() = PeerReply::Legacy;
    for method in [Method::GET, Method::HEAD] {
        let legacy = make_request(method.clone(), "/download")
            .query(&[("path", FILE_PATH)])
            .send()
            .await
            .unwrap();
        assert_eq!(legacy.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(legacy.headers()["retry-after"], "1");
        if method == Method::GET {
            assert_eq!(
                legacy.json::<Value>().await.unwrap()["code"],
                "agent_owner_unavailable"
            );
        } else {
            assert!(legacy.bytes().await.unwrap().is_empty());
        }
    }
    *owner.probe.mode.lock().unwrap() = PeerReply::Busy;
    let busy = make_request(Method::GET, "/tree")
        .query(&[("path", "cma")])
        .send()
        .await
        .unwrap();
    assert_eq!(busy.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(busy.headers()["retry-after"], "7");
    *owner.probe.mode.lock().unwrap() = PeerReply::DependencyUnavailable;
    let unrelated = make_request(Method::GET, "/download")
        .query(&[("path", FILE_PATH)])
        .send()
        .await
        .unwrap();
    assert_eq!(unrelated.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        unrelated.json::<Value>().await.unwrap()["code"],
        "file_unavailable"
    );
    *owner.probe.mode.lock().unwrap() = PeerReply::UncertainWrite;
    let write = make_request(Method::POST, "").send().await.unwrap();
    assert_eq!(write.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(!write.headers().contains_key(file_read::HANDOFF_HEADER));
    assert_eq!(owner.probe.writes.load(SeqCst), 1);
    assert_eq!(owner.probe.requests.load(SeqCst), 13);
    assert_eq!(peer.runtime.reads.load(SeqCst), 5);

    *owner.probe.mode.lock().unwrap() = PeerReply::Production;
    peer.runtime.unavailable.store(true, SeqCst);
    let cold_binding = make_request(Method::GET, "/download")
        .query(&[("path", FILE_PATH)])
        .send()
        .await
        .unwrap();
    assert_eq!(cold_binding.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        cold_binding.json::<Value>().await.unwrap()["code"],
        "file_unavailable"
    );
    peer.runtime.unavailable.store(false, SeqCst);

    let store = MongoSandboxStore::open(&admin, &name).await.unwrap();
    let original = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    peer.runtime.pause_next.store(true, SeqCst);
    let request = make_request(Method::GET, "/download")
        .query(&[("path", FILE_PATH)])
        .send();
    let change_binding = async {
        tokio::time::timeout(Duration::from_secs(2), peer.runtime.entered.notified())
            .await
            .unwrap();
        let mut replacement = original.clone();
        replacement.revision += 1;
        let binding = replacement.runtime.as_mut().unwrap();
        binding.runtime_id = "replacement-file-handoff-runtime".into();
        binding.boot_id = Some("b".repeat(32));
        store
            .save_sandbox(original.revision, replacement)
            .await
            .unwrap();
        peer.runtime.resume.notify_one();
    };
    let (response, ()) = tokio::join!(request, change_binding);
    let response = response.unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_ne!(response.bytes().await.unwrap().as_ref(), FILE_BYTES);
    let mut restored_fixture = original;
    restored_fixture.revision += 2;
    store
        .save_sandbox(restored_fixture.revision - 1, restored_fixture)
        .await
        .unwrap();

    withdrawal::close_outer_admission(owner, peer, &agent.id, &authority).await;
    owner.instance.coordinator.begin_drain().await;
    owner
        .instance
        .coordinator
        .handoff(&authority, authority.revoke_transports())
        .await
        .unwrap();
    let successor = peer
        .instance
        .coordinator
        .acquire(&agent.id)
        .await
        .unwrap()
        .unwrap();
    assert!(successor.token.epoch > authority.token.epoch);
    assert_reads(&reads(peer, &agent.id, "after").await);
    drop(replicas);
    db.drop().await.unwrap();
}
