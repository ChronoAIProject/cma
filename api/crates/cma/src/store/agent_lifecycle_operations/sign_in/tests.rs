use super::*;
use cma_sandbox_ops::sign_in_wake::retry_after_sign_in;
use layer1_public::rest::RepositoryAccessRefusal;

async fn fixture() -> MongoAgentLifecycleStore {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let db = client.database(&format!("sign_in_wake_{}", uuid::Uuid::new_v4().simple()));
    MongoAgentLifecycleStore::open(&db).await.unwrap()
}

async fn now(db: &Database) -> i64 {
    db.run_command(doc! {"hello": 1})
        .await
        .unwrap()
        .get_datetime("localTime")
        .unwrap()
        .timestamp_millis()
}

fn waiting(key: &str, owner: &str, future: i64) -> LifecycleRecord {
    let input = serde_json::from_value(serde_json::json!({"request":{"name":"Example"}})).unwrap();
    let mut row = LifecycleRecord::for_admission(
        key.to_owned(),
        &SubjectId::new(owner),
        key,
        key.to_owned(),
        input,
    )
    .unwrap();
    row.status = "waiting_for_connection".into();
    row.retry_at = Some(DateTime::from_millis(future));
    row.connection = Some(AgentLifecycleConnectionRequired {
        services: vec!["cma-credentials".into()],
        target: serde_json::json!({}),
        repository_access: None,
        repository_scope_repair: None,
    });
    row
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn sign_in_wake_matches_the_rule_for_every_row_and_only_changes_retry_at() {
    let store = fixture().await;
    let db = store.database();
    let subject = SubjectId::new("$owner");
    let future = now(&db).await + 600_000;
    let make = |key| waiting(key, subject.as_str(), future);
    let mut cases = vec![make("one"), make("two"), waiting("other", "other", future)];
    for (key, services) in [
        ("github", vec![crate::trigger::GITHUB_SERVICE]),
        ("extra", vec!["cma-credentials", "mail"]),
        ("first", vec!["mail", "cma-credentials"]),
        ("twice", vec!["cma-credentials", "cma-credentials"]),
        ("empty", vec![]),
    ] {
        let mut row = make(key);
        row.connection.as_mut().unwrap().services =
            services.into_iter().map(String::from).collect();
        cases.push(row);
    }
    let mut repository = make("repository");
    repository.connection.as_mut().unwrap().repository_access =
        Some(RepositoryAccessRefusal::MissingConnection);
    cases.push(repository);
    for status in ["running", "succeeded", "failed", "cancelled", "queued"] {
        let mut row = make(status);
        row.status = status.into();
        cases.push(row);
    }
    // A committed cancellation stores failed with no connection.
    let mut cancelled = make("cancelled-before-allocation");
    cancelled.status = "failed".into();
    cancelled.connection = None;
    cases.push(cancelled);
    let mut past = make("past");
    past.retry_at = Some(DateTime::from_millis(1));
    cases.push(past);
    let mut unset = make("unset");
    unset.retry_at = None;
    cases.push(unset);
    store.operations.insert_many(&cases).await.unwrap();
    assert!(store.claim_connection_wait("one").await.unwrap().is_none());

    let before = now(&db).await;
    assert_eq!(store.wake_after_sign_in(&subject).await.unwrap(), 2);
    let after = now(&db).await;
    assert_eq!(store.wake_after_sign_in(&subject).await.unwrap(), 0);
    let actual = db.collection::<Document>(COLLECTION);
    let mut clock = None;
    for mut row in cases {
        let saved = actual
            .find_one(doc! {"_id": &row.id})
            .await
            .unwrap()
            .unwrap();
        let services = row
            .connection
            .iter()
            .flat_map(|c| &c.services)
            .map(String::as_str)
            .collect::<Vec<_>>();
        let repository_wait = row
            .connection
            .as_ref()
            .is_some_and(|c| c.repository_access.is_some() || c.repository_scope_repair.is_some());
        let old = row.retry_at.map(|d| d.timestamp_millis());
        let rule = |time| {
            retry_after_sign_in(
                &row.owner,
                subject.as_str(),
                &row.status,
                &services,
                repository_wait,
                old,
                time,
            )
        };
        if rule(before) != old {
            let advanced = saved.get_datetime("retry_at").unwrap().timestamp_millis();
            assert!((before..=after).contains(&advanced));
            assert_eq!(*clock.get_or_insert(advanced), advanced);
            row.retry_at = rule(advanced).map(DateTime::from_millis);
        }
        assert_eq!(
            saved,
            mongodb::bson::serialize_to_document(&row).unwrap(),
            "{}",
            row.id
        );
    }
    let due = store.pending_connection_waits().await.unwrap();
    assert!(due.contains(&"one".to_owned()) && due.contains(&"two".to_owned()));
    assert!(store.claim_connection_wait("one").await.unwrap().is_some());
    assert!(store.claim_connection_wait("one").await.unwrap().is_none());
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn sign_in_wake_uses_owner_index_and_keeps_the_deadline_if_it_is_missing() {
    let store = fixture().await;
    let db = store.database();
    let subject = SubjectId::new("fixture-owner");
    let deadline = now(&db).await + 600_000;
    let row = waiting("one", subject.as_str(), deadline);
    store.operations.insert_one(&row).await.unwrap();
    let explain = db
        .run_command(doc! {
            "explain": { "update": COLLECTION, "updates": [{
                "q": sign_in_filter(&subject), "u": sign_in_update(),
                "multi": true, "hint": OWNER_KEY_INDEX,
            }] },
            "verbosity": "queryPlanner",
        })
        .await
        .unwrap();
    let plan = explain
        .get_document("queryPlanner")
        .unwrap()
        .get_document("winningPlan")
        .unwrap();
    eprintln!("sign-in wake winning plan {plan:?}");
    assert!(!format!("{plan:?}").contains("COLLSCAN"));
    let mut stage = plan.get_document("queryPlan").unwrap_or(plan);
    while let Ok(input) = stage.get_document("inputStage") {
        stage = input;
    }
    assert_eq!(stage.get_str("stage").unwrap(), "IXSCAN");
    assert_eq!(stage.get_str("indexName").unwrap(), OWNER_KEY_INDEX);
    let bounds = stage
        .get_document("indexBounds")
        .unwrap()
        .get_array("owner")
        .unwrap();
    assert_eq!(bounds.len(), 1);
    assert!(bounds[0].as_str().unwrap().contains(subject.as_str()));

    store.operations.drop_index(OWNER_KEY_INDEX).await.unwrap();
    assert!(store.wake_after_sign_in(&subject).await.is_err());
    let saved = store
        .read_for_owner(&subject, &row.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(saved.retry_at, row.retry_at);
    assert!(store.pending_connection_waits().await.unwrap().is_empty());
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn sign_in_wake_from_access_rediscovers_the_same_waiting_operation_and_agent() {
    use crate::store::{auth::MongoAuthStore, encryption::AuthEncryptionKey};
    use cma_auth::AuthStore;
    use layer1_public::rest::{GitHubRepositoryNeed, RepositoryScopeRepair};
    let lifecycle = fixture().await;
    let db = lifecycle.database();
    let key =
        AuthEncryptionKey::from_base64("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=").unwrap();
    let auth = MongoAuthStore::open(db.client(), db.name(), "fixture", &key)
        .await
        .unwrap();
    let mut signals = auth.sign_in_wakes().unwrap();
    let owner = SubjectId::new("owner");
    let future = now(&db).await + 600_000;
    let mut original = waiting("original", "owner", future);
    original.agent_id = Some("existing-agent".into());
    let mut other = waiting("other", "owner", future);
    other.connection.as_mut().unwrap().services = vec!["mail".into()];
    lifecycle
        .operations
        .insert_many([&original, &other])
        .await
        .unwrap();
    assert!(auth.waiting_for_access(&owner, &original.id).await.unwrap());
    assert!(!auth
        .waiting_for_access(&SubjectId::new("another"), &original.id)
        .await
        .unwrap());
    assert!(!auth.waiting_for_access(&owner, "absent").await.unwrap());
    assert!(!auth.waiting_for_access(&owner, &other.id).await.unwrap());
    assert!(lifecycle
        .claim_connection_wait(&original.id)
        .await
        .unwrap()
        .is_none());
    auth.wake_waiting_creations(&owner);
    let signal = signals.try_recv().unwrap();
    assert_eq!(signal, owner);
    assert_eq!(lifecycle.wake_after_sign_in(&signal).await.unwrap(), 1);
    let resumed = lifecycle
        .claim_connection_wait(&original.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(resumed.id, original.id);
    assert_eq!(resumed.agent_id, original.agent_id);
    assert_eq!(resumed.owner, original.owner);
    assert!(!auth.waiting_for_access(&owner, &original.id).await.unwrap());
    assert!(lifecycle
        .claim_connection_wait(&other.id)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        lifecycle.operations.count_documents(doc! {}).await.unwrap(),
        2
    );

    let mut access = waiting("repository-access", "owner", future);
    access.connection.as_mut().unwrap().repository_access =
        Some(RepositoryAccessRefusal::MissingConnection);
    let mut repair = waiting("repository-repair", "owner", future);
    repair.connection.as_mut().unwrap().repository_scope_repair = Some(RepositoryScopeRepair {
        connection_id: "test".into(),
        operation: GitHubRepositoryNeed::PrivateRepositoryRead,
        required_scope: "repo".into(),
        manage_url: "https://example.test/connections".into(),
    });
    lifecycle
        .operations
        .insert_many([&access, &repair])
        .await
        .unwrap();
    assert!(!auth.waiting_for_access(&owner, &access.id).await.unwrap());
    assert!(!auth.waiting_for_access(&owner, &repair.id).await.unwrap());
    db.drop().await.unwrap();
}
