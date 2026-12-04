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
