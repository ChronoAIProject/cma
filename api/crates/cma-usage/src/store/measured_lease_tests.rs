use super::*;

fn stream() -> MeasuredStream {
    MeasuredStream {
        id: "00000000-0000-4000-f000-000000000001".into(),
        source_stream: "00000000-0000-4000-0000-000000000002".into(),
        source_epoch: "00000000-0000-4000-8000-000000000003".into(),
        namespace: "s/é".into(),
        owner: "subject".into(),
        owner_issuer: "issuer".into(),
        sandbox_id: "sandbox".into(),
        capture_start: 120,
        tracking_started_at: 61,
        next_minute: 240,
        replay_minute: 180,
        sequence: 0,
        previous_digest: None,
        replay_turn: false,
    }
}

#[test]
fn measured_lease_preserves_exact_claim_and_fence() {
    let stream = stream();
    let key = "stream/732fc3a9/00000000-0000-4000-0000-000000000002";
    let id = doc! {"measured_usage_v1":key};
    let holder_type = doc! {"$eq":[{"$type":"$lease_holder"},"string"]};
    let generation_type = doc! {"$in":[{"$type":"$lease_generation"},["int","long"]]};
    let deadline_type = doc! {"$eq":[{"$type":"$lease_until"},"date"]};
    let expires = doc! {"$lte":["$lease_until","$$NOW"]};
    let active = doc! {"$gt":["$lease_until","$$NOW"]};
    let generation = doc! {"$add":["$lease_generation",1_i64]};

    let (claim, update) = claim_write(key, Some("$fixture-member"));
    assert_eq!(
        claim,
        doc! {
            "_id":&id,
            "lease_generation":{"$gte":0_i64,"$lt":9_223_372_036_854_775_807_i64},
            "$expr":{"$and":[&holder_type,&generation_type,&deadline_type,expires]},
        }
    );
    assert_eq!(
        update,
        vec![doc! {"$set":{
            "lease_holder":{"$literal":"$fixture-member"},"lease_generation":&generation,
            "lease_started_at":"$$NOW","lease_until":{"$add":["$$NOW",120_000_i64]},
        }}]
    );
    let (offline, update) = claim_write(key, None);
    assert_eq!(offline, claim);
    assert_eq!(
        update,
        vec![doc! {"$set":{
            "lease_holder":{"$toString":&generation},"lease_generation":generation,
            "lease_started_at":"$$NOW","lease_until":{"$add":["$$NOW",120_000_i64]},
        }}]
    );

    let filter = doc! {
        "_id":id,"lease_holder":"$fixture-member","lease_generation":7_i64,
        "$expr":{"$and":[holder_type,generation_type,deadline_type,active]},
    };
    let lease = MeasuredLease {
        stream,
        holder: "$fixture-member".into(),
        generation: 7,
        now: 1,
    };
    assert_eq!(active_filter(&lease), filter);
    assert_eq!(
        release_write(),
        doc! {"$set":{"lease_until":DateTime::from_millis(0)}}
    );
    let (fence, update) = fence_write(&lease, mongodb::bson::serialize_to_bson(&lease.stream).unwrap());
    let mut expected = filter;
    expected.insert("record", doc! {
        "id":"00000000-0000-4000-f000-000000000001",
        "source_stream":"00000000-0000-4000-0000-000000000002",
        "source_epoch":"00000000-0000-4000-8000-000000000003",
        "namespace":"s/é","owner":"subject","owner_issuer":"issuer","sandbox_id":"sandbox",
        "capture_start":120_i64,"tracking_started_at":61_i64,"next_minute":240_i64,"replay_minute":180_i64,
        "replay_turn":false,"sequence":0_i64,"previous_digest":mongodb::bson::Bson::Null,
    });
    assert_eq!(fence, expected);
    assert_eq!(update, doc! {"$inc":{"publication_fence":1_i64}});

    assert!(measured_lease_scope(key, "stream/732fc3a9/"));
    assert!(!measured_lease_scope(key, "stream/732fc3aa/"));
    assert_eq!(measured_lease_seconds(-1000), None);
    assert_eq!(measured_lease_seconds(-999), Some(0));
    assert_eq!(measured_lease_seconds(1_999), Some(1));
    assert_eq!(
        measured_lease_seconds(i64::MAX),
        Some(9_223_372_036_854_775)
    );
    assert!(!measured_lease_fenced(0));
    assert!(measured_lease_fenced(1));
    assert!(!measured_lease_fenced(2));
}
