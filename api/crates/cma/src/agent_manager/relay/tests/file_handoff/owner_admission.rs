use super::*;

async fn owner_and_peer() -> (Client, Database, Agent, [Replica; 2]) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let admin = Client::with_uri_str(&uri).await.unwrap();
    let name = format!("cma_file_handoff_{}", uuid::Uuid::new_v4().simple());
    let db = admin.database(&name);
    let agent = resources(&admin, &name).await;
    let mut replicas = [
        Replica::bind(&uri, &db, &agent, 0, None).await,
        Replica::bind(&uri, &db, &agent, 1, None).await,
    ];
    let selected =
        super::super::preferred_member(replicas[0].instance.coordinator.store.as_ref(), &agent.id)
            .await;
    let owner_index = replicas
        .iter()
        .position(|replica| replica.instance.coordinator.instance_id == selected)
        .unwrap();
    replicas.swap(0, owner_index);
    (admin, db, agent, replicas)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
async fn signed_file_reads_recover_when_the_receiver_has_an_older_grant() {
    use mongodb::bson::{doc, Document};
    let (_admin, db, agent, replicas) = owner_and_peer().await;
    let [owner, peer] = &replicas;
    let authority = owner
        .instance
        .coordinator
        .acquire(&agent.id)
        .await
        .unwrap()
        .unwrap();
    // Grant publication can precede the receiver observing its new epoch.
    let updated = db
        .collection::<Document>("cma_agent_manager_owners")
        .update_one(
            doc! {"_id":agent.id.as_str(), "epoch":authority.token.epoch as i64},
            doc! {"$inc":{"epoch":1_i64}},
        )
        .await
        .unwrap();
    assert_eq!(updated.modified_count, 1);
    assert_reads(&reads(peer, &agent.id, "stale_receiver").await);
    peer.relay_log.assert_correlated(
        &owner.relay_log,
        "read",
        "peer_owner_handoff",
        StatusCode::OK,
    );
    assert_eq!(owner.probe.requests.load(SeqCst), 3);
    assert_eq!(owner.runtime.reads.load(SeqCst), 0);
    assert_eq!(peer.runtime.reads.load(SeqCst), 3);
    // The public request can also reach the displaced receiver directly.
    // Its file service still revalidates the caller and exact runtime binding.
    assert_reads(&reads(owner, &agent.id, "stale_ingress").await);
    assert_eq!(owner.runtime.reads.load(SeqCst), 3);
    assert_eq!(peer.runtime.reads.load(SeqCst), 3);
    drop(replicas);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
async fn ready_agent_file_reads_survive_owner_admission_closing() {
    let (admin, db, agent, replicas) = owner_and_peer().await;
    let name = db.name().to_owned();
    let [owner, peer] = &replicas;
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
