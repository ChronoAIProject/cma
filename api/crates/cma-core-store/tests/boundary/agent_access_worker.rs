use cma_core_store::agent_access_requests::{
    document, read, AgentAccessDecision, AgentAccessRecord,
};
use cma_core_store::agent_access_requests::{
    worker, worker_rules, AgentAccessLease, AgentAccessPhase,
};
use layer2_core::sandbox::agent_access::AgentAccessError;
use layer2_core::sandbox::agent_io::AgentAuthorizationRevision;
use layer2_core::ServiceId;
use mongodb::bson::{doc, Bson, Document};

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
fn connection_service_reads_stop_before_approval_and_after_finality() {
    use AgentAccessPhase::*;

    for phase in [
        Connecting,
        WaitingQuiet,
        Updating,
        Pausing,
        Granting,
        Reviving,
        Notifying,
    ] {
        assert!(phase.allows_connection_service_read(), "{phase:?}");
    }
    for phase in [Pending, Succeeded, Denied, Failed] {
        assert!(!phase.allows_connection_service_read(), "{phase:?}");
    }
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

async fn fixture_client_options() -> mongodb::options::ClientOptions {
    use mongodb::options::{ClientOptions, ServerAddress};
    use std::net::IpAddr;

    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").expect("replica-set fixture URI");
    let options = ClientOptions::parse(uri).await.unwrap();
    assert!(options.direct_connection == Some(true) && options.credential.is_none());
    assert!(matches!(
        options.hosts.as_slice(),
        [ServerAddress::Tcp { host, .. }] if host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
    ));
    options
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI for a disposable loopback replica set"]
async fn worker_discovery_and_replacement_share_the_callers_snapshot() {
    use std::sync::{Arc, Mutex};

    use cma_kit_mongo::session::start_snapshot_transaction;
    use mongodb::event::{command::CommandEvent, EventHandler};
    use worker::WorkerStoreError;

    let mut options = fixture_client_options().await;
    let calls = Arc::new(Mutex::new(Vec::new()));
    let commands = Arc::clone(&calls);
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            commands.lock().unwrap().push(event.command_name);
        }
    }));
    let take_calls = || std::mem::take(&mut *calls.lock().unwrap());
    let record_decode = |value: &Document| {
        calls.lock().unwrap().push("decode".into());
        decode(value)
    };
    let client = mongodb::Client::with_options(options).unwrap();
    let database = client.database(&format!("access_lease_{}", uuid::Uuid::new_v4().simple()));
    database.create_collection("requests").await.unwrap();
    let requests = database.collection::<Document>("requests");
    let id = "aar_ddc6b16c8c549278679f348cf437d09b053ccd852776452bc256673e3268d796";
    let cutoff = "2026-01-02T00:00:00Z";
    let mut pending = pending_document();
    let stored = pending.get_document_mut("record").unwrap();
    stored.insert("created_at", cutoff);
    stored.insert("retry_at", 100_i64);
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
    drop(take_calls());
    assert!(worker::find_claimable(&requests, &mut session, 99, cutoff)
        .await
        .unwrap()
        .is_none());
    let observed = worker::find_claimable(&requests, &mut session, 100, cutoff)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(observed, pending);
    assert_eq!(take_calls(), ["find", "find"]);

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
    let mut invalid = claimed.clone();
    invalid.revision = 0;
    assert!(matches!(
        worker::replace_one(&requests, &mut session, filter.clone(), &invalid, 7).await,
        Err(WorkerStoreError::Domain(AgentAccessError::Invalid))
    ));
    assert!(take_calls().is_empty());
    worker::replace_one(&requests, &mut session, filter.clone(), &claimed, 7)
        .await
        .unwrap();
    assert_eq!(take_calls(), ["update"]);
    assert!(matches!(
        worker::replace_one(&requests, &mut session, filter, &claimed, 7).await,
        Err(WorkerStoreError::Domain(AgentAccessError::Conflict))
    ));
    assert_eq!(take_calls(), ["update"]);
    assert!(matches!(
        worker::read_leased(&requests, &mut session, &lease, 150, 7, record_decode).await,
        Err(WorkerStoreError::Domain(AgentAccessError::Conflict))
    ));
    assert_eq!(take_calls(), ["find"]);
    let mut wrong = lease.clone();
    wrong.token = "claim-1".into();
    assert!(matches!(
        worker::read_leased(&requests, &mut session, &wrong, 149, 7, record_decode).await,
        Err(WorkerStoreError::Domain(AgentAccessError::Conflict))
    ));
    assert_eq!(take_calls(), ["find"]);
    assert!(matches!(
        worker::read_leased(&requests, &mut session, &lease, 149, 7, |_| {
            calls.lock().unwrap().push("decode".into());
            Err("fixture decoder refused the record".into())
        })
        .await,
        Err(WorkerStoreError::Domain(AgentAccessError::Unavailable))
    ));
    assert_eq!(take_calls(), ["find", "decode"]);
    assert_eq!(
        worker::read_leased(&requests, &mut session, &lease, 149, 7, record_decode)
            .await
            .unwrap(),
        claimed
    );
    assert_eq!(take_calls(), ["find", "decode"]);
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

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI for a disposable loopback replica set"]
async fn access_request_reads_preserve_identity_and_history_order() {
    use std::sync::{Arc, Mutex};

    use cma_core_store::agent_access_requests::{digest, reads, request_id};
    use cma_kit_mongo::session::start_snapshot_transaction;
    use mongodb::event::{command::CommandEvent, EventHandler};
    use worker::WorkerStoreError;

    let mut options = fixture_client_options().await;
    let finds = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&finds);
    options.command_event_handler = Some(EventHandler::callback(move |event| match event {
        CommandEvent::Started(event) if event.command_name == "find" => {
            recorded.lock().unwrap().push(event.command);
        }
        _ => {}
    }));
    let take_finds = || std::mem::take(&mut *finds.lock().unwrap());
    let client = mongodb::Client::with_options(options).unwrap();
    let database = client.database(&format!("access_reads_{}", uuid::Uuid::new_v4().simple()));
    database.create_collection("requests").await.unwrap();
    let requests = database.collection::<Document>("requests");
    let fixture = read(&pending_document(), decode).unwrap();
    let make_record = |key: &str, created_at: &str, phase| {
        let mut record = fixture.clone();
        record.proposal.request_key = key.into();
        record.id = request_id(&record.requester, key).unwrap();
        record.body_sha256 = digest(&record.proposal).unwrap();
        record.created_at = created_at.into();
        record.phase = phase;
        record
    };
    let active = make_record("recent", "2026-01-02T00:00:03Z", AgentAccessPhase::Pending);
    let mut tied = [
        make_record("a", "2026-01-02T00:00:02Z", AgentAccessPhase::Pending),
        make_record("b", "2026-01-02T00:00:02Z", AgentAccessPhase::Pending),
    ];
    tied.sort_by(|left, right| left.id.cmp(&right.id));
    let failed = make_record("failed", "2026-01-02T00:00:04Z", AgentAccessPhase::Failed);
    let expected = [active.clone(), tied[0].clone(), tied[1].clone(), failed];
    let mut rows = expected
        .iter()
        .rev()
        .map(|request| document(request, 7).unwrap())
        .collect::<Vec<_>>();
    rows.extend([
        doc! {"_id": "foreign-owner", "record": {"phase": "pending", "created_at": "2026-01-02T00:00:05Z",
            "requester": {"agent_id": "agt_fixture", "owner": "foreign-owner"}}},
        doc! {"_id": "foreign-agent", "record": {"phase": "failed", "created_at": "2026-01-02T00:00:05Z",
            "requester": {"agent_id": "agt_other", "owner": "fixture-owner"}}},
    ]);
    requests.insert_many(rows).await.unwrap();

    assert_eq!(
        reads::find_request(&requests, &active.id, decode)
            .await
            .unwrap(),
        Some(active.clone())
    );
    assert!(
        reads::find_request(&requests, "missing-request", |_| panic!(
            "decoded missing row"
        ))
        .await
        .unwrap()
        .is_none()
    );
    let recorded = take_finds();
    assert_eq!(recorded.len(), 2);
    assert_eq!(
        recorded[0].get_document("filter").unwrap(),
        &doc! {"_id": &active.id}
    );
    assert_eq!(
        recorded[1].get_document("filter").unwrap(),
        &doc! {"_id": "missing-request"}
    );

    let mut session = client.start_session().await.unwrap();
    start_snapshot_transaction(&mut session).await.unwrap();
    assert_eq!(
        reads::list_owner_requests(
            &requests,
            &mut session,
            "agt_fixture",
            "fixture-owner",
            decode
        )
        .await
        .unwrap(),
        expected
    );
    let recorded = take_finds();
    assert_eq!(recorded.len(), 2);
    let phases = [
        "pending",
        "connecting",
        "waiting_quiet",
        "updating",
        "pausing",
        "granting",
        "reviving",
        "notifying",
    ];
    for (find, phase) in recorded
        .iter()
        .zip([doc! {"$in": phases}, doc! {"$nin": phases}])
    {
        assert_eq!(
            find.get_document("filter").unwrap(),
            &doc! {
                "record.requester.agent_id": "agt_fixture",
                "record.requester.owner": "fixture-owner",
                "record.phase": phase,
            }
        );
        assert_eq!(
            find.get_document("sort").unwrap().to_vec().unwrap(),
            doc! {"record.created_at": -1, "_id": 1}.to_vec().unwrap()
        );
        assert_eq!(find.get_i64("limit").unwrap(), 100);
        assert!(!find.get_bool("autocommit").unwrap());
    }
    assert_eq!(
        recorded[0].get_document("lsid").unwrap(),
        recorded[1].get_document("lsid").unwrap()
    );
    assert_eq!(
        recorded[0].get_i64("txnNumber").unwrap(),
        recorded[1].get_i64("txnNumber").unwrap()
    );
    assert!(recorded[0].get_bool("startTransaction").unwrap());
    assert!(!recorded[1].contains_key("startTransaction"));

    assert!(matches!(
        reads::list_owner_requests(
            &requests,
            &mut session,
            "agt_fixture",
            "fixture-owner",
            |_| { Err("fixture decoder refused the record".into()) }
        )
        .await,
        Err(WorkerStoreError::Domain(AgentAccessError::Unavailable))
    ));
    let refused = take_finds();
    assert_eq!(refused.len(), 1);
    assert_eq!(
        refused[0].get_document("filter").unwrap(),
        recorded[0].get_document("filter").unwrap()
    );

    let id = active.id.as_str();
    let owner = "fixture-owner";
    let agent = "agt_fixture";
    for agent in [None, Some(agent)] {
        assert_eq!(
            reads::read_owner_request(&requests, &mut session, id, owner, agent, decode)
                .await
                .unwrap(),
            active
        );
    }
    for (owner, agent) in [("foreign-owner", Some(agent)), (owner, Some("agt_other"))] {
        assert!(matches!(
            reads::read_owner_request(&requests, &mut session, id, owner, agent, |_| {
                panic!("decoded a request outside the supplied owner or Agent")
            })
            .await,
            Err(WorkerStoreError::Domain(AgentAccessError::NotFound))
        ));
    }
    assert!(matches!(
        reads::read_owner_request(&requests, &mut session, id, owner, None, |_| {
            Err("fixture decoder refused the qualified record".into())
        })
        .await,
        Err(WorkerStoreError::Domain(AgentAccessError::Unavailable))
    ));
    let owner_finds = take_finds();
    let expected = [
        doc! {"_id": id, "record.requester.owner": owner},
        doc! {"_id": id, "record.requester.owner": owner, "record.requester.agent_id": agent},
        doc! {"_id": id, "record.requester.owner": "foreign-owner", "record.requester.agent_id": agent},
        doc! {"_id": id, "record.requester.owner": owner, "record.requester.agent_id": "agt_other"},
        doc! {"_id": id, "record.requester.owner": owner},
    ];
    assert_eq!(owner_finds.len(), expected.len());
    for (find, filter) in owner_finds.iter().zip(expected) {
        assert_eq!(
            find.get_document("filter").unwrap().to_vec().unwrap(),
            filter.to_vec().unwrap()
        );
        assert_eq!(
            find.get_document("lsid").unwrap(),
            recorded[0].get_document("lsid").unwrap()
        );
        assert_eq!(
            find.get_i64("txnNumber").unwrap(),
            recorded[0].get_i64("txnNumber").unwrap()
        );
        assert!(!find.get_bool("autocommit").unwrap());
        assert!(!find.contains_key("startTransaction"));
    }
    session.abort_transaction().await.unwrap();
    database.drop().await.unwrap();
}

fn pending_document() -> Document {
    doc! {
        "_id": "aar_ddc6b16c8c549278679f348cf437d09b053ccd852776452bc256673e3268d796",
        "document_schema_version": 7_i64,
        "record": {
            "id": "aar_ddc6b16c8c549278679f348cf437d09b053ccd852776452bc256673e3268d796",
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
            "approved_at": Bson::Null, "retry_at": 0_i64, "created_at": "created",
            "updated_at": "updated", "revision": 1_i64, "error": Bson::Null,
        },
    }
}

fn decode(value: &Document) -> Result<AgentAccessRecord, String> {
    if !matches!(value.get_i64("document_schema_version"), Ok(7)) {
        return Err("unexpected schema version".into());
    }
    mongodb::bson::deserialize_from_bson(value["record"].clone()).map_err(|error| error.to_string())
}

#[test]
fn notification_payload_retains_its_message_key_and_dispatch() {
    use cma_core_store::agent_access_requests::AgentAccessNotificationIntent;
    use layer2_core::sandbox::agent_io::{AgentCommand, AgentInput};

    let mut record = read(&pending_document(), decode).unwrap();
    assert_eq!(record.notification_text(), Err(AgentAccessError::Conflict));

    record.id = "request-fixture".into();
    record.decision = Some(AgentAccessDecision::Approved {
        services: vec![ServiceId::new("calendar"), ServiceId::new("github")],
        command_key_hash: "a".repeat(64),
        connection: None,
        connection_binding: None,
        authorization: AgentAuthorizationRevision {
            replay_principal: None,
            authority_id: "personal:owner".into(),
            policy_revision: 1,
            grant_revision: None,
        },
    });
    let text = "The owner approved service access request request-fixture. The updated agent key has been delivered to this Sandbox with access to: calendar, github. Continue the original task in this conversation and retry the service operation that needed access. Do not print or reveal credentials.";
    assert_eq!(record.notification_text().unwrap(), text);
    assert_eq!(
        record.notification_key(),
        "agent-access:request-fixture:ready"
    );
    assert_eq!(
        record.notification_command().unwrap(),
        AgentCommand::message(text),
    );

    record.progress.notification_intent = Some(AgentAccessNotificationIntent {
        attempt: 0,
        agent_revision: 1,
        target_turn: Some(4),
        previous_commands: vec![],
    });
    assert_eq!(
        record.notification_key(),
        "agent-access:request-fixture:ready"
    );
    assert_eq!(
        record.notification_command().unwrap(),
        AgentCommand::Steer {
            input: AgentInput::text(text)
        },
    );
    record
        .progress
        .notification_intent
        .as_mut()
        .unwrap()
        .attempt = 2;
    assert_eq!(
        record.notification_key(),
        "agent-access:request-fixture:ready:2"
    );
}

#[test]
fn access_request_connection_binding_requires_exact_parent_and_scope() {
    use cma_core_store::agent_access_requests::ConnectionApprovalBinding;
    use layer2_core::sandbox::ServiceConnectionSelection;
    use layer2_core::SandboxId;

    let mut record = read(&pending_document(), decode).unwrap();
    record.phase = AgentAccessPhase::Connecting;
    record.approved_at = Some("approved".into());
    record.expected_scope_revision = Some(4);
    let connection = ServiceConnectionSelection {
        service: ServiceId::new("github"),
        connection_id: "connection-fixture".into(),
    };
    let binding = ConnectionApprovalBinding {
        sandbox_id: record.requester.sandbox_id.clone(),
        scope_revision: 4,
        credential_generation: 3,
    };
    for (selection, observed, valid) in [
        (None, None, true),
        (Some(connection.clone()), Some(binding.clone()), true),
        (None, Some(binding.clone()), false),
        (
            Some(connection.clone()),
            Some(ConnectionApprovalBinding {
                scope_revision: 5,
                ..binding.clone()
            }),
            false,
        ),
        (
            Some(connection),
            Some(ConnectionApprovalBinding {
                sandbox_id: SandboxId("sbx_other".into()),
                ..binding
            }),
            false,
        ),
    ] {
        record.decision = Some(AgentAccessDecision::Approved {
            command_key_hash: "a".repeat(64),
            services: vec![ServiceId::new("github")],
            connection: selection,
            connection_binding: observed,
            authorization: AgentAuthorizationRevision {
                replay_principal: None,
                authority_id: "personal:owner".into(),
                policy_revision: 1,
                grant_revision: None,
            },
        });
        let result = document(&record, 7);
        if valid {
            assert!(result.is_ok());
        } else {
            assert_eq!(result, Err(AgentAccessError::Invalid));
        }
    }
}

#[test]
fn access_request_envelope_requires_the_exact_stored_identity() {
    let mut stored = pending_document();
    assert!(read(&stored, decode).is_ok());
    stored.insert("_id", "another-request");
    assert_eq!(read(&stored, decode), Err(AgentAccessError::Unavailable));
    stored.remove("_id");
    assert_eq!(read(&stored, decode), Err(AgentAccessError::Unavailable));
}

#[test]
fn access_request_runtime_custody_requires_exact_hot_or_cold_evidence() {
    use cma_core_store::agent_access_requests::AgentAccessHotUpdate;

    let mut record = read(&pending_document(), decode).unwrap();
    record.phase = AgentAccessPhase::Failed;
    record.progress.sandbox_operation_fence = Some(0);
    assert_eq!(document(&record, 7), Err(AgentAccessError::Invalid));
    record.progress.sandbox_operation_fence = Some(1);
    assert_eq!(document(&record, 7), Err(AgentAccessError::Invalid));
    record.progress.revive_operation_id = Some("revive".into());
    assert!(document(&record, 7).is_ok());

    record.progress.revive_operation_id = None;
    record.progress.grant_generation_floor = Some(1);
    record.progress.sandbox_operation_fence = Some(0);
    let mut runtime = record.requester.runtime.clone();
    runtime.provision_generation = Some(3);
    record.progress.hot_update = Some(AgentAccessHotUpdate {
        runtime: runtime.clone(),
        lifecycle_next_authority: 2,
    });
    record.progress.delivered_runtime = Some(runtime);
    assert!(document(&record, 7).is_ok());
    record
        .progress
        .delivered_runtime
        .as_mut()
        .unwrap()
        .runtime_id = "other".into();
    assert_eq!(document(&record, 7), Err(AgentAccessError::Invalid));
    record.progress.delivered_runtime = None;
    record
        .progress
        .hot_update
        .as_mut()
        .unwrap()
        .lifecycle_next_authority = 0;
    assert_eq!(document(&record, 7), Err(AgentAccessError::Invalid));
}

#[test]
fn access_request_header_rejects_missing_or_foreign_evidence() {
    let recorded = read(&pending_document(), decode).unwrap();
    let mut changed = recorded.clone();
    changed.revision = 0;
    assert_eq!(document(&changed, 7), Err(AgentAccessError::Invalid));
    changed.revision = recorded.revision;
    changed.id = "another-request".into();
    assert_eq!(document(&changed, 7), Err(AgentAccessError::Invalid));
    changed.id = recorded.id.clone();
    changed.body_sha256 = "a".repeat(64);
    assert_eq!(document(&changed, 7), Err(AgentAccessError::Invalid));
    changed.body_sha256 = recorded.body_sha256.clone();
    changed.requester.agent_id = layer2_core::AgentId("agt_other".into());
    assert_eq!(document(&changed, 7), Err(AgentAccessError::Invalid));
    changed.requester.agent_id = recorded.requester.agent_id.clone();
    changed.requester.conversation = "a".repeat(512);
    assert!(document(&changed, 7).is_ok());
    changed.requester.conversation.push('a');
    assert_eq!(document(&changed, 7), Err(AgentAccessError::Invalid));
    changed.requester.conversation = "native\u{0080}".into();
    assert_eq!(document(&changed, 7), Err(AgentAccessError::Invalid));
    changed.requester.conversation = recorded.requester.conversation;
    changed.updated_at.clear();
    assert_eq!(document(&changed, 7), Err(AgentAccessError::Invalid));
    changed.updated_at = "updated".into();
    changed.progress.delivered_conversation_generation = Some(1);
    assert_eq!(document(&changed, 7), Err(AgentAccessError::Invalid));
    changed.progress.delivered_runtime = Some(changed.requester.runtime.clone());
    changed.progress.delivered_conversation_generation = Some(0);
    assert_eq!(document(&changed, 7), Err(AgentAccessError::Invalid));
    changed.progress.delivered_conversation_generation = Some(1);
    assert!(document(&changed, 7).is_ok());
}

#[test]
fn access_request_notification_keeps_history_and_phase() {
    use cma_core_store::agent_access_requests::{
        AgentAccessHotUpdate, AgentAccessNotificationIntent, AgentAccessProgress,
    };
    use layer2_core::ids::AgentCommandId;

    let mut record = read(&pending_document(), decode).unwrap();
    let mut runtime = record.requester.runtime.clone();
    runtime.provision_generation = Some(3);
    record.progress = AgentAccessProgress {
        hot_update: Some(AgentAccessHotUpdate {
            runtime,
            lifecycle_next_authority: 1,
        }),
        grant_generation_floor: Some(2),
        notification_intent: Some(AgentAccessNotificationIntent {
            attempt: 2,
            agent_revision: 1,
            target_turn: None,
            previous_commands: vec![AgentCommandId("acmd_past".into())],
        }),
        ..AgentAccessProgress::default()
    };
    assert_eq!(document(&record, 7), Err(AgentAccessError::Invalid));
    record.phase = AgentAccessPhase::Failed;
    assert!(document(&record, 7).is_ok());
    record.progress.notification_command_id = Some(AgentCommandId("acmd_past".into()));
    assert_eq!(document(&record, 7), Err(AgentAccessError::Invalid));
    record.progress.notification_command_id = Some(AgentCommandId("acmd_current".into()));
    assert!(document(&record, 7).is_ok());
    let history = &mut record
        .progress
        .notification_intent
        .as_mut()
        .unwrap()
        .previous_commands;
    history.push(AgentCommandId("acmd_past".into()));
    assert_eq!(document(&record, 7), Err(AgentAccessError::Invalid));
    let history = &mut record
        .progress
        .notification_intent
        .as_mut()
        .unwrap()
        .previous_commands;
    history[1] = AgentCommandId(String::new());
    assert_eq!(document(&record, 7), Err(AgentAccessError::Invalid));
    let history = &mut record
        .progress
        .notification_intent
        .as_mut()
        .unwrap()
        .previous_commands;
    history[1] = AgentCommandId("acmd_other".into());
    assert!(document(&record, 7).is_ok());
}

#[test]
fn access_request_latches_earlier_progress() {
    use cma_core_store::agent_access_requests::AgentAccessProgress;

    let previous = AgentAccessProgress {
        renewed_from: Some("original".into()),
        pause_operation_id: Some("pause".into()),
        grant_generation_floor: Some(2),
        sandbox_operation_fence: Some(7),
        delivered_conversation_generation: Some(9),
        ..AgentAccessProgress::default()
    };
    let mut next = previous.clone();
    assert!(next.extends(&previous));
    next.revive_operation_id = Some("revive".into());
    assert!(next.extends(&previous));
    next.pause_operation_id = None;
    assert!(!next.extends(&previous));
    next.pause_operation_id = previous.pause_operation_id.clone();
    next.sandbox_operation_fence = None;
    assert!(!next.extends(&previous));
    next.sandbox_operation_fence = previous.sandbox_operation_fence;
    next.delivered_conversation_generation = Some(10);
    assert!(!next.extends(&previous));
}

#[test]
fn access_request_approval_scope_controls_serialization() {
    use cma_core_store::agent_access_requests::AgentAccessScopeMode;

    let mut record = read(&pending_document(), decode).unwrap();
    assert_eq!(record.approved_services(), Err(AgentAccessError::Conflict));
    assert!(!document(&record, 7)
        .unwrap()
        .get_document("record")
        .unwrap()
        .contains_key("scope_mode"));
    record.scope_mode = AgentAccessScopeMode::Replace {
        expected_services: vec![],
    };
    assert_eq!(
        document(&record, 7)
            .unwrap()
            .get_document("record")
            .unwrap()
            .get_document("scope_mode")
            .unwrap(),
        &doc! {"type": "replace", "expected_services": []},
    );
    record.decision = Some(AgentAccessDecision::Denied {
        command_key_hash: "denial".into(),
    });
    assert_eq!(record.approved_services(), Err(AgentAccessError::Conflict));
    record.decision = Some(AgentAccessDecision::Approved {
        command_key_hash: "a".repeat(64),
        services: vec![ServiceId::new("github")],
        connection: None,
        connection_binding: None,
        authorization: AgentAuthorizationRevision {
            replay_principal: None,
            authority_id: "personal:owner".into(),
            policy_revision: 1,
            grant_revision: None,
        },
    });
    assert_eq!(
        record.approved_services().unwrap(),
        &[ServiceId::new("github")]
    );
}

#[test]
fn access_request_approval_validates_exact_scope() {
    let mut record = read(&pending_document(), decode).unwrap();
    record.phase = AgentAccessPhase::Connecting;
    record.approved_at = Some("approved".into());
    let authorization = AgentAuthorizationRevision {
        replay_principal: None,
        authority_id: "personal:owner".into(),
        policy_revision: 1,
        grant_revision: None,
    };
    for (services, width, expected) in [
        (vec!["github"], 64, Ok(())),
        (vec!["git", "github"], 64, Ok(())),
        (vec!["calendar", "github"], 64, Ok(())),
        (vec!["calendar"], 64, Err(AgentAccessError::Invalid)),
        (
            vec!["github", "calendar"],
            64,
            Err(AgentAccessError::Invalid),
        ),
        (vec!["github", "github"], 64, Err(AgentAccessError::Invalid)),
        (vec!["github"], 63, Err(AgentAccessError::Invalid)),
        (vec!["github"], 65, Err(AgentAccessError::Invalid)),
    ] {
        record.decision = Some(AgentAccessDecision::Approved {
            command_key_hash: "a".repeat(width),
            services: services
                .iter()
                .map(|service| ServiceId::new(*service))
                .collect(),
            connection: None,
            connection_binding: None,
            authorization: authorization.clone(),
        });
        assert_eq!(
            document(&record, 7).map(|_| ()),
            expected,
            "{services:?}, {width}"
        );
    }
}
