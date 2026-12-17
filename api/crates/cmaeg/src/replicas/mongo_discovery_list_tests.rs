use super::Fixture;
use crate::records::{
    mongo::{MongoRecords, ReplicaKind, ReplicaProjection, ReplicaWrite},
    DiscoveryHead, RecordClient, RecordHead, RecordKind,
};
use mongodb::{
    bson::{doc, DateTime, Document},
    event::{command::CommandEvent, EventHandler},
};
use std::sync::{Arc, Mutex};

#[tokio::test]
#[ignore = "requires authenticated disposable Mongo replica set"]
async fn projected_list_and_discovery_match_heads_classify_replicas_and_omit_blobs() {
    let fixture = Fixture::new().await;
    let commands = Arc::new(Mutex::new(Vec::<Document>::new()));
    let observed = commands.clone();
    let handler = EventHandler::callback(move |event: CommandEvent| {
        if let CommandEvent::Started(started) = event {
            if started.command_name == "find" {
                observed.lock().unwrap().push(started.command);
            }
        }
    });
    let runtime = fixture.client_with_handler("runtime", Some(handler)).await;
    let mongo = MongoRecords::open(runtime.database(&fixture.database))
        .await
        .unwrap();
    let deployment = "a".repeat(64);
    let now = DateTime::now().timestamp_millis() / 1000;
    let expiry = now + 3600;
    let large_blob = vec![b'x'; 32 * 1024];

    // Connection collection: ordinary non-replica records (v1, v2) + replica member/partition docs.
    let conn = mongo.for_kind(RecordKind::Connection);
    let conn_v1 = "00000000-0000-4000-8000-000000000001".to_owned();
    let conn_v2 = "00000000-0000-4000-8000-000000000002".to_owned();
    let conn_member = "00000000-0000-4000-8000-000000000003".to_owned();
    let conn_partition = "00000000-0000-4000-8000-000000000004".to_owned();
    assert_eq!(
        conn.put(&conn_v1, "owner-a", &large_blob, None)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        conn.put(&conn_v2, "owner-b", &large_blob, None)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        conn.put(&conn_v2, "owner-b", &large_blob, Some(1))
            .await
            .unwrap(),
        2
    );
    conn.replica_write(&[
        ReplicaWrite {
            id: conn_member.clone(),
            owner: "owner-a".into(),
            blob: large_blob.clone(),
            expected: None,
            expires_at: None,
            condition: None,
            guard: None,
            channel: None,
            projection: Some(ReplicaProjection {
                kind: ReplicaKind::Member,
                deployment: deployment.clone(),
                active: true,
            }),
        },
        ReplicaWrite {
            id: conn_partition.clone(),
            owner: "owner-b".into(),
            blob: large_blob.clone(),
            expected: None,
            expires_at: None,
            condition: None,
            guard: None,
            channel: None,
            projection: Some(ReplicaProjection {
                kind: ReplicaKind::Partition,
                deployment: deployment.clone(),
                active: true,
            }),
        },
    ])
    .await
    .unwrap();

    // Interaction collection: ordinary live (v1, v3), expired, + replica effect/admission docs.
    let inter = mongo.for_kind(RecordKind::Interaction);
    let inter_v1 = "00000000-0000-4000-8000-000000000011".to_owned();
    let inter_v3 = "00000000-0000-4000-8000-000000000012".to_owned();
    let inter_expired = "00000000-0000-4000-8000-000000000013".to_owned();
    let inter_effect = "00000000-0000-4000-8000-000000000014".to_owned();
    let inter_admission = "00000000-0000-4000-8000-000000000015".to_owned();
    assert_eq!(
        inter
            .put_expiring(&inter_v1, "owner-a", &large_blob, None, Some(expiry))
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        inter
            .put_expiring(&inter_v3, "owner-b", &large_blob, None, Some(expiry))
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        inter
            .put_expiring(&inter_v3, "owner-b", &large_blob, Some(1), Some(expiry))
            .await
            .unwrap(),
        2
    );
    assert_eq!(
        inter
            .put_expiring(&inter_v3, "owner-b", &large_blob, Some(2), Some(expiry))
            .await
            .unwrap(),
        3
    );
    assert_eq!(
        inter
            .put_expiring(&inter_expired, "owner-a", &large_blob, None, Some(expiry))
            .await
            .unwrap(),
        1
    );
    fixture.hold_expired_interactions().await;
    fixture
        .admin
        .database(&fixture.database)
        .collection::<Document>(crate::records::mongo::INTERACTIONS)
        .update_one(
            doc! {"_id": &inter_expired},
            doc! {"$set": {"expires_at": DateTime::from_millis(1)}},
        )
        .await
        .unwrap();
    inter
        .replica_write(&[
            ReplicaWrite {
                id: inter_effect.clone(),
                owner: "owner-a".into(),
                blob: large_blob.clone(),
                expected: None,
                expires_at: Some(expiry),
                condition: None,
                guard: None,
                channel: None,
                projection: Some(ReplicaProjection {
                    kind: ReplicaKind::Effect,
                    deployment: deployment.clone(),
                    active: true,
                }),
            },
            ReplicaWrite {
                id: inter_admission.clone(),
                owner: "owner-b".into(),
                blob: large_blob,
                expected: None,
                expires_at: Some(expiry),
                condition: None,
                guard: None,
                channel: None,
                projection: Some(ReplicaProjection {
                    kind: ReplicaKind::Admission,
                    deployment,
                    active: true,
                }),
            },
        ])
        .await
        .unwrap();

    commands.lock().unwrap().clear();

    // Verify list() and list_discovery() return identical RecordHeads and exact projections.
    let conn_list = conn.list(None, None, 100).await.unwrap();
    let conn_disc = conn.list_discovery(None, None, 100).await.unwrap();
    assert_eq!(
        conn_list,
        conn_disc
            .iter()
            .map(|entry| entry.head.clone())
            .collect::<Vec<RecordHead>>()
    );
    assert_eq!(
        conn_disc,
        vec![
            DiscoveryHead {
                head: RecordHead {
                    record_id: conn_v1.clone(),
                    owner: "owner-a".into(),
                    version: 1,
                },
                is_replica: false,
            },
            DiscoveryHead {
                head: RecordHead {
                    record_id: conn_v2.clone(),
                    owner: "owner-b".into(),
                    version: 2,
                },
                is_replica: false,
            },
            DiscoveryHead {
                head: RecordHead {
                    record_id: conn_member.clone(),
                    owner: "owner-a".into(),
                    version: 1,
                },
                is_replica: true,
            },
            DiscoveryHead {
                head: RecordHead {
                    record_id: conn_partition.clone(),
                    owner: "owner-b".into(),
                    version: 1,
                },
                is_replica: true,
            },
        ]
    );

    // Owner filter + pagination parity.
    let conn_owner_a = conn.list_discovery(Some("owner-a"), None, 1).await.unwrap();
    assert_eq!(conn_owner_a.len(), 1);
    assert_eq!(conn_owner_a[0].head.record_id, conn_v1);
    assert!(!conn_owner_a[0].is_replica);
    let conn_owner_a_next = conn
        .list_discovery(Some("owner-a"), Some(&conn_v1), 10)
        .await
        .unwrap();
    assert_eq!(conn_owner_a_next.len(), 1);
    assert_eq!(conn_owner_a_next[0].head.record_id, conn_member);
    assert!(conn_owner_a_next[0].is_replica);

    // Interactions: expired doc excluded; replica docs included in generic list() and tagged in list_discovery().
    let inter_list = inter.list(None, None, 100).await.unwrap();
    let inter_disc = inter.list_discovery(None, None, 100).await.unwrap();
    assert_eq!(
        inter_list,
        inter_disc
            .iter()
            .map(|entry| entry.head.clone())
            .collect::<Vec<RecordHead>>()
    );
    assert_eq!(
        inter_disc,
        vec![
            DiscoveryHead {
                head: RecordHead {
                    record_id: inter_v1,
                    owner: "owner-a".into(),
                    version: 1,
                },
                is_replica: false,
            },
            DiscoveryHead {
                head: RecordHead {
                    record_id: inter_v3,
                    owner: "owner-b".into(),
                    version: 3,
                },
                is_replica: false,
            },
            DiscoveryHead {
                head: RecordHead {
                    record_id: inter_effect,
                    owner: "owner-a".into(),
                    version: 1,
                },
                is_replica: true,
            },
            DiscoveryHead {
                head: RecordHead {
                    record_id: inter_admission,
                    owner: "owner-b".into(),
                    version: 1,
                },
                is_replica: true,
            },
        ]
    );

    // RecordClient::list_discovery preserves identical results through the client wrapper.
    let client = RecordClient::new("http://127.0.0.1:1", "unused-fixture")
        .unwrap()
        .with_database(mongo);
    assert_eq!(
        client
            .clone()
            .connections()
            .list_discovery(None, None, 100)
            .await
            .unwrap(),
        conn_disc
    );
    assert_eq!(
        client
            .interactions()
            .list_discovery(None, None, 100)
            .await
            .unwrap(),
        inter_disc
    );

    // Verify wire commands carry exact projections and never add unindexed version/replica filters.
    let recorded = commands.lock().unwrap().clone();
    let list_projection = doc! {"_id": 1, "owner": 1, "version": 1};
    let discovery_projection = doc! {"_id": 1, "owner": 1, "version": 1, "replica.kind": 1};
    assert!(recorded.len() >= 6);
    for cmd in &recorded {
        let projection = cmd.get_document("projection").expect("find must project");
        assert!(
            *projection == list_projection || *projection == discovery_projection,
            "unexpected projection: {projection:?}"
        );
        assert!(
            !projection.contains_key("blob"),
            "find projection must never fetch blob: {projection:?}"
        );
        if let Ok(filter) = cmd.get_document("filter") {
            assert!(
                !filter.contains_key("version") && !filter.contains_key("replica"),
                "find filter must not contain unindexed predicates: {filter:?}"
            );
        }
    }

    fixture.cleanup().await;
}
