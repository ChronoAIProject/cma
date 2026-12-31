use super::binding_evidence_tests::{attach_borrowed, borrowed_pair, insert_ordinary_agent};
use super::*;
use crate::auth::persistence::SecretValue;
use crate::config::ProviderToolRelay;
use crate::sandbox::{CredentialMaterial, SandboxCredentialCustody};
use crate::store::bindings::mongo_tests;
use crate::store::{AuthEncryptionKey, MongoSandboxCredentialStore};
use base64::Engine as _;
use layer2_core::sandbox::binding::{BindingState, BindingWork};
use layer2_core::sandbox::store::{AgentStore, SandboxStore};
use layer2_core::AgentId;
use mongodb::bson::Bson;
use mongodb::event::{command::CommandEvent, EventHandler};
use mongodb::options::ClientOptions;
use mongodb::Client;
use sha2::{Digest, Sha256};
use std::sync::Mutex;

const RELAY_ORIGIN: &str = "https://cma.example.test/";
const RELAY_ISSUER: &str = "nyx_test_issuer_index_verification";
const INDEX_SCAN_STAGES: &[&str] = &["IXSCAN", "EXPRESS_IXSCAN", "DISTINCT_SCAN"];

fn declared_index(name: &str) -> Document {
    crate::store::bindings::indexes_v1::indexes(CONVERSATIONS)
        .into_iter()
        .find(|index| index.get_str("name").ok() == Some(name))
        .expect("declared binding_conversations index must exist")
}

fn plan_has_stage(node: &Document, stages: &[&str], index_name: Option<&str>) -> bool {
    let matched = node
        .get_str("stage")
        .ok()
        .is_some_and(|s| stages.contains(&s))
        && index_name.is_none_or(|name| node.get_str("indexName").ok() == Some(name));
    if matched {
        return true;
    }
    [
        "inputStage",
        "outerStage",
        "innerStage",
        "queryPlan",
        "winningPlan",
        "child",
    ]
    .iter()
    .any(|k| {
        node.get_document(k)
            .is_ok_and(|c| plan_has_stage(c, stages, index_name))
    }) || ["inputStages", "children"].iter().any(|k| {
        node.get_array(k).is_ok_and(|a| {
            a.iter()
                .filter_map(Bson::as_document)
                .any(|c| plan_has_stage(c, stages, index_name))
        })
    })
}

fn stat_i64(stats: &Document, field: &str) -> i64 {
    match stats.get(field) {
        Some(Bson::Int32(value)) => i64::from(*value),
        Some(Bson::Int64(value)) => *value,
        other => panic!("expected integer explain counter for {field}, got {other:?}"),
    }
}

#[test]
fn resolve_and_relay_queries_align_with_binding_conversations_indexes() {
    let owner_keys: Vec<_> = declared_index(super::super::associations::INDEX)
        .get_document("key")
        .unwrap()
        .keys()
        .cloned()
        .collect();
    assert_eq!(owner_keys, vec!["record.owner", "record.agent_id", "_id"]);
    assert_eq!(
        owner_agent_conversation_query("owner-1", "agt_1"),
        doc! {"record.owner": "owner-1", "record.agent_id": "agt_1", "record.borrowed": {"$ne": true}}
    );

    let unique = declared_index("binding_generation_agent");
    assert_eq!(unique.get_bool("unique").ok(), Some(true));
    let unique_keys: Vec<_> = unique
        .get_document("key")
        .unwrap()
        .keys()
        .cloned()
        .collect();
    assert_eq!(
        unique_keys,
        vec!["binding_id", "generation", "record.agent_id"]
    );
    assert_eq!(
        binding_generation_agent_query("bnd-1", 3, "agt_1").unwrap(),
        doc! {"binding_id": "bnd-1", "generation": 3_i64, "record.agent_id": "agt_1", "record.borrowed": {"$ne": true}}
    );
    assert!(matches!(
        binding_generation_agent_query("bnd-1", u64::MAX, "agt_1"),
        Err(AdapterError::Unavailable(_))
    ));

    let mut parent = mongo_tests::binding();
    parent.state = BindingState::Ready;
    parent.work = BindingWork::Idle;
    let conversation = BindingConversation::new(
        &parent,
        "conversation_indexed".into(),
        mongo_tests::NOW.into(),
    )
    .unwrap();
    let encoded = conversation_document(&conversation).unwrap();
    assert_eq!(
        encoded.get_str("binding_id").ok(),
        Some(conversation.binding_id.as_str())
    );
    assert_eq!(encoded.get_i64("generation").ok(), Some(1));
    assert_eq!(read_conversation(encoded.clone()).unwrap(), conversation);
    for (field, value) in [
        ("binding_id", Bson::String("other-binding".into())),
        ("generation", Bson::Int64(2)),
    ] {
        let mut tampered = encoded.clone();
        tampered.insert(field, value);
        assert!(read_conversation(tampered).is_err());
    }

    let (borrowed, borrowed_conv) = borrowed_pair(
        &parent,
        "borrowed-check",
        conversation.agent_id.clone(),
        conversation.worktree_id.clone(),
    );
    validate_binding_write(None, None, &borrowed).unwrap();
    validate_conversation_write(&borrowed, borrowed.revision, None, None, &borrowed_conv).unwrap();

    let v8_plan = doc! {"queryPlan": {"stage": "FETCH", "inputStage": {"stage": "EXPRESS_IXSCAN", "indexName": "binding_generation_agent"}}};
    assert!(plan_has_stage(
        &v8_plan,
        INDEX_SCAN_STAGES,
        Some("binding_generation_agent")
    ));
    assert!(!plan_has_stage(&v8_plan, &["COLLSCAN"], None));
}

#[test]
fn agent_identity_projection_and_reader_fail_closed_on_corrupt_or_mismatched_rows() {
    assert_eq!(
        agent_identity_projection(),
        doc! {
            "document_schema_version": 1,
            "owner": 1,
            "sandbox_id": 1,
            "creation_key": 1,
            "record.owner": 1,
            "record.sandbox_id": 1,
            "record.creation_key": 1,
        }
    );
    for version in [
        Bson::Int64(1),
        Bson::Int64(2),
        Bson::Int32(1),
        Bson::Int32(2),
    ] {
        let valid = doc! {
            "_id": "agt_1", "document_schema_version": version,
            "owner": "owner-1", "sandbox_id": "sbx_1", "creation_key": "manual:1",
            "record": {"owner": "owner-1", "sandbox_id": "sbx_1", "creation_key": "manual:1"},
        };
        assert_eq!(
            agent_identity(&valid, "agt_1").unwrap(),
            AgentIdentity {
                agent_id: "agt_1",
                owner: "owner-1",
                sandbox_id: "sbx_1",
                creation_key: "manual:1",
            }
        );
    }
    for invalid in [
        doc! {"_id": "agt_1", "owner": "owner-1", "sandbox_id": "sbx_1", "creation_key": "k", "record": {"owner": "owner-1", "sandbox_id": "sbx_1", "creation_key": "k"}},
        doc! {"_id": "agt_1", "document_schema_version": 3_i64, "owner": "owner-1", "sandbox_id": "sbx_1", "creation_key": "k", "record": {"owner": "owner-1", "sandbox_id": "sbx_1", "creation_key": "k"}},
        doc! {"_id": "agt_1", "document_schema_version": 0_i64, "owner": "owner-1", "sandbox_id": "sbx_1", "creation_key": "k", "record": {"owner": "owner-1", "sandbox_id": "sbx_1", "creation_key": "k"}},
        doc! {"_id": "agt_other", "document_schema_version": 1_i64, "owner": "owner-1", "sandbox_id": "sbx_1", "creation_key": "k", "record": {"owner": "owner-1", "sandbox_id": "sbx_1", "creation_key": "k"}},
        doc! {"_id": "agt_1", "document_schema_version": 1_i64, "owner": "", "sandbox_id": "sbx_1", "creation_key": "k", "record": {"owner": "", "sandbox_id": "sbx_1", "creation_key": "k"}},
        doc! {"_id": "agt_1", "document_schema_version": 1_i64, "owner": "owner-1", "sandbox_id": "sbx_1", "creation_key": "k", "record": {"owner": "owner-2", "sandbox_id": "sbx_1", "creation_key": "k"}},
        doc! {"_id": "agt_1", "document_schema_version": 1_i64, "owner": "owner-1", "sandbox_id": "sbx_1", "creation_key": "k", "record": {"owner": "owner-1", "sandbox_id": "sbx_2", "creation_key": "k"}},
        doc! {"_id": "agt_1", "document_schema_version": 1_i64, "owner": "owner-1", "sandbox_id": "sbx_1", "creation_key": "k", "record": {"owner": "owner-1", "sandbox_id": "sbx_1", "creation_key": "other"}},
        doc! {"_id": "agt_1", "document_schema_version": 1_i64, "owner": "owner-1", "sandbox_id": "sbx_1", "creation_key": "k"},
    ] {
        assert!(
            matches!(
                agent_identity(&invalid, "agt_1"),
                Err(AdapterError::Unavailable(_))
            ),
            "expected fail-closed Unavailable for {invalid:?}"
        );
    }
}

async fn explain_conversations(db: &Database, filter: Document) -> (Document, Document) {
    let explain = db
        .run_command(doc! {
            "explain": {"find": CONVERSATIONS, "filter": filter, "limit": 1_i32},
            "verbosity": "executionStats",
        })
        .await
        .unwrap();
    let winning = explain
        .get_document("queryPlanner")
        .unwrap()
        .get_document("winningPlan")
        .unwrap()
        .clone();
    (
        winning,
        explain.get_document("executionStats").unwrap().clone(),
    )
}

async fn assert_indexed_plan(db: &Database, filter: Document, index: &str, max: i64) {
    let (plan, stats) = explain_conversations(db, filter).await;
    assert!(!plan_has_stage(&plan, &["COLLSCAN"], None), "{plan:?}");
    assert!(
        plan_has_stage(&plan, INDEX_SCAN_STAGES, Some(index)),
        "{plan:?}"
    );
    assert!(stat_i64(&stats, "totalKeysExamined") <= max, "{stats:?}");
    assert!(stat_i64(&stats, "totalDocsExamined") <= max, "{stats:?}");
}

async fn traced_relay_source(
    store: &MongoSandboxStore,
    database: &str,
    binding: &ProviderBinding,
) -> (Arc<MongoProviderToolSource>, Arc<Mutex<Vec<Document>>>) {
    let filters: Arc<Mutex<Vec<Document>>> = Arc::new(Mutex::new(Vec::new()));
    let observed = filters.clone();
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if event.command_name == "find"
                && event.command.get_str("find").ok() == Some(CONVERSATIONS)
            {
                if let Ok(filter) = event.command.get_document("filter") {
                    observed.lock().unwrap().push(filter.clone());
                }
            }
        }
    }));
    let client = Client::with_options(options).unwrap();
    let traced_store = Arc::new(MongoSandboxStore::open(&client, database).await.unwrap());
    let key = AuthEncryptionKey::from_base64(
        &base64::engine::general_purpose::STANDARD.encode([9_u8; 32]),
    )
    .unwrap();
    let custody = Arc::new(
        MongoSandboxCredentialStore::open(&client, database, "index-test", &key)
            .await
            .unwrap(),
    );
    let sandbox = store
        .get_sandbox(&binding.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    custody
        .insert(CredentialMaterial {
            github_route: None,
            sandbox_id: sandbox.id,
            owner: sandbox.owner,
            authority: sandbox.credential.current.unwrap(),
            source: sandbox.credential.source,
            value: SecretValue::new(RELAY_ISSUER.into()),
        })
        .await
        .unwrap();
    let source = MongoProviderToolSource::with_relay(
        traced_store,
        custody,
        Some(ProviderToolRelay {
            bindings: vec![binding.binding_id.clone()],
            from_endpoint: binding.tool_endpoint.clone().unwrap(),
            upstream: format!("{RELAY_ORIGIN}event-gateway/mcp"),
        }),
        RELAY_ORIGIN,
        &key,
    )
    .unwrap();
    (source, filters)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_provider_tool_queries_use_declared_indexes_and_avoid_collscan() {
    let (client, database, store) = mongo_tests::fixture().await;
    let db = client.database(&database);
    let (binding, conversation, request) =
        tests::setup_with_key(&store, format!("{:x}", Sha256::digest(RELAY_ISSUER))).await;
    for idx in 0..6 {
        let extra = BindingConversation::new(
            &binding,
            format!("sibling_conversation_{idx:04}"),
            mongo_tests::NOW.into(),
        )
        .unwrap();
        store
            .save_binding_conversation(binding.revision, None, extra)
            .await
            .unwrap();
    }
    attach_borrowed(
        &store,
        &binding,
        "borrowed-managed-agent",
        conversation.agent_id.clone(),
        conversation.worktree_id.clone(),
    )
    .await;
    let managed = store
        .get_agent(&conversation.agent_id)
        .await
        .unwrap()
        .unwrap();
    let managed_sandbox = store
        .get_sandbox(&binding.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let plain = insert_ordinary_agent(&store, &managed_sandbox, &managed, "manual-plain").await;
    let borrowed_only =
        insert_ordinary_agent(&store, &managed_sandbox, &managed, "manual-borrowed").await;
    attach_borrowed(
        &store,
        &binding,
        "borrowed-plain-agent",
        borrowed_only.id.clone(),
        borrowed_only.worktree_id.clone(),
    )
    .await;

    // Reproduce the legacy COLLSCAN and legacy unindexed binding_id+generation lookup.
    let (legacy_resolve, _) = explain_conversations(
        &db,
        doc! {"record.agent_id": plain.id.as_str(), "record.borrowed": {"$ne": true}},
    )
    .await;
    assert!(
        plan_has_stage(&legacy_resolve, &["COLLSCAN"], None),
        "{legacy_resolve:?}"
    );
    let (legacy_relay, _) = explain_conversations(
        &db,
        doc! {
            "record.agent_id": conversation.agent_id.as_str(),
            "record.binding_id": &binding.binding_id,
            "record.generation": 1_i64,
            "record.borrowed": {"$ne": true},
        },
    )
    .await;
    assert!(!plan_has_stage(
        &legacy_relay,
        INDEX_SCAN_STAGES,
        Some("binding_generation_agent")
    ));

    // Verify new queries hit owner_agent_association and binding_generation_agent.
    let owner_index = super::super::associations::INDEX;
    assert_indexed_plan(
        &db,
        owner_agent_conversation_query(plain.owner.as_str(), plain.id.as_str()),
        owner_index,
        0,
    )
    .await;
    assert_indexed_plan(
        &db,
        owner_agent_conversation_query(managed.owner.as_str(), managed.id.as_str()),
        owner_index,
        2,
    )
    .await;
    let relay_query = binding_generation_agent_query(
        &binding.binding_id,
        binding.generation,
        conversation.agent_id.as_str(),
    )
    .unwrap();
    assert_indexed_plan(&db, relay_query.clone(), "binding_generation_agent", 1).await;

    // Trace actual find commands sent during resolve and unconfirmed relay setup auth.
    let (source, filters) = traced_relay_source(&store, &database, &binding).await;
    let runtime = RuntimeHandle("provider-runtime".into());
    let make_request = |agent_id: &AgentId| {
        let mut opts = request.options.clone();
        opts.slot = layer3_adapter::AgentSlot(agent_id.to_string());
        AgentOpenRequest::new(format!("agent:{agent_id}:open:v1"), opts, None)
    };
    assert!(source
        .resolve(&runtime, &make_request(&plain.id), 1)
        .await
        .unwrap()
        .is_none());
    assert!(source
        .resolve(&runtime, &make_request(&borrowed_only.id), 1)
        .await
        .unwrap()
        .is_none());
    let attachment = source
        .resolve(&runtime, &request, 1)
        .await
        .unwrap()
        .expect("managed binding agent resolves despite sibling borrowed association");
    let resolve_filters = std::mem::take(&mut *filters.lock().unwrap());
    assert_eq!(resolve_filters.len(), 3);
    for filter in resolve_filters {
        assert!(filter.get_str("record.owner").is_ok(), "{filter:?}");
        assert!(filter.get_str("record.agent_id").is_ok(), "{filter:?}");
    }

    // Missing or corrupt Agent rows fail closed before scanning conversations.
    assert!(matches!(
        source
            .resolve(&runtime, &make_request(&AgentId::generate()), 1)
            .await,
        Err(AdapterError::Rejected(_))
    ));
    store
        .agents
        .update_one(
            doc! {"_id": plain.id.as_str()},
            doc! {"$set": {"owner": "corrupt-owner"}},
        )
        .await
        .unwrap();
    assert!(matches!(
        source.resolve(&runtime, &make_request(&plain.id), 1).await,
        Err(AdapterError::Unavailable(_))
    ));
    assert!(filters.lock().unwrap().is_empty());

    // Unconfirmed relay setup reuses the conversation fetched in current_relay_lineage.
    let capability = source
        .relay
        .as_ref()
        .unwrap()
        .capability(attachment.provenance_sha256());
    let authenticated = source.authenticate_relay(&capability, true).await.unwrap();
    assert_eq!(authenticated.credential.expose(), RELAY_ISSUER);
    let auth_filters = std::mem::take(&mut *filters.lock().unwrap());
    assert_eq!(auth_filters, vec![relay_query]);
    db.drop().await.unwrap();
}
