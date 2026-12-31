use super::*;

#[test]
fn numbered_refusal_rejects_corrupt_prior_park() {
    let key = observation_key("agt_fixture", "op_fixture", 1, 1).unwrap();
    let valid = doc! {
        "id": &key, "version": 1_i64, "operation": "op_fixture",
        "fence": 1_i64, "originating_fence": 1_i64, "generation": 1_i64,
        "binding": {"runtime_id": "fixture", "runtime_version": "fixture",
            "bound_at": "2026-01-01T00:00:00Z"},
    };
    assert!(prior_park("agt_fixture", &doc! {}).unwrap().is_none());
    let row = doc! {FIELD: &valid};
    let (previous, flags) = prior_park("agt_fixture", &row).unwrap().unwrap();
    assert_eq!(previous, &valid);
    assert!(!flags.retry_claimed);

    let mut mistyped_flags = valid;
    mistyped_flags.insert("retry_claimed", "false");
    for value in [
        Bson::String("invalid park".into()),
        Bson::Document(mistyped_flags),
    ] {
        let row = doc! {FIELD: value};
        assert!(matches!(
            prior_park("agt_fixture", &row),
            Err(SandboxStoreError::Corrupt(_))
        ));
    }
}

#[test]
fn inspection_observation_replays_and_a_successor_has_a_distinct_key() {
    let old = observation_key("agent", "startup", 1, 1).unwrap();
    assert!(uuid::Uuid::parse_str(&old).is_ok());
    assert_eq!(observation_key("agent", "startup", 1, 1).unwrap(), old);
    assert_ne!(observation_key("agent", "startup", 1, 2).unwrap(), old);
    assert_ne!(observation_key("agent", "control", 2, 1).unwrap(), old);
    assert_eq!(
        next_observation_generation(Some(&doc! {"id": old})).unwrap(),
        1
    );
    assert_eq!(
        next_observation_generation(Some(&doc! {"generation": 1_i64})).unwrap(),
        2
    );
    assert!(next_observation_generation(Some(&doc! {"generation": i64::MAX})).is_err());
}

#[test]
fn the_active_park_filter_keeps_its_stored_query() {
    let marker = "$runtime_inspection_park_v1";
    let fence = "$runtime_inspection_park_v1.connection.settled_fence";
    let active = doc! {"$and": [
        {"$eq": [format!("{marker}.version"), 1_i64]},
        {"$eq": [{"$type": format!("{marker}.id")}, "string"]},
        {"$or": [
            {"$and": [
                {"$eq": [{"$type": format!("{marker}.operation")}, "string"]},
                {"$eq": [format!("{marker}.operation"), "$op_lease.op_id"]},
                {"$eq": [format!("{marker}.fence"), "$op_lease.op_fence"]},
            ]},
            {"$and": [
                {"$eq": [{"$type": format!("{marker}.connection")}, "object"]},
                {"$eq": [format!("{marker}.connection.conversation_id"),
                    "$record.conversation.conversation_id"]},
                {"$eq": [format!("{marker}.connection.runtime_generation"),
                    "$record.conversation.runtime_generation"]},
                {"$eq": [{"$type": fence}, "long"]},
                {"$cond": [
                    {"$eq": [{"$type": "$op_lease"}, "object"]},
                    {"$and": [
                        {"$eq": [{"$size": {"$objectToArray": "$op_lease"}}, 1_i32]},
                        {"$in": [{"$type": "$op_lease.op_fence"}, ["int", "long"]]},
                        {"$gt": [fence, 0_i64]},
                        {"$eq": ["$op_lease.op_fence", fence]},
                    ]},
                    {"$and": [
                        {"$in": [{"$type": "$op_lease"}, ["missing", "null"]]},
                        {"$eq": [fence, 0_i64]},
                    ]},
                ]},
            ]},
        ]},
        {"$ne": [format!("{marker}.retry"), true]},
        {"$ne": [format!("{marker}.inspection_confirmed"), true]},
        {"$or": [
            {"$ne": [{"$type": format!("{marker}.probe_at")}, "date"]},
            {"$gt": [format!("{marker}.probe_at"), "$$NOW"]},
        ]},
    ]};
    let stages = |selected: Document| {
        vec![
            doc! {"$lookup": {
                "from": "sandboxes", "localField": "record.sandbox_id", "foreignField": "_id",
                "let": {"active": &active, "owner": "$owner", "binding": format!("{marker}.binding")},
                "pipeline": [
                    {"$match": {"$expr": {"$and": ["$$active", {"$and": [
                        {"$eq": ["$owner", "$$owner"]},
                        {"$eq": ["$record.runtime", "$$binding"]},
                    ]}]}}},
                    {"$project": {"_id": 1}}
                ],
                "as": "__inspection_park_parent",
            }},
            doc! {"$match": {"$expr": selected}},
            doc! {"$unset": "__inspection_park_parent"},
        ]
    };
    let parked = doc! {"$gt": [{"$size": "$__inspection_park_parent"}, 0]};
    assert_eq!(filter(true, true), stages(parked.clone()));
    assert_eq!(filter(true, false), stages(doc! {"$not": [parked]}));
    assert!(filter(false, true).is_empty() && filter(false, false).is_empty());
}

#[test]
fn a_failed_read_keeps_its_text() {
    assert!(matches!(
        unavailable("driver text"),
        SandboxStoreError::Unavailable(kept) if kept == "driver text"
    ));
}

#[test]
fn an_operator_line_names_only_the_digest() {
    assert_eq!(
        agent_hash(&AgentId("abc".into())),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}
