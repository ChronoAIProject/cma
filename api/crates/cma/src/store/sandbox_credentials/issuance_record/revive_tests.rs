use super::*;
use crate::sandbox::worker::fenced_timeout::{OperationResource, QuiescenceTarget};
use crate::store::{AuthEncryptionKey, MongoSandboxStore};
use layer2_core::sandbox::{lifecycle::ActiveOpLease, store::SandboxStoreError};
use mongodb::{
    bson::{Bson, DateTime},
    event::{command::CommandEvent, EventHandler},
    options::ClientOptions,
    Client,
};
use std::sync::{Arc, Mutex};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn revive_rollback_issuance_keeps_its_read_order_and_session() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set URI");
    let name = format!("revive_issuance_{}", uuid::Uuid::new_v4().simple());
    let commands = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&commands);
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if event.command_name == "find" {
                observed.lock().unwrap().push(event.command);
            }
        }
    }));
    let client = Client::with_options(options).unwrap();
    let database = client.database(&name);
    let key =
        AuthEncryptionKey::from_base64("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=").unwrap();
    let custody = MongoSandboxCredentialStore::handles(&database, "test", &key).unwrap();
    let mut sandbox = MongoSandboxStore::retained_pause_fixture_sandbox();
    sandbox.credential.key_generation = 1;
    sandbox.credential.source = SandboxCredentialSource::Managed;
    let mut ctx = OperationContext {
        sandbox_id: sandbox.id.clone(),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(
            None,
            "revive-rollback-test".into(),
            MajorOpKind::ReviveSandbox,
            "fixture-worker".into(),
            DateTime::now().timestamp_millis(),
        )
        .unwrap(),
        owner_epoch: 3,
        runtime_generation: 4,
        attempt: 1,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: "fixture-allocation".into(),
            claim: None,
            controller: None,
        },
    };
    let conflicts = |answer: Result<ReviveIssuanceDisposition, ApplyError>| {
        assert!(matches!(
            answer,
            Err(ApplyError::Domain(SandboxStoreError::Conflict))
        ));
    };
    let reads = |expected: &[&str]| {
        let sent = std::mem::take(&mut *commands.lock().unwrap());
        assert_eq!(
            sent.iter()
                .map(|cmd| cmd.get_str("find").unwrap())
                .collect::<Vec<_>>(),
            expected
        );
        if let Some(first) = sent.first() {
            let session = first.get_document("lsid").unwrap();
            for cmd in &sent {
                assert_eq!(cmd.get_document("lsid").unwrap(), session);
                assert_eq!(cmd.get("txnNumber"), first.get("txnNumber"));
                assert_eq!(cmd.get_bool("autocommit").ok(), Some(false));
                assert!(cmd.contains_key("txnNumber"));
            }
        }
    };
    let read = async |sandbox: &Sandbox, ctx: &OperationContext, generation| {
        let mut session = client.start_session().await.unwrap();
        session.start_transaction().await.unwrap();
        let result = custody
            .revive_issuance_for_rollback(&mut session, sandbox, ctx, generation)
            .await;
        session.abort_transaction().await.unwrap();
        result
    };
    conflicts(read(&sandbox, &ctx, 2).await);
    reads(&[]);
    ctx.lease.phase = OpExecPhase::FencingRollback;
    let foreign = OperationContext {
        sandbox_id: layer2_core::SandboxId::generate(),
        ..ctx.clone()
    };
    conflicts(read(&sandbox, &foreign, 2).await);
    reads(&[]);
    conflicts(read(&sandbox, &ctx, 3).await);
    reads(&[]);
    let mut exhausted = sandbox.clone();
    exhausted.credential.key_generation = u64::MAX;
    conflicts(read(&exhausted, &ctx, 0).await);
    reads(&[]);
    conflicts(read(&sandbox, &ctx, 2).await);
    reads(&["sandboxes"]);

    let renewal =
        cma_core_store::retained_provider_readback::ReviveCredentialRenewal::for_next_generation(
            &sandbox,
        )
        .unwrap();
    custody.sandboxes.insert_one(doc! {
        "_id": sandbox.id.as_str(), "shard_id": i32::from(layer2_core::sandbox_shard_id(sandbox.id.as_str())),
        "status": "reviving", "owner": sandbox.owner.as_str(),
        "op_lease": bson::serialize_to_document(&ctx.lease).unwrap(),
        "owner_epoch": 3_i64, "runtime_generation": 4_i64, "op_attempt": 1_i64,
        "op_quiescence_target": bson::serialize_to_document(&ctx.quiescence_target).unwrap(),
        "record": {"credential": bson::serialize_to_document(&sandbox.credential).unwrap()},
        "op_revive_credential_renewal": bson::serialize_to_document(&renewal).unwrap(),
    }).await.unwrap();
    let issuance = "sandbox_credential_issuance";
    let material = "sandbox_credentials";
    let identity = doc! {"_id": sandbox.id.as_str()};
    assert!(matches!(
        read(&sandbox, &ctx, 2).await.unwrap(),
        ReviveIssuanceDisposition::NoDispatch
    ));
    reads(&["sandboxes", issuance]);
    custody
        .sandboxes
        .update_one(
            identity.clone(),
            doc! {"$set": {"credential_issuance_fence": 1_i64}},
        )
        .await
        .unwrap();
    conflicts(read(&sandbox, &ctx, 2).await);
    reads(&["sandboxes", issuance]);

    let mint_op_id = ctx.keys().credential_issuance_key().as_str().to_owned();
    let provider = "b".repeat(64);
    let digest = "c".repeat(64);
    custody.intents.insert_one(doc! {
        "_id": sandbox.id.as_str(), "document_schema_version": 1_i64,
        "record": {
            "operation_id": &mint_op_id, "sandbox_id": sandbox.id.as_str(),
            "owner": sandbox.owner.as_str(), "generation": 2_i64,
            "identity": {"kind": "prepared", "provider_identity": &provider, "request_digest": &digest},
            "original_holder": "fixture-worker", "original_fence": i64::try_from(ctx.lease.originating_fence()).unwrap(),
            "created_at": "2027-01-02T00:00:00Z", "next_check_at": "2027-01-02T00:01:00Z", "state": "unknown",
        }
    }).await.unwrap();
    assert!(matches!(
        read(&sandbox, &ctx, 2).await.unwrap(),
        ReviveIssuanceDisposition::Unknown { mint_op_id: op, provider_identity, request_digest }
            if op == mint_op_id && provider_identity == provider && request_digest == digest
    ));
    reads(&["sandboxes", issuance]);
    custody
        .intents
        .update_one(identity, doc! {"$set": {"record.state": "accepted"}})
        .await
        .unwrap();
    conflicts(read(&sandbox, &ctx, 2).await);
    reads(&["sandboxes", issuance, material]);

    let credential_id = super::super::credential_id(&sandbox.id, 2);
    let raw = database.collection::<Document>(material);
    let key_id = "key_fixture";
    raw.insert_one(doc! {
        "_id": &credential_id, "document_schema_version": 1_i64,
        "sandbox_id": sandbox.id.as_str(), "owner": sandbox.owner.as_str(), "generation": 2_i64,
        "source": {"kind": "provided", "key_sha256": "d".repeat(64)},
        "provider_key_id": key_id, "provider_state_version": 1_i64,
        "issued_at": "2027-01-02T00:00:00Z", "expires_at": "2027-02-02T00:00:00Z",
        "grant_fingerprint": "f".repeat(64),
        "value": {"version": 1, "nonce": Bson::Binary(mongodb::bson::Binary { subtype: mongodb::bson::spec::BinarySubtype::Generic, bytes: vec![] }),
            "ciphertext": Bson::Binary(mongodb::bson::Binary { subtype: mongodb::bson::spec::BinarySubtype::Generic, bytes: vec![] })},
    }).await.unwrap();
    conflicts(read(&sandbox, &ctx, 2).await);
    reads(&["sandboxes", issuance, material]);
    raw.update_one(
        doc! {"_id": &credential_id},
        doc! {"$set": {"source": {"kind": "managed"}}},
    )
    .await
    .unwrap();
    assert!(matches!(
        read(&sandbox, &ctx, 2).await.unwrap(),
        ReviveIssuanceDisposition::Accepted { provider_identity, provider_key_id }
            if provider_identity == provider && provider_key_id == key_id
    ));
    reads(&["sandboxes", issuance, material]);
    database.drop().await.unwrap();
}

#[test]
fn revive_issuance_projects_every_typed_credential_source() {
    use layer2_core::sandbox::{InitialServiceConnection, ServiceConnectionSelection};
    use layer2_core::ServiceId;
    use IssuedCredentialSource as Projected;
    use SandboxCredentialSource as Source;

    let project = revive::issued_source;
    assert_eq!(project(&Source::Managed), Projected::Managed);
    for (requirement, access) in [
        (
            RepositoryCredentialRequirement::PublicRepositoryWrite,
            IssuedRepositoryAccess::PublicWrite,
        ),
        (
            RepositoryCredentialRequirement::PrivateRepositoryRead,
            IssuedRepositoryAccess::PrivateRead,
        ),
    ] {
        let source = Source::ManagedConnection {
            initial: InitialServiceConnection {
                selection: ServiceConnectionSelection {
                    service: ServiceId::new("source-control"),
                    connection_id: "connection-one".into(),
                },
                requirement,
                repository: "owner/repository".into(),
            },
        };
        assert_eq!(
            project(&source),
            Projected::ManagedConnection {
                service: "source-control",
                connection: "connection-one",
                access,
                repository: "owner/repository",
            }
        );
    }
    let supplied = Source::Provided {
        key_sha256: "supplied-hash".into(),
    };
    assert_eq!(project(&supplied), Projected::Provided("supplied-hash"));
    for endpoint in [None, Some("https://example.invalid/tools")] {
        let binding = Source::Binding {
            binding_id: "binding-one".into(),
            tool_endpoint: endpoint.map(str::to_owned),
        };
        assert_eq!(
            project(&binding),
            Projected::Binding {
                id: "binding-one",
                tool_endpoint: endpoint
            }
        );
    }
}
