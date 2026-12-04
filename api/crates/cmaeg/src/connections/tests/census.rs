use super::*;
use crate::connections::OwnerCensus;

#[tokio::test]
async fn the_owner_census_counts_every_connection_and_channel_record_in_any_state() {
    let fixture = Fixture::new().await;
    let service = fixture.service();
    let store = fixture.store();
    // A pending connection the ordinary listing omits.
    let pending = connection("alice", false);
    store.save_connection(&pending, None).await.unwrap();
    // A ready connection already bound to its channel record.
    let mut bound = connection("alice", false);
    bound.status = Status::Ready;
    bound.channel_record = Some(uuid::Uuid::new_v4().to_string());
    store.save_connection(&bound, None).await.unwrap();
    retain_bound_channel(&fixture, &bound, Some(&bound.id));
    // A channel record the owner holds that no connection references.
    let mut detached = connection("alice", false);
    detached.channel_record = Some(uuid::Uuid::new_v4().to_string());
    retain_bound_channel(&fixture, &detached, None);
    // Another owner's connection and channel.
    let mut foreign = connection("bob", false);
    foreign.status = Status::Ready;
    foreign.channel_record = Some(uuid::Uuid::new_v4().to_string());
    store.save_connection(&foreign, None).await.unwrap();
    retain_bound_channel(&fixture, &foreign, Some(&foreign.id));
    // The ordinary listing shows none of alice's surviving records.
    let (listed, _) = service.list(&owner("alice", false), None).await.unwrap();
    assert!(listed.is_empty());
    let census = |subject: &'static str| {
        let service = service.clone();
        async move { service.owner_census(&owner(subject, false)).await }
    };
    assert_eq!(
        census("alice").await.unwrap(),
        OwnerCensus {
            connections: 2,
            channels: 2,
            complete: true
        }
    );
    assert_eq!(
        census("bob").await.unwrap(),
        OwnerCensus {
            connections: 1,
            channels: 1,
            complete: true
        }
    );
    assert_eq!(
        census("carol").await.unwrap(),
        OwnerCensus {
            connections: 0,
            channels: 0,
            complete: true
        }
    );
    // A failed channel read is an error, never a smaller count.
    fixture.peer.fail_channel_list.store(true, Ordering::SeqCst);
    assert!(matches!(census("alice").await, Err(Error::Unavailable)));
}

#[tokio::test]
async fn the_owner_census_route_is_owner_scoped_and_versioned() {
    let fixture = Fixture::new().await;
    let service = fixture.service();
    let mut pending = connection("alice", false);
    pending.status = Status::AwaitingPlatform;
    fixture
        .store()
        .save_connection(&pending, None)
        .await
        .unwrap();
    let response = crate::http::connections::census(State(service), owner("alice", false)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), 4096)
        .await
        .unwrap();
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        value,
        json!({"connections": 1, "channels": 0, "complete": true})
    );
}

#[tokio::test]
async fn the_owner_census_refuses_inconsistent_listed_connection_bodies() {
    let fixture = Fixture::new().await;
    let service = fixture.service();
    let store = fixture.store();
    let mut written = connection("alice", false);
    written.channel_record = Some(uuid::Uuid::new_v4().to_string());
    let id = written.id.clone();
    store.save_connection(&written, None).await.unwrap();
    let claim = index_id("platform-bot", &["telegram", "fixture-bot"]);
    store
        .save(
            &claim,
            "alice",
            &Stored::BotClaim(BotClaim {
                owner: "alice".into(),
                connection_id: id.clone(),
                released: false,
            }),
            None,
        )
        .await
        .unwrap();
    assert_eq!(
        service
            .owner_census(&owner("alice", false))
            .await
            .unwrap()
            .connections,
        2
    );

    let mut foreign = written.clone();
    foreign.owner = "bob".into();
    let mut wrong_id = written.clone();
    wrong_id.id = uuid::Uuid::new_v4().to_string();
    let records = fixture.records().connections();
    let id_key = cmaeg_core::ids::RecordId::new(&id).unwrap();
    let mut missing_tag = serde_json::to_value(Stored::Connection(Box::new(written))).unwrap();
    missing_tag.as_object_mut().unwrap().remove("record_kind");
    let cases = [
        serde_json::to_value(Stored::Connection(Box::new(foreign))).unwrap(),
        serde_json::to_value(Stored::Connection(Box::new(wrong_id))).unwrap(),
        missing_tag,
    ];
    let mut version = 1;
    for payload in cases {
        let bytes = serde_json::to_vec(&payload).unwrap();
        let sealed = cmaeg_core::seal::seal_connection(&fixture.keys, &id, &bytes).unwrap();
        version = records
            .put(&id_key, "alice", &sealed, Some(version))
            .await
            .unwrap();
        assert!(matches!(
            service.owner_census(&owner("alice", false)).await,
            Err(Error::Unavailable)
        ));
    }
}

#[tokio::test]
async fn the_owner_census_counts_a_discord_source_lease_from_its_writer() {
    let fixture = Fixture::new().await;
    let service = fixture.service();
    let id = crate::discord::journal_fixture::write_source_lease_for_census(
        fixture.records(),
        fixture.keys.clone(),
        "alice",
    )
    .await;
    assert_eq!(
        service.owner_census(&owner("alice", false)).await.unwrap(),
        OwnerCensus {
            connections: 1,
            channels: 0,
            complete: true
        },
    );

    let records = fixture.records().connections();
    let original = records
        .get(records.record_url(&id).unwrap().as_str())
        .await
        .unwrap();
    let payload = open_connection(&fixture.keys, &id, &original.blob)
        .unwrap()
        .payload;
    let wrong_id = uuid::Uuid::new_v4().to_string();
    let sealed = cmaeg_core::seal::seal_connection(&fixture.keys, &wrong_id, &payload).unwrap();
    records
        .put(
            &cmaeg_core::ids::RecordId::new(wrong_id).unwrap(),
            "alice",
            &sealed,
            None,
        )
        .await
        .unwrap();
    assert!(matches!(
        service.owner_census(&owner("alice", false)).await,
        Err(Error::Unavailable)
    ));
}
