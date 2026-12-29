use cma_core_store::agent_access_requests::{
    worker, worker_rules, AgentAccessLease, AgentAccessPhase,
};
use layer2_core::sandbox::agent_access::AgentAccessError;
use mongodb::bson::doc;

#[test]
fn worker_discovery_uses_inclusive_cutoffs_and_stable_order() {
    let expected = doc! {
        "record.phase": {"$in": [
            "pending", "connecting", "waiting_quiet", "updating", "pausing",
            "granting", "reviving", "notifying",
        ]},
        "record.retry_at": {"$lte": 100_i64},
        "$and": [
            {"$or": [
                {"record.phase": {"$ne": "pending"}},
                {"record.created_at": {"$lte": "2026-01-02T00:00:00Z"}},
            ]},
            {"$or": [
                {"record.lease": null},
                {"record.lease.expires_at": {"$lte": 100_i64}},
            ]},
        ],
    };
    assert_eq!(
        worker::claimable_filter(100, "2026-01-02T00:00:00Z")
            .to_vec()
            .unwrap(),
        expected.to_vec().unwrap()
    );
    assert_eq!(
        worker::claimable_sort().to_vec().unwrap(),
        doc! {"record.retry_at": 1, "record.created_at": 1, "_id": 1}
            .to_vec()
            .unwrap()
    );
}

#[test]
fn worker_replacements_fence_the_exact_revision_and_live_lease() {
    let expected = doc! {
        "_id": "request-fixture", "record.revision": 19_i64, "document_schema_version": 7_i64,
    };
    assert_eq!(
        worker::claim_replacement_filter("request-fixture", 19, 7)
            .unwrap()
            .to_vec()
            .unwrap(),
        expected.to_vec().unwrap()
    );
    let lease = AgentAccessLease {
        id: "request-fixture".into(),
        token: "claim-19".into(),
        holder: "holder-fixture".into(),
        expires_at: 1_000,
    };
    let expected = doc! {
        "_id": "request-fixture",
        "document_schema_version": 7_i64,
        "record.lease.id": "request-fixture",
        "record.lease.token": "claim-19",
        "record.lease.holder": "holder-fixture",
        "record.lease.expires_at": {"$gt": 125_i64},
        "record.revision": i64::MAX,
    };
    assert_eq!(
        worker::leased_replacement_filter(&lease, 125, i64::MAX as u64, 7)
            .unwrap()
            .to_vec()
            .unwrap(),
        expected.to_vec().unwrap()
    );
    assert_eq!(
        worker::claim_replacement_filter("request-fixture", i64::MAX as u64 + 1, 7),
        Err(AgentAccessError::Unavailable)
    );
    assert_eq!(
        worker::leased_replacement_filter(&lease, 125, i64::MAX as u64 + 1, 7),
        Err(AgentAccessError::Unavailable)
    );
}

#[test]
fn worker_rules_preserve_custody_and_refusal_boundaries() {
    use worker_rules::*;
    use AgentAccessPhase::*;

    let allowed = [
        (Connecting, WaitingQuiet),
        (Pausing, Granting),
        (Updating, Notifying),
        (Reviving, Notifying),
        (Notifying, Notifying),
        (Notifying, Succeeded),
    ];
    let phases = [
        Pending,
        Connecting,
        WaitingQuiet,
        Updating,
        Pausing,
        Granting,
        Reviving,
        Notifying,
        Succeeded,
        Denied,
        Failed,
    ];
    for from in phases {
        for to in phases {
            assert_eq!(legal_transition(from, to), allowed.contains(&(from, to)));
        }
    }

    assert_eq!(next_claim_revision(12), Some(13));
    assert_eq!(next_claim_revision(u64::MAX), None);
    assert!(!exactly_one_match(0));
    assert!(exactly_one_match(1));
    assert!(!exactly_one_match(2));
    assert!(holder_is_valid(128, false));
    assert!(!holder_is_valid(129, false));
    assert!(!holder_is_valid(10, true));
    assert_eq!(retry_delay_millis(0), Some(0));
    assert_eq!(retry_delay_millis(86_400_000), Some(86_400_000));
    assert_eq!(retry_delay_millis(86_400_001), None);
    assert_eq!(retry_delay_millis(u128::MAX), None);
    assert!(failure_code_is_valid(&[b'a'; 96]));
    assert!(failure_code_is_valid(b"a_z"));
    assert!(!failure_code_is_valid(&[b'a'; 97]));
    assert!(!failure_code_is_valid(b""));
    assert!(!failure_code_is_valid(b"a-Z"));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI for a disposable loopback replica set"]
async fn worker_discovery_and_replacement_share_the_callers_snapshot() {
    use std::net::IpAddr;

    use cma_core_store::agent_access_requests::{document, read, AgentAccessRecord};
    use cma_kit_mongo::session::start_snapshot_transaction;
    use mongodb::bson::{self, Bson, Document};
    use mongodb::options::{ClientOptions, ServerAddress};
    use worker::WorkerStoreError;

    fn decode(row: &Document) -> Result<AgentAccessRecord, String> {
        bson::deserialize_from_bson(row["record"].clone()).map_err(|error| error.to_string())
    }

    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").expect("replica-set fixture URI");
    let options = ClientOptions::parse(uri).await.unwrap();
    assert!(options.direct_connection == Some(true) && options.credential.is_none());
    assert!(matches!(
        options.hosts.as_slice(),
        [ServerAddress::Tcp { host, .. }] if host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
    ));
    let client = mongodb::Client::with_options(options).unwrap();
    let database = client.database(&format!("access_lease_{}", uuid::Uuid::new_v4().simple()));
    database.create_collection("requests").await.unwrap();
    let requests = database.collection::<Document>("requests");
    let id = "aar_ddc6b16c8c549278679f348cf437d09b053ccd852776452bc256673e3268d796";
    let cutoff = "2026-01-02T00:00:00Z";
    let pending = doc! {
        "_id": id, "document_schema_version": 7_i64,
        "record": {
            "id": id,
            "requester": {
                "agent_id": "agt_fixture", "owner": "fixture-owner", "sandbox_id": "sbx_fixture",
                "conversation": "native-fixture",
                "runtime": {"runtime_id": "runtime-fixture", "runtime_version": "4", "bound_at": "bound"},
                "creation": {
                    "schema_version": 1, "agent_id": "agt_fixture",
                    "agent_created_at": "2026-01-02T03:04:05Z",
                    "sandbox_id": "sbx_fixture", "sandbox_created_at": "2026-01-02T03:04:05Z",
                    "workspace_id": "wsp_fixture", "worktree_id": "wkt_fixture",
                    "owner": {"kind": "person", "subject": "fixture-owner"},
                    "creation_origin": {"kind": "manual"}, "created_by": Bson::Null,
                    "provisioning_origin": {"type": "manual"}, "creation_fingerprint": "fixture",
                },
            },
            "proposal": {"request_key": "request-fixture", "services": ["github"], "reason": "Inspect fixture data"},
            "body_sha256": "9ecf692e8fe799a9739b7d57741bf7745c1c70568acb7215023a668a3e9c6f6a",
            "phase": "pending", "decision": Bson::Null, "lease": Bson::Null,
            "progress": {
                "pause_operation_id": Bson::Null, "grant_generation_floor": Bson::Null,
                "revive_operation_id": Bson::Null, "delivered_credential": Bson::Null,
                "delivered_runtime": Bson::Null, "notification_command_id": Bson::Null,
            },
            "approved_at": Bson::Null, "retry_at": 100_i64, "created_at": cutoff,
            "updated_at": "updated", "revision": 1_i64, "error": Bson::Null,
        },
    };
    requests
        .insert_many([
            doc! {"_id": "newer-pending", "record": {"phase": "pending", "retry_at": 0_i64,
            "created_at": "2026-01-02T00:00:01Z"}},
            doc! {"_id": "future-retry", "record": {"phase": "connecting", "retry_at": 101_i64}},
            doc! {"_id": "live-lease", "record": {"phase": "connecting", "retry_at": 0_i64,
            "lease": {"expires_at": 151_i64}}},
            pending.clone(),
        ])
        .await
        .unwrap();

    let mut session = client.start_session().await.unwrap();
    start_snapshot_transaction(&mut session).await.unwrap();
    assert!(worker::find_claimable(&requests, &mut session, 99, cutoff)
        .await
        .unwrap()
        .is_none());
    let observed = worker::find_claimable(&requests, &mut session, 100, cutoff)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(observed, pending);

    let mut claimed = read(&observed, decode).unwrap();
    let lease = AgentAccessLease {
        id: id.into(),
        token: "claim-2".into(),
        holder: "worker".into(),
        expires_at: 150,
    };
    claimed.revision = 2;
    claimed.lease = Some(lease.clone());
    let filter = worker::claim_replacement_filter(id, 1, 7).unwrap();
    worker::replace_one(&requests, &mut session, filter.clone(), &claimed, 7)
        .await
        .unwrap();
    assert!(matches!(
        worker::replace_one(&requests, &mut session, filter, &claimed, 7).await,
        Err(WorkerStoreError::Domain(AgentAccessError::Conflict))
    ));
    assert!(matches!(
        worker::read_leased(&requests, &mut session, &lease, 150, 7, decode).await,
        Err(WorkerStoreError::Domain(AgentAccessError::Conflict))
    ));
    let mut wrong = lease.clone();
    wrong.token = "claim-1".into();
    assert!(matches!(
        worker::read_leased(&requests, &mut session, &wrong, 149, 7, decode).await,
        Err(WorkerStoreError::Domain(AgentAccessError::Conflict))
    ));
    assert_eq!(
        worker::read_leased(&requests, &mut session, &lease, 149, 7, decode)
            .await
            .unwrap(),
        claimed
    );
    let rediscovered = worker::find_claimable(&requests, &mut session, 150, cutoff)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(rediscovered, document(&claimed, 7).unwrap());
    session.abort_transaction().await.unwrap();
    assert_eq!(
        requests.find_one(doc! {"_id": id}).await.unwrap(),
        Some(pending)
    );
    database.drop().await.unwrap();
}
