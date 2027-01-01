use super::*;

fn observation(prior: Option<Bson>) -> ConnectionRetryObservation {
    ConnectionRetryObservation {
        fence: Box::new(RetryWriteFence {
            owner: None,
            agent: doc! {"_id": "agent"},
            sandbox: doc! {"_id": "sandbox"},
            workspace: doc! {"_id": "workspace"},
            worktree: doc! {"_id": "worktree"},
        }),
        revisions: AgentRetryObservation {
            agent_revision: 1,
            command_admission_generation: 2,
            sandbox_revision: 3,
            workspace_revision: 4,
            worktree_revision: 5,
        },
        prior,
        inspection: None,
        parents_ready: true,
    }
}

fn mutation(write: &ConnectionRetryWrite) -> &Document {
    match &write.mutation {
        UpdateModifications::Document(update) => update,
        other => panic!("unexpected update {other:?}"),
    }
}

#[test]
fn a_repeated_refusal_keeps_the_stored_marker_format() {
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
    let refuse = |prior| {
        let (write, until) = observation(prior)
            .refusal(
                ConnectionRetryRefusal::RuntimeUnavailable,
                now,
                Duration::from_secs(20),
            )
            .unwrap();
        assert_eq!(write.fence.agent, doc! {"_id": "agent"});
        assert!(write.committed.is_none() && write.owner().is_none());
        let set = mutation(&write).get_document("$set").unwrap();
        let stored = set.get(FIELD).unwrap().clone();
        let named = stored.as_document().unwrap().get_str("until").unwrap();
        assert_eq!(until, named, "the writer names the hold that it stores");
        stored
    };
    let marker = |attempts: i64, repeats: i64, until: &str| {
        Bson::Document(doc! {
            "class": "agent_runtime_unavailable",
            "agent_revision": 1_i64,
            "command_admission_generation": 2_i64,
            "sandbox_revision": 3_i64,
            "workspace_revision": 4_i64,
            "worktree_revision": 5_i64,
            "attempts": attempts,
            "repeats": repeats,
            "ready_at": "1970-01-01T00:17:00Z",
            "until": until,
        })
    };
    let first = refuse(None);
    assert_eq!(first, marker(1, 0, "1970-01-01T00:17:00Z"));
    assert_eq!(refuse(Some(first)), marker(2, 1, "1970-01-01T00:17:20Z"));
    assert_eq!(
        refuse(Some(Bson::Null)),
        marker(1, 0, "1970-01-01T00:17:00Z")
    );
}

#[test]
fn only_a_captured_marker_is_cleared() {
    assert!(observation(None).cleared().is_none());
    let write = observation(Some(Bson::Null)).cleared().unwrap();
    assert_eq!(*mutation(&write), doc! {"$unset": {FIELD: ""}});
}

#[test]
fn a_parent_filter_binds_every_captured_field() {
    let row = doc! {"_id": "sandbox", "revision": 3_i64, "record": {"id": "sandbox", "runtime": Bson::Null}};
    let filter = parent_filter(&row, &["runtime", "lifecycle"]);
    assert_eq!(
        filter.get("$or"),
        Some(&Bson::Array(vec![
            doc! {PARENT_FENCE: {"$exists": false}}.into(),
            doc! {PARENT_FENCE: {"$type": "long", "$gte": 0_i64, "$lt": i64::MAX}}.into(),
        ]))
    );
    let same = |value: Bson| Bson::Document(doc! {"$eq": value, "$exists": true});
    let absent = Bson::Document(doc! {"$exists": false});
    assert_eq!(filter.get("revision"), Some(&same(3_i64.into())));
    assert_eq!(filter.get("record.runtime"), Some(&same(Bson::Null)));
    assert_eq!(filter.get("record.lifecycle"), Some(&absent));
    assert_eq!(filter.get("op_lease"), Some(&absent));
    assert_eq!(filter.len(), 20);
}

#[test]
fn a_driver_failure_keeps_its_text() {
    let error = mongodb::error::Error::from(std::io::Error::other("driver text"));
    let text = error.to_string();
    assert!(text.contains("driver text"));
    assert!(matches!(
        super::super::unavailable(error),
        SandboxStoreError::Unavailable(kept) if kept == text
    ));
}
