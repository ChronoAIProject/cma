use super::*;
use mongodb::{bson::Document, Client};

struct Fixture {
    first: MongoAgentLifecycleStore,
    second: MongoAgentLifecycleStore,
    db: Database,
    admin: Database,
    app: String,
    id: String,
}
impl Fixture {
    async fn new() -> Self {
        let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
        let app = format!("lifecycle-lease-{}", uuid::Uuid::new_v4().simple());
        let mut options = mongodb::options::ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(app.clone());
        let first_client = Client::with_options(options).unwrap();
        let second_client = Client::with_uri_str(&uri).await.unwrap();
        let db = second_client.database(&format!(
            "lifecycle_lease_{}",
            uuid::Uuid::new_v4().simple()
        ));
        let first = MongoAgentLifecycleStore::open(&first_client.database(db.name()))
            .await
            .unwrap();
        let second = MongoAgentLifecycleStore::open(&db).await.unwrap();
        let input = LifecycleInput {
            behavior: LifecycleBehavior::PromptRepository,
            managed_agent_instructions: None,
            setup_message: None,
            request: serde_json::from_value(serde_json::json!({"name":"Lease fixture"})).unwrap(),
            resolved_image: None,
            capacity: None,
            sandbox_availability: Default::default(),
            capabilities: vec![],
            actor: None,
        };
        let CreateResult::Created(id) = first
            .create(&SubjectId::new("owner"), "key", input)
            .await
            .unwrap()
        else {
            panic!("new fixture must admit durable work")
        };
        Self {
            first,
            second,
            db,
            admin: second_client.database("admin"),
            app,
            id,
        }
    }
    fn rows(&self) -> Collection<Document> {
        self.db.collection(COLLECTION)
    }
    async fn now(&self) -> DateTime {
        self.admin
            .run_command(doc! {"hello":1})
            .await
            .unwrap()
            .get_datetime("localTime")
            .copied()
            .unwrap()
    }
    async fn set(&self, update: Document) {
        self.rows()
            .update_one(doc! {"_id":&self.id}, doc! {"$set":update})
            .await
            .unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
async fn independent_lifecycle_claimants_share_server_authority_and_retry_deadline() {
    let f = Fixture::new().await;
    let before = f.now().await.timestamp_millis();
    let (a, b) = tokio::join!(f.first.claim(&f.id), f.second.claim(&f.id));
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_ne!(a.is_some(), b.is_some());
    let claim = a.or(b).unwrap();
    let after = f.now().await.timestamp_millis();
    let expiry = claim.lease_expires_at.unwrap().timestamp_millis();
    assert!((before + 5_000..=after + 5_000).contains(&expiry));
    let lease = claim.lease().unwrap();
    f.first.mark_sandbox(&lease, "sandbox").await.unwrap();
    f.first.renew(&lease).await.unwrap();
    let before = f.now().await.timestamp_millis();
    f.first.retry(&lease, 1).await.unwrap();
    let after = f.now().await.timestamp_millis();
    let queued = f
        .second
        .read_for_owner(&SubjectId::new("owner"), &f.id)
        .await
        .unwrap()
        .unwrap();
    assert!((before + 5_000..=after + 5_000).contains(&queued.retry_at.unwrap().timestamp_millis()));
    assert_eq!(queued.sandbox_id.as_deref(), Some("sandbox"));
    assert!(f.second.claim(&f.id).await.unwrap().is_none());
    f.set(doc! {"retry_at":DateTime::from_millis(0)}).await;
    let next = f.second.claim(&f.id).await.unwrap().unwrap();
    assert_ne!(next.lease().unwrap().token, lease.token);
    assert_eq!(next.sandbox_id.as_deref(), Some("sandbox"));
    assert_eq!(next.attempts, 2);
    assert!(f.first.succeed(&lease, "stale").await.is_err());
    f.second
        .succeed(&next.lease().unwrap(), "agent")
        .await
        .unwrap();
    assert!(f.first.claim(&f.id).await.unwrap().is_none());
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
async fn expired_lifecycle_token_refuses_every_worker_write_before_and_after_takeover() {
    let f = Fixture::new().await;
    let lease = f
        .first
        .claim(&f.id)
        .await
        .unwrap()
        .unwrap()
        .lease()
        .unwrap();
    f.set(doc! {"lease_expires_at":DateTime::from_millis(0)})
        .await;
    for successor in [false, true] {
        if successor {
            assert!(f.second.claim(&f.id).await.unwrap().is_some());
        }
        let before = f
            .rows()
            .find_one(doc! {"_id":&f.id})
            .await
            .unwrap()
            .unwrap();
        assert!(f.first.renew(&lease).await.is_err());
        assert!(f.first.retry(&lease, 1).await.is_err());
        assert!(f.first.mark_sandbox(&lease, "stale").await.is_err());
        assert!(f.first.mark_agent(&lease, "stale").await.is_err());
        assert!(f
            .first
            .record_progress(&lease, "test", "ready", "stale")
            .await
            .is_err());
        assert!(f
            .first
            .append_event(&lease, 1, "test", "ready", "stale")
            .await
            .is_err());
        assert!(f.first.succeed(&lease, "stale").await.is_err());
        assert!(f.first.fail(&lease, "stale").await.is_err());
        assert!(f
            .first
            .wait_for_connection(&lease, vec![], serde_json::json!({}), None)
            .await
            .is_err());
        assert_eq!(
            f.rows()
                .find_one(doc! {"_id":&f.id})
                .await
                .unwrap()
                .unwrap(),
            before
        );
    }
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI disposable replica set"]
async fn current_lease_renewal_needs_only_the_guarded_write() {
    let f = Fixture::new().await;
    let lease = f
        .first
        .claim(&f.id)
        .await
        .unwrap()
        .unwrap()
        .lease()
        .unwrap();
    f.admin
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": {"times": 1},
            "data": {"failCommands": ["find"], "appName": &f.app, "errorCode": 2},
        })
        .await
        .unwrap();
    let result = f.first.renew(&lease).await;
    f.admin
        .run_command(doc! {"configureFailPoint":"failCommand","mode":"off"})
        .await
        .unwrap();
    result.unwrap();
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
async fn lease_write_refuses_numeric_lookalikes_and_array_fences() {
    let f = Fixture::new().await;
    let lease = f
        .first
        .claim(&f.id)
        .await
        .unwrap()
        .unwrap()
        .lease()
        .unwrap();
    let row = f
        .rows()
        .find_one(doc! {"_id": &f.id})
        .await
        .unwrap()
        .unwrap();
    let fence = row
        .get_document("op_lease")
        .unwrap()
        .get_i64("op_fence")
        .unwrap();
    for wrong in [
        Bson::Double(fence as f64),
        Bson::Array(vec![Bson::Int64(fence)]),
    ] {
        f.set(doc! {"op_lease.op_fence": wrong}).await;
        assert!(f.first.renew(&lease).await.is_err());
    }
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI disposable replica set"]
async fn delayed_lifecycle_renewal_cannot_revive_lease_after_server_expiry() {
    let f = Fixture::new().await;
    let lease = f
        .first
        .claim(&f.id)
        .await
        .unwrap()
        .unwrap()
        .lease()
        .unwrap();
    f.rows()
        .update_one(
            doc! {"_id":&f.id},
            vec![doc! {"$set":{
                "lease_expires_at":{"$add":["$$NOW",1500_i64]}
            }}],
        )
        .await
        .unwrap();
    f.admin.run_command(doc! {"configureFailPoint":"failCommand","mode":{"times":1},
        "data":{"failCommands":["update"],"appName":&f.app,"blockConnection":true,"blockTimeMS":2500}
    }).await.unwrap();
    // Freeze a serialized renewal in Mongo while its lease naturally expires;
    // no peer writes the original row or changes its token during this wait.
    let outcome = tokio::time::timeout(Duration::from_secs(8), f.first.renew(&lease)).await;
    f.admin
        .run_command(doc! {"configureFailPoint":"failCommand","mode":"off"})
        .await
        .unwrap();
    assert!(matches!(
        outcome.unwrap(),
        Err(StoreError::RevisionConflict { .. })
    ));
    let next = f
        .second
        .claim(&f.id)
        .await
        .unwrap()
        .unwrap()
        .lease()
        .unwrap();
    assert_ne!(next.token, lease.token);
    f.second.mark_agent(&next, "successor").await.unwrap();
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
async fn lifecycle_renewal_restores_server_duration_and_refuses_malformed_dates() {
    let f = Fixture::new().await;
    let lease = f
        .first
        .claim(&f.id)
        .await
        .unwrap()
        .unwrap()
        .lease()
        .unwrap();
    let later = DateTime::from_millis(f.now().await.timestamp_millis() + 120_000);
    f.set(doc! {"lease_expires_at":later}).await;
    let before = f.now().await.timestamp_millis();
    f.first.renew(&lease).await.unwrap();
    let after = f.now().await.timestamp_millis();
    let renewed = *f
        .rows()
        .find_one(doc! {"_id":&f.id})
        .await
        .unwrap()
        .unwrap()
        .get_datetime("lease_expires_at")
        .unwrap();
    assert!((before + 5_000..=after + 5_000).contains(&renewed.timestamp_millis()));
    assert!(
        renewed < later,
        "retain the existing finite-duration renewal contract"
    );
    // Expression comparisons must keep BSON date type checks; otherwise type
    // ordering can make a malformed envelope appear expired or authoritative.
    for bad in [
        Bson::String("invalid".into()),
        Bson::Int64(0),
        Bson::Boolean(true),
        Bson::Array(vec![Bson::DateTime(DateTime::from_millis(0))]),
        Bson::Array(vec![Bson::Null]),
        Bson::Document(doc! {}),
    ] {
        f.set(doc! {"status":"running","lease_expires_at":bad.clone()})
            .await;
        assert!(f.first.renew(&lease).await.is_err());
        assert!(f.second.claim(&f.id).await.unwrap().is_none());
        f.set(doc! {"status":"queued","retry_at":bad}).await;
        assert!(f.second.claim(&f.id).await.unwrap().is_none());
    }
    f.db.drop().await.unwrap();
}

const KILLED_HOLDER: &str = "fixture-terminated-am";
const SUCCESSOR: &str = "fixture-successor-am";

async fn active_takeover_fixture() -> (Fixture, LifecycleLease, LifecycleTakeover) {
    let f = Fixture::new().await;
    let record = f
        .first
        .claim_for_member(&f.id, KILLED_HOLDER, false)
        .await
        .unwrap()
        .unwrap();
    let shard = layer2_core::sandbox_shard_id("sandbox");
    let lease = record.lease().unwrap();
    f.first.mark_sandbox(&lease, "sandbox").await.unwrap();
    f.first.mark_agent(&lease, "agent").await.unwrap();
    f.first
        .record_progress(&lease, "key_scope_ready", "running", "Preparing key")
        .await
        .unwrap();
    // Override the fallback deadline to prove these tests exercise early loss
    // and do not accidentally succeed through server-clock expiry.
    let future = DateTime::from_millis(f.now().await.timestamp_millis() + 120_000);
    f.set(doc! { "lease_expires_at": future }).await;
    assert!(f
        .second
        .claim_for_member(&f.id, SUCCESSOR, false)
        .await
        .unwrap()
        .is_none());
    let members =
        f.db.collection::<Document>(crate::store::agent_ownership::MEMBERS);
    members
        .insert_one(doc! {
            "_id": KILLED_HOLDER, "expires_at": DateTime::from_millis(0),
        })
        .await
        .unwrap();
    assert!(f
        .second
        .discover_lost_claims(vec![SUCCESSOR.into()], &[shard], false)
        .await
        .unwrap()
        .is_empty());
    members
        .update_one(
            doc! { "_id": KILLED_HOLDER },
            doc! { "$set": { "terminated_by_incarnation": "fixture-replacement-am" } },
        )
        .await
        .unwrap();
    let mut recovered = f
        .second
        .discover_lost_claims(vec![SUCCESSOR.into()], &[], false)
        .await
        .unwrap();
    assert!(
        recovered.is_empty(),
        "a foreign shard must not discover the operation"
    );
    recovered = f
        .second
        .discover_lost_claims(vec![SUCCESSOR.into()], &[shard], false)
        .await
        .unwrap();
    assert_eq!(recovered.len(), 1);
    let candidate = recovered.pop().unwrap();
    assert_eq!(candidate.id, f.id);
    assert_eq!(candidate.holder, KILLED_HOLDER);
    assert_eq!(candidate.shard_id, Some(shard));
    (f, lease, candidate)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
async fn terminated_am_takeover_advances_fence_and_preserves_the_original_operation() {
    let (f, old, candidate) = active_takeover_fixture().await;
    let (winner, contender) = tokio::join!(
        f.second.take_over_verified_lifecycle(&candidate, SUCCESSOR),
        f.first
            .take_over_verified_lifecycle(&candidate, "fixture-contender-am"),
    );
    let (winner, contender) = (winner.unwrap(), contender.unwrap());
    assert_ne!(winner.is_some(), contender.is_some());
    let resumed = winner.or(contender).unwrap();
    let token = resumed.lease().unwrap().token;
    let (_, old_fence) =
        super::super::creation_outcomes::publication::claim_identity(&old.token).unwrap();
    let (_, new_fence) =
        super::super::creation_outcomes::publication::claim_identity(&token).unwrap();
    assert_eq!(new_fence, old_fence + 1);
    assert_eq!(resumed.id, f.id);
    assert_eq!(resumed.phase, "key_scope_ready");
    assert_eq!(resumed.sandbox_id.as_deref(), Some("sandbox"));
    assert_eq!(resumed.agent_id.as_deref(), Some("agent"));
    assert_eq!(resumed.events.len(), 1);
    assert_eq!(f.rows().count_documents(doc! {}).await.unwrap(), 1);
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
async fn terminated_am_cannot_publish_progress_or_an_outcome_after_takeover() {
    let (f, old, candidate) = active_takeover_fixture().await;
    let new = f
        .second
        .take_over_verified_lifecycle(&candidate, SUCCESSOR)
        .await
        .unwrap()
        .unwrap()
        .lease()
        .unwrap();
    assert!(f
        .first
        .record_progress(&old, "agent_startup", "ready", "stale")
        .await
        .is_err());
    assert!(f.first.mark_agent(&old, "incorrect-agent").await.is_err());
    assert!(f.first.succeed(&old, "incorrect-agent").await.is_err());
    let mut session = f.db.client().start_session().await.unwrap();
    crate::store::sandbox_mongo::start_transaction(&mut session)
        .await
        .unwrap();
    assert!(
        !seal_child_admission(&f.db, "owner", &f.id, &old.token, &mut session)
            .await
            .unwrap()
    );
    assert!(
        seal_child_admission(&f.db, "owner", &f.id, &new.token, &mut session)
            .await
            .unwrap()
    );
    session.abort_transaction().await.unwrap();
    f.second.succeed(&new, "agent").await.unwrap();
    let row = f
        .rows()
        .find_one(doc! { "_id": &f.id })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_str("agent_id").unwrap(), "agent");
    assert_eq!(row.get_str("status").unwrap(), "succeeded");
    f.db.drop().await.unwrap();
}

/// A list that holds the value of a live claim authorizes nothing, also where a plain filter would match it.
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
async fn a_claim_inside_a_list_authorizes_no_write() {
    use super::super::creation_outcomes::publication::transition_claimed_outcome;
    use cma_core_store::guarded::TransitionOutcome;
    let f = Fixture::new().await;
    let claimed = f.first.claim(&f.id).await.unwrap().unwrap();
    let lease = claimed.lease().unwrap();
    let future = DateTime::from_millis(f.now().await.timestamp_millis() + 120_000);
    f.set(doc! { "lease_expires_at": future }).await;
    let filter = doc! { "_id": &f.id };
    let exact = f.rows().find_one(filter.clone()).await.unwrap().unwrap();
    let listed = |row: &Document, field: &str| {
        let mut changed = row.clone();
        let value = Bson::Array(vec![row.get(field).unwrap().clone()]);
        changed.insert(field, value);
        changed
    };
    let mut cases = vec![exact.clone()];
    for field in [
        "status",
        "lease_token",
        "op_lease",
        "document_schema_version",
        "owner",
    ] {
        cases.push(listed(&exact, field));
    }
    for field in ["holder", "op_fence"] {
        let mut changed = exact.clone();
        let claim = listed(exact.get_document("op_lease").unwrap(), field);
        changed.insert("op_lease", claim);
        cases.push(changed);
    }
    let mut session = f.db.client().start_session().await.unwrap();
    for (number, row) in cases.into_iter().enumerate() {
        f.rows()
            .replace_one(filter.clone(), row.clone())
            .await
            .unwrap();
        crate::store::sandbox_mongo::start_transaction(&mut session)
            .await
            .unwrap();
        let sealed = seal_child_admission(&f.db, "owner", &f.id, &lease.token, &mut session).await;
        assert_eq!(sealed.unwrap(), number == 0, "case {number}");
        let held = f
            .rows()
            .find_one(filter.clone())
            .session(&mut session)
            .await;
        let kept = held.unwrap().as_ref() == Some(&row);
        assert_eq!(kept, number != 0, "case {number}");
        session.abort_transaction().await.unwrap();

        // The outcome of a claim does not name the owner, which the seal has judged above.
        crate::store::sandbox_mongo::start_transaction(&mut session)
            .await
            .unwrap();
        let applied = transition_claimed_outcome(
            &f.rows(),
            &mut session,
            &f.id,
            &lease.token,
            doc! {},
            doc! { "$set": { "phase": "changed" } },
        )
        .await;
        let applied = matches!(applied, Ok(TransitionOutcome::Applied));
        assert_eq!(
            applied,
            number == 0 || row.get_array("owner").is_ok(),
            "case {number}"
        );
        let held = f
            .rows()
            .find_one(filter.clone())
            .session(&mut session)
            .await;
        let kept = held.unwrap().as_ref() == Some(&row);
        assert_eq!(kept, !applied, "case {number}");
        session.abort_transaction().await.unwrap();
        let stored = f.rows().find_one(filter.clone()).await.unwrap();
        assert_eq!(stored, Some(row), "case {number}");
    }
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
async fn terminated_am_cannot_renew_the_replaced_claim() {
    let (f, old, candidate) = active_takeover_fixture().await;
    let new = f
        .second
        .take_over_verified_lifecycle(&candidate, SUCCESSOR)
        .await
        .unwrap()
        .unwrap()
        .lease()
        .unwrap();
    let filter = doc! { "_id": &f.id };
    let before = f.rows().find_one(filter.clone()).await.unwrap().unwrap();
    assert!(f.first.renew(&old).await.is_err());
    assert_eq!(f.rows().find_one(filter).await.unwrap().unwrap(), before);
    f.second.renew(&new).await.unwrap();
    f.db.drop().await.unwrap();
}

#[test]
fn lifecycle_token_carries_incarnation_and_signed_fence() {
    use super::super::creation_outcomes::publication::claim_identity;
    assert_eq!(
        claim_identity("claim:fixture-deployment:fixture-incarnation:2"),
        Some(("fixture-deployment:fixture-incarnation", 2))
    );
    for malformed in [
        "claim::2",
        "claim:holder:0",
        "claim:holder:-1",
        "claim:holder:9223372036854775808",
    ] {
        assert_eq!(claim_identity(malformed), None);
    }
}

#[path = "agent_lifecycle_lease_tests/profile_claim.rs"]
mod profile_claim;
