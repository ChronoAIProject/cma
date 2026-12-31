use cma_core_store::binding_version::integer;
use cma_gateway::binding_documents::{
    binding_document, binding_record, conversation_document, conversation_record,
};
use layer2_core::{
    profiles::{content_digest, AgentProvider, ProfileCapacityBounds},
    sandbox::{
        binding::{
            map_profile, BindingConversation, BindingState, BindingWork, ExistingBindingAgent,
            PreviousBindingEnvironment, ProviderBinding,
        },
        store::SandboxStoreError,
    },
    AgentId, SubjectId, WorktreeId,
};
use mongodb::bson::{Bson, Document};
use serde_json::json;

const NOW: &str = "2026-09-22T00:00:00Z";

fn binding() -> ProviderBinding {
    let profile = json!({
        "schema_version":1,
        "metadata":{"name":"stored-binding","owner":{"kind":"human","subject":"owner"},"provider":"registered"},
        "model":{"access":"managed","service":AgentProvider::default().connection_services().managed,
            "api_type":"supported","model":"test","thinking_effort":"medium"},
        "permission":{"action_mode":"guarded"}, "context":{},
        "environment":{"size":{"cpu_cores":1,"memory_gib":2},"workspace":{"type":"directory","name":"project"}}
    });
    let digest = format!("sha256:{}", content_digest(&profile).unwrap());
    let plan = map_profile(
        profile,
        &digest,
        AgentProvider::default(),
        "supported",
        ProfileCapacityBounds {
            min_cpu_millis: 250,
            max_cpu_millis: 8000,
            min_memory_mib: 512,
            max_memory_mib: 16384,
        },
    )
    .unwrap();
    ProviderBinding::new(
        "binding-one".into(),
        SubjectId::new("manager"),
        plan,
        "a".repeat(64),
        NOW.into(),
    )
    .unwrap()
}

fn rejected(row: &Document, value: ProviderBinding, expected: &str) {
    match binding_record(row, value) {
        Err(SandboxStoreError::Corrupt(reason)) => assert_eq!(reason, expected),
        other => panic!("unexpected index result: {other:?}"),
    }
}

#[test]
fn binding_document_preserves_typed_bson_and_refusal_priority() {
    let value = binding();
    let row = binding_document(&value, 1).unwrap();
    assert_eq!(row.get_str("_id").unwrap(), "binding-one");
    assert_eq!(row.get_i64("document_schema_version").unwrap(), 1);
    assert_eq!(row.get("revision"), Some(&Bson::Int64(1)));
    assert_eq!(row.get("generation"), Some(&Bson::Int64(1)));
    assert_eq!(row.get("pending"), Some(&Bson::Boolean(false)));
    assert_eq!(
        mongodb::bson::deserialize_from_document::<ProviderBinding>(
            row.get_document("record").unwrap().clone()
        )
        .unwrap(),
        value
    );
    assert_eq!(binding_record(&row, value.clone()).unwrap(), value);
    let mismatch = "binding index disagrees with its record";
    let range = "binding version exceeds the BSON integer range";
    assert_eq!(
        integer(9_223_372_036_854_775_807).unwrap(),
        9_223_372_036_854_775_807
    );
    assert!(
        matches!(integer(9_223_372_036_854_775_808), Err(SandboxStoreError::Corrupt(reason)) if reason == range)
    );
    let mut changed = row.clone();
    changed.insert("generation", Bson::Int32(1));
    rejected(&changed, value.clone(), mismatch);
    changed = row.clone();
    changed.insert("pending", true);
    rejected(&changed, value.clone(), mismatch);
    let mut overflow = value.clone();
    overflow.revision = 9_223_372_036_854_775_808;
    rejected(&row, overflow.clone(), range);
    changed = row.clone();
    changed.insert("_id", "other");
    rejected(&changed, overflow, mismatch);
    let mut overflow = value;
    overflow.generation = 9_223_372_036_854_775_808;
    rejected(&row, overflow.clone(), range);
    changed = row;
    changed.insert("revision", 2_i64);
    rejected(&changed, overflow, mismatch);
}

#[test]
fn binding_document_checks_retained_lifecycle() {
    const INVALID: &str = "invalid provider binding record";
    let baseline = binding();
    let refused = |value: &ProviderBinding| {
        assert!(
            matches!(binding_document(value, 1), Err(SandboxStoreError::Corrupt(reason)) if reason == INVALID)
        );
    };

    let mut value = baseline.clone();
    value.updated_at = "2026-09-21T23:59:59Z".into();
    refused(&value);

    let mut value = baseline.clone();
    value.previous = Some(PreviousBindingEnvironment {
        generation: 1,
        sandbox_id: value.sandbox_id.clone(),
        workspace_id: value.workspace_id.clone(),
        retire_sandbox: false,
    });
    refused(&value);
    value.generation = 2;
    assert_eq!(
        binding_document(&value, 1)
            .unwrap()
            .get_i64("generation")
            .unwrap(),
        2
    );
    value.state = BindingState::Ready;
    value.work = BindingWork::Idle;
    refused(&value);

    let mut value = baseline;
    value.state = BindingState::Ready;
    value.work = BindingWork::Idle;
    value.existing_agent = Some(ExistingBindingAgent {
        agent_id: AgentId("agt_fixture".into()),
        worktree_id: WorktreeId("wtr_fixture".into()),
    });
    refused(&value);
    value.level = 1;
    assert!(binding_document(&value, 1).is_ok());
    value.work = BindingWork::RetireCurrentConversations;
    refused(&value);
    value.state = BindingState::Retired;
    assert!(binding_document(&value, 1)
        .unwrap()
        .get_bool("pending")
        .unwrap());
}

#[test]
fn binding_conversation_document_preserves_exact_partition_identity() {
    let mut value = binding();
    value.state = BindingState::Ready;
    value.work = BindingWork::Idle;
    let conversation =
        BindingConversation::new(&value, "conversation_retained".into(), NOW.into()).unwrap();
    let row = conversation_document(&conversation, 1).unwrap();
    assert_eq!(row.get_str("binding_id").unwrap(), "binding-one");
    assert_eq!(
        row.get_str("conversation_id").unwrap(),
        "conversation_retained"
    );
    assert_eq!(row.get("generation"), Some(&Bson::Int64(1)));
    assert_eq!(row.get("revision"), Some(&Bson::Int64(1)));
    assert_eq!(
        conversation_record(&row, conversation.clone()).unwrap(),
        conversation
    );
    for (field, wrong) in [
        ("_id", Bson::String("unknown".into())),
        ("binding_id", Bson::String("other".into())),
        ("conversation_id", Bson::String("other".into())),
        ("generation", Bson::Int32(1)),
        ("revision", Bson::Int64(2)),
    ] {
        let mut changed = row.clone();
        changed.insert(field, wrong);
        assert!(
            matches!(
                conversation_record(&changed, conversation.clone()),
                Err(SandboxStoreError::Corrupt(reason)) if reason == "binding conversation index disagrees with its record"
            ),
            "{field}"
        );
    }
}

#[test]
fn binding_preparation_pins_authority_and_parent_fences() {
    use cma_gateway::binding_store::{preparation_matches_binding, preparation_parent_documents};
    use layer2_core::sandbox::binding::BindingPreparationIntent;
    use mongodb::bson::doc;

    let binding = binding();
    let intent = BindingPreparationIntent {
        version: 1,
        admission_id: "event".into(),
        target_id: "consumer".into(),
        request_hash: "a".repeat(64),
        binding_id: binding.binding_id.clone(),
        owner: binding.owner.clone(),
        manager: binding.manager.clone(),
        generation: binding.generation,
        binding_revision: binding.revision,
        binding_digest: "b".repeat(64),
        sandbox_digest: "c".repeat(64),
        workspace_digest: "d".repeat(64),
        admitted_at: 100,
        expires_at: 200,
    };
    assert!(preparation_matches_binding(&binding, &intent));
    for changed in [
        BindingPreparationIntent {
            owner: SubjectId::new("other-owner"),
            ..intent.clone()
        },
        BindingPreparationIntent {
            manager: SubjectId::new("other-manager"),
            ..intent.clone()
        },
        BindingPreparationIntent {
            generation: intent.generation + 1,
            ..intent.clone()
        },
        BindingPreparationIntent {
            binding_revision: intent.binding_revision + 1,
            ..intent.clone()
        },
    ] {
        assert!(!preparation_matches_binding(&binding, &changed));
    }

    let sandbox_schema = Bson::Document(doc! {"$in": [1_i64, 2_i64]});
    let (sandbox, update) = preparation_parent_documents("sandbox", 7, sandbox_schema).unwrap();
    assert_eq!(
        sandbox,
        doc! {
            "_id": "sandbox", "revision": 7_i64, "document_schema_version": {"$in": [1_i64, 2_i64]},
            "channel_reuse_cleanup_execution": {"$exists": false},
            "owned_workspace_cleanup_admission_v1": {"$exists": false},
        }
    );
    assert_eq!(update, doc! {"$inc": {"binding_preparation_fence": 1_i64}});
    let (workspace, workspace_update) =
        preparation_parent_documents("workspace", 9, Bson::Int64(1)).unwrap();
    assert_eq!(
        workspace,
        doc! {
            "_id": "workspace", "revision": 9_i64, "document_schema_version": 1_i64,
            "channel_reuse_cleanup_execution": {"$exists": false},
            "owned_workspace_cleanup_admission_v1": {"$exists": false},
        }
    );
    assert_eq!(workspace_update, update);
    assert!(matches!(
        preparation_parent_documents("workspace", i64::MAX as u64 + 1, Bson::Int64(1)),
        Err(SandboxStoreError::Corrupt(reason)) if reason == "binding version exceeds the BSON integer range"
    ));
}

#[test]
fn binding_conversation_write_pins_admission_and_revision_fence() {
    use cma_gateway::binding_documents::{
        conversation_requires_fresh_admission, conversation_save_documents, parent_fence_documents,
        ConversationSaveDocuments,
    };
    use layer2_core::sandbox::binding::BindingConversationState;
    use mongodb::bson::doc;

    assert_eq!(
        parent_fence_documents("binding-one", 7, 11).unwrap(),
        (
            doc! {"_id": "binding-one", "revision": 7_i64, "document_schema_version": 11_i64},
            doc! {"$inc": {"admission_fence": 1_i64}},
        )
    );
    assert_eq!(
        parent_fence_documents("binding-one", 9_223_372_036_854_775_808, 11),
        Err(SandboxStoreError::Corrupt(
            "binding version exceeds the BSON integer range".into(),
        )),
    );

    for (state, admitted) in [
        (BindingConversationState::Provisioning, true),
        (BindingConversationState::Ready, true),
        (BindingConversationState::Failed, false),
        (BindingConversationState::Retiring, false),
        (BindingConversationState::Retired, false),
    ] {
        assert_eq!(
            conversation_requires_fresh_admission(None, false, &state),
            admitted
        );
        assert!(!conversation_requires_fresh_admission(None, true, &state));
        assert!(!conversation_requires_fresh_admission(
            Some(7),
            false,
            &state
        ));
    }

    let mut parent = binding();
    parent.state = BindingState::Ready;
    parent.work = BindingWork::Idle;
    let next =
        BindingConversation::new(&parent, "conversation_retained".into(), NOW.into()).unwrap();
    let ConversationSaveDocuments::Insert(insert) =
        conversation_save_documents(&next, None, 1).unwrap()
    else {
        panic!("an unspecified revision selects insertion");
    };
    let key = "binding-one:00000000000000000001:conversation_retained";
    assert_eq!(insert.get_str("_id").unwrap(), key);
    assert_eq!(insert.get_i64("revision").unwrap(), 1);
    let ConversationSaveDocuments::Replace { filter, document } =
        conversation_save_documents(&next, Some(7), 17).unwrap()
    else {
        panic!("a supplied revision selects replacement");
    };
    assert_eq!(filter, doc! {"_id": key, "revision": 7_i64});
    let mut expected = insert;
    expected.insert("document_schema_version", 17_i64);
    assert_eq!(document, expected);
    assert!(matches!(
        conversation_save_documents(&next, Some(i64::MAX as u64 + 1), 1),
        Err(SandboxStoreError::Corrupt(reason)) if reason == "binding version exceeds the BSON integer range"
    ));

    let mut invalid = next;
    invalid.conversation_id.clear();
    assert!(matches!(
        conversation_save_documents(&invalid, Some(u64::MAX), 1),
        Err(SandboxStoreError::Corrupt(reason)) if reason == "invalid binding conversation record"
    ));
}

#[tokio::test]
async fn conversation_write_requires_the_association_index_before_io() {
    use cma_gateway::binding_store::{BindingFenceStore, ConversationWriteContext};
    use mongodb::{Client, ClientSession};

    struct UnusedContext;

    #[async_trait::async_trait]
    impl ConversationWriteContext for UnusedContext {
        fn decode_binding(&self, _: Document) -> Result<ProviderBinding, SandboxStoreError> {
            panic!("index refusal precedes binding decode");
        }

        fn decode_conversation(
            &self,
            _: Document,
        ) -> Result<BindingConversation, SandboxStoreError> {
            panic!("index refusal precedes conversation decode");
        }

        async fn require_fresh(&self, _: &mut ClientSession) -> Result<(), SandboxStoreError> {
            panic!("index refusal precedes fresh admission");
        }
    }

    let client = Client::with_uri_str("mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=100")
        .await
        .unwrap();
    let db = client.database("binding_fixture");
    let records = db.collection("bindings");
    let conversations = db.collection("conversations");
    let store = BindingFenceStore::new(&records, &conversations, false, 1);
    let mut parent = binding();
    parent.state = BindingState::Ready;
    parent.work = BindingWork::Idle;
    let next =
        BindingConversation::new(&parent, "conversation_retained".into(), NOW.into()).unwrap();
    let mut session = client.start_session().await.unwrap();

    assert_eq!(
        store
            .write_conversation(parent.revision, None, &next, &mut session, &UnusedContext)
            .await,
        Err(SandboxStoreError::Unavailable(
            "binding uniqueness is unverified; prepare schema and restart".into()
        ))
    );
}

#[test]
fn binding_documents_validate_provider_and_conversation_identity() {
    let mut provider = binding();
    provider.binding_id = "a".repeat(128);
    assert!(binding_document(&provider, 1).is_ok());
    for bad in ["a".repeat(129), "opaque/key".into(), "é".into()] {
        let mut changed = provider.clone();
        changed.binding_id = bad;
        assert!(matches!(
            binding_document(&changed, 1),
            Err(SandboxStoreError::Corrupt(reason)) if reason == "invalid provider binding record"
        ));
    }

    for bad in ["A".repeat(64), "a".repeat(63), "g".repeat(64)] {
        let mut changed = provider.clone();
        changed.key_sha256 = bad;
        assert!(matches!(
            binding_document(&changed, 1),
            Err(SandboxStoreError::Corrupt(reason)) if reason == "invalid provider binding record"
        ));
    }

    let mut foreign = provider.clone();
    foreign.owner = SubjectId::new("foreign");
    assert!(matches!(
        binding_document(&foreign, 1),
        Err(SandboxStoreError::Corrupt(reason)) if reason == "invalid provider binding record"
    ));

    provider.state = BindingState::Ready;
    provider.work = BindingWork::Idle;
    let baseline = BindingConversation::new(&provider, "abcdefgh".into(), NOW.into()).unwrap();
    assert_eq!(
        conversation_document(&baseline, 1)
            .unwrap()
            .get_str("conversation_id")
            .unwrap(),
        "abcdefgh"
    );
    let mut short = baseline.clone();
    short.conversation_id = "abcdefg".into();
    let mut zero_generation = baseline.clone();
    zero_generation.generation = 0;
    let mut zero_revision = baseline.clone();
    zero_revision.revision = 0;
    let mut no_agent = baseline.clone();
    no_agent.agent_id = AgentId(String::new());
    let mut earlier = baseline;
    earlier.updated_at = "2026-09-21T23:59:59Z".into();
    for changed in [short, zero_generation, zero_revision, no_agent, earlier] {
        assert!(matches!(
            conversation_document(&changed, 1),
            Err(SandboxStoreError::Corrupt(reason)) if reason == "invalid binding conversation record"
        ));
    }
}

#[tokio::test]
async fn binding_key_barriers_require_exact_evidence() {
    use cma_gateway::binding_store::{
        binding_driver_error, require_history_barrier, require_unique_index, BindingKeyReader,
    };
    use mongodb::{bson::Timestamp, error::Error, Client};

    let client = Client::with_uri_str("mongodb://127.0.0.1:1").await.unwrap();
    let collection = client.database("binding_fixture").collection("bindings");
    let reads = BindingKeyReader::new(&client, &collection, false);
    let refusal = SandboxStoreError::Unavailable(
        "binding uniqueness is unverified; prepare schema and restart".into(),
    );
    assert_eq!(reads.find_live("fixture-hash").await, Err(refusal.clone()));
    assert_eq!(reads.classify("fixture-hash").await, Err(refusal));
    assert_eq!(require_unique_index(true), Ok(()));

    use mongodb::bson::doc;
    let operation_time = Timestamp { time: 3, increment: 4 };
    let mut barrier_reply = mongo_peer::find_reply("bindings", None);
    barrier_reply.insert("operationTime", operation_time);
    let (peer_client, mut commands, peer) = mongo_peer::start([
        mongo_peer::find_reply("bindings", Some(doc! {"_id": "present"})),
        mongo_peer::find_reply("bindings", None),
        mongo_peer::find_reply("bindings", Some(doc! {"_id": "current"})),
        barrier_reply,
        mongo_peer::find_reply("bindings", Some(doc! {"_id": "history"})),
    ])
    .await;
    let records = peer_client.database("retry_fixture").collection("bindings");
    let reads = BindingKeyReader::new(&peer_client, &records, true);
    assert_eq!(reads.contains("exact-key").await, Ok(true));
    assert_eq!(reads.find_live("exact-key").await, Ok(None));
    assert_eq!(reads.classify("exact-key").await, Ok(true));
    let present = commands.recv().await.unwrap();
    let live = commands.recv().await.unwrap();
    let current = commands.recv().await.unwrap();
    assert_eq!(
        present.get_document("filter").unwrap(),
        &doc! {"$or": [{"record.key_sha256": "exact-key"}, {"key_history": "exact-key"}]}
    );
    assert_eq!(
        live.get_document("filter").unwrap(),
        &doc! {"record.key_sha256": "exact-key", "record.state.status": {"$ne": "retired"}}
    );
    assert_eq!(
        current.get_document("filter").unwrap(),
        &doc! {"record.key_sha256": "exact-key"}
    );
    assert_eq!(
        current.get_document("projection").unwrap(),
        &doc! {"_id": 1}
    );
    assert_eq!(current.get_i32("maxTimeMS").unwrap(), 750);
    let concern = current.get_document("readConcern").unwrap();
    assert_eq!(concern.get_str("level").unwrap(), "linearizable");
    assert!(!concern.contains_key("afterClusterTime"));
    assert!(commands.try_recv().is_err());

    assert_eq!(reads.classify("older-key").await, Ok(true));
    let barrier = commands.recv().await.unwrap();
    let historical = commands.recv().await.unwrap();
    assert_eq!(
        barrier.get_document("filter").unwrap(),
        &doc! {"record.key_sha256": "older-key"}
    );
    assert_eq!(
        historical.get_document("filter").unwrap(),
        &doc! {"key_history": "older-key"}
    );
    assert_eq!(historical.get_document("projection").unwrap(), &doc! {"_id": 1});
    assert_eq!(historical.get_i32("maxTimeMS").unwrap(), 750);
    assert_eq!(historical.get("lsid"), barrier.get("lsid"));
    let concern = historical.get_document("readConcern").unwrap();
    assert_eq!(concern.get_str("level").unwrap(), "majority");
    assert_eq!(concern.get_timestamp("afterClusterTime").unwrap(), operation_time);
    assert!(commands.try_recv().is_err());
    peer.abort();

    let mut session = client
        .start_session()
        .causal_consistency(true)
        .await
        .unwrap();
    assert_eq!(
        require_history_barrier(&session),
        Err(SandboxStoreError::Unavailable(
            "worker key read barrier is unavailable".into()
        ))
    );
    session.advance_operation_time(Timestamp {
        time: 1,
        increment: 2,
    });
    assert_eq!(require_history_barrier(&session), Ok(()));

    let error = Error::custom("fixture driver failure");
    let message = error.to_string();
    assert_eq!(
        binding_driver_error(error),
        SandboxStoreError::Unavailable(message)
    );
}

#[test]
fn reset_state_reader_preserves_legacy_defaults_and_exact_corruption() {
    use cma_gateway::binding_documents::read_reset_state;
    use layer2_core::sandbox::binding::{ConversationResetFormat, ConversationResetState};

    let mut binding = binding();
    let mut row = binding_document(&binding, 1).unwrap();
    assert_eq!(
        read_reset_state(&binding, &row),
        Ok(ConversationResetState::default())
    );
    for malformed in [
        Bson::Null,
        Bson::Document(mongodb::bson::doc! {"heads": "invalid", "receipts": {}}),
    ] {
        row.insert("conversation_resets_v1", malformed);
        assert_eq!(
            read_reset_state(&binding, &row),
            Err(SandboxStoreError::Corrupt(
                "invalid conversation reset state".into()
            ))
        );
    }
    row.insert(
        "conversation_resets_v1",
        mongodb::bson::doc! {"heads": {}, "receipts": {}},
    );
    let mismatch =
        SandboxStoreError::Corrupt("binding reset format disagrees with retained state".into());
    assert_eq!(read_reset_state(&binding, &row), Err(mismatch.clone()));
    binding.reset_format = Some(ConversationResetFormat::V1);
    assert_eq!(read_reset_state(&binding, &row), Err(mismatch.clone()));
    row.remove("conversation_resets_v1");
    assert_eq!(read_reset_state(&binding, &row), Err(mismatch));
}

#[tokio::test]
async fn binding_conversation_reads_refuse_invalid_limits_before_generation() {
    use cma_gateway::binding_store::{conversation_for_agent, conversation_page};
    use mongodb::Client;

    let client = Client::with_uri_str("mongodb://127.0.0.1:1").await.unwrap();
    let collection = client
        .database("binding_fixture")
        .collection("conversations");
    for limit in [0, 201] {
        assert!(matches!(
            conversation_page(&collection, "binding-fixture", u64::MAX, None, limit).await,
            Err(SandboxStoreError::InvalidTransaction(
                "binding page limit must be between 1 and 200"
            ))
        ));
    }
    for limit in [1, 200] {
        assert!(matches!(
            conversation_page(&collection, "binding-fixture", u64::MAX, None, limit).await,
            Err(SandboxStoreError::Corrupt(reason)) if reason == "binding version exceeds the BSON integer range"
        ));
    }
    assert!(matches!(
        conversation_for_agent(
            &collection,
            false,
            "binding-fixture",
            u64::MAX,
            &AgentId("agt_fixture".into()),
        ).await,
        Err(SandboxStoreError::Unavailable(reason)) if reason == "binding uniqueness is unverified; prepare schema and restart"
    ));
}

#[test]
fn binding_fence_requires_one_matched_parent() {
    use cma_gateway::binding_store::require_single_binding_match;

    assert_eq!(
        require_single_binding_match(0),
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(require_single_binding_match(1), Ok(()));
    assert_eq!(
        require_single_binding_match(2),
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        require_single_binding_match(u64::MAX),
        Err(SandboxStoreError::Conflict)
    );
}

#[test]
fn binding_keep_alive_requires_exact_parent_and_setting() {
    use cma_gateway::binding_store::{binding_keep_alive, BindingKeepAlive};

    assert_eq!(
        binding_keep_alive("sandbox", "sandbox", "owner", "owner", Some(true)),
        BindingKeepAlive::Keep
    );
    assert_eq!(
        binding_keep_alive("sandbox", "sandbox", "owner", "owner", Some(false)),
        BindingKeepAlive::Fence
    );
    assert_eq!(
        binding_keep_alive("sandbox", "sandbox", "owner", "owner", None),
        BindingKeepAlive::Fence
    );
    assert_eq!(
        binding_keep_alive("other", "sandbox", "owner", "owner", Some(true)),
        BindingKeepAlive::Conflict
    );
    assert_eq!(
        binding_keep_alive("sandbox", "sandbox", "other", "owner", Some(true)),
        BindingKeepAlive::Conflict
    );
}

#[test]
fn binding_command_fences_use_exact_authority_and_fresh_input() {
    use cma_gateway::binding_store::{binding_command_id, binding_reset_input};

    assert_eq!(binding_command_id("binding:é:fixture"), Some("é:fixture"));
    assert_eq!(binding_command_id("binding:"), Some(""));
    assert_eq!(binding_command_id("Binding:fixture"), None);
    assert_eq!(binding_command_id("not-binding:fixture"), None);
    assert_eq!(binding_command_id("binding"), None);
    assert_eq!(
        binding_reset_input(false, Some("retained"), Some(7)),
        Some(("retained", 7))
    );
    assert_eq!(binding_reset_input(true, Some("retained"), Some(7)), None);
    assert_eq!(binding_reset_input(false, None::<&str>, Some(7)), None);
    assert_eq!(
        binding_reset_input(false, Some("retained"), None::<i32>),
        None
    );
}

#[test]
fn binding_save_documents_pin_schema_fence_and_retained_key_order() {
    use cma_gateway::binding_documents::{binding_save_documents, BindingSaveDocuments};
    use mongodb::bson::doc;

    let row = binding();
    let BindingSaveDocuments::Insert(insert) = binding_save_documents(&row, None, None, 1).unwrap()
    else {
        panic!("new binding must use insert");
    };
    assert_eq!(insert.get_str("_id").unwrap(), "binding-one");
    assert_eq!(insert.get_i64("document_schema_version").unwrap(), 1);
    assert_eq!(
        insert.get_array("key_history").unwrap(),
        &[Bson::String("a".repeat(64))]
    );
    let mut envelope = binding_document(&row, 19).unwrap();
    envelope.remove("_id");
    let BindingSaveDocuments::Update { filter, update } =
        binding_save_documents(&row, Some(8), Some("old-key"), 19).unwrap()
    else {
        panic!("existing binding must use an update");
    };
    assert_eq!(
        filter,
        doc! {"_id": "binding-one", "revision": 8_i64, "document_schema_version": 19_i64}
    );
    assert_eq!(
        update,
        doc! {
            "$set": envelope,
            "$addToSet": {"key_history": {"$each": ["old-key", "a".repeat(64)]}},
        }
    );
    let BindingSaveDocuments::Update {
        filter: at_limit,
        update: same_key,
    } = binding_save_documents(&row, Some(i64::MAX as u64), Some(&row.key_sha256), 1).unwrap()
    else {
        panic!("the largest signed revision must use an update");
    };
    assert_eq!(at_limit.get_i64("revision").unwrap(), i64::MAX);
    assert_eq!(
        same_key.get_document("$addToSet").unwrap(),
        &doc! {"key_history": {"$each": ["a".repeat(64), "a".repeat(64)]}}
    );
    assert!(matches!(
        binding_save_documents(&row, Some(8), None, 1),
        Err(SandboxStoreError::Conflict)
    ));
    assert!(matches!(
        binding_save_documents(&row, Some(u64::MAX), None, 1),
        Err(SandboxStoreError::Corrupt(reason)) if reason == "binding version exceeds the BSON integer range"
    ));
}

#[test]
fn provider_tool_agent_identity_requires_matching_nonempty_fields() {
    use cma_gateway::binding_store::{read_tool_agent_identity, tool_agent_identity_projection};
    use mongodb::bson::doc;

    assert_eq!(
        tool_agent_identity_projection(),
        doc! {
            "document_schema_version": 1,
            "owner": 1, "sandbox_id": 1, "creation_key": 1,
            "record.owner": 1, "record.sandbox_id": 1, "record.creation_key": 1,
        }
    );
    let row = doc! {
        "_id": "agent", "owner": "owner", "sandbox_id": "sandbox", "creation_key": "create",
        "record": {"owner": "owner", "sandbox_id": "sandbox", "creation_key": "create"},
    };
    let identity = read_tool_agent_identity(&row, "agent").unwrap();
    assert_eq!(
        (
            identity.agent_id,
            identity.owner,
            identity.sandbox_id,
            identity.creation_key
        ),
        ("agent", "owner", "sandbox", "create")
    );
    assert!(read_tool_agent_identity(&row, "other").is_none());
    for field in ["owner", "sandbox_id", "creation_key"] {
        let mut mismatch = row.clone();
        mismatch
            .get_document_mut("record")
            .unwrap()
            .insert(field, "different");
        assert!(read_tool_agent_identity(&mismatch, "agent").is_none());

        let mut empty = row.clone();
        empty.insert(field, "");
        empty.get_document_mut("record").unwrap().insert(field, "");
        assert!(read_tool_agent_identity(&empty, "agent").is_none());

        let mut missing = row.clone();
        missing.get_document_mut("record").unwrap().remove(field);
        assert!(read_tool_agent_identity(&missing, "agent").is_none());
    }
}

#[test]
fn gateway_association_and_tool_filters_preserve_scope_and_borrowed_policy() {
    use cma_gateway::binding_store::{
        association_page_filter, tool_generation_agent_filter, tool_owner_agent_filter,
    };
    use mongodb::bson::doc;

    let owner = SubjectId::new("owner");
    let agent = AgentId("agt_fixture".into());
    assert_eq!(
        association_page_filter(&owner, &agent, None),
        doc! {"record.owner": "owner", "record.agent_id": "agt_fixture"}
    );
    assert_eq!(
        association_page_filter(&owner, &agent, Some("after")),
        doc! {"record.owner": "owner", "record.agent_id": "agt_fixture", "_id": {"$gt": "after"}}
    );
    assert_eq!(
        tool_owner_agent_filter("owner", "agt_fixture"),
        doc! {"record.owner": "owner", "record.agent_id": "agt_fixture", "record.borrowed": {"$ne": true}}
    );
    assert_eq!(
        tool_generation_agent_filter("binding-fixture", 7, "agt_fixture").unwrap(),
        doc! {"binding_id": "binding-fixture", "generation": 7_i64, "record.agent_id": "agt_fixture", "record.borrowed": {"$ne": true}}
    );
    assert!(matches!(
        tool_generation_agent_filter("binding-fixture", u64::MAX, "agt_fixture"),
        Err(SandboxStoreError::Corrupt(reason)) if reason == "binding version exceeds the BSON integer range"
    ));
}

#[test]
fn pending_binding_pages_preserve_probe_and_find_predicates() {
    use cma_gateway::binding_store::{PendingBindingPage, PendingBindingRecords};
    use mongodb::bson::doc;

    let pending_bindings = doc! {"$or": [
        {"pending": true},
        {"record.state.status": "failed", "record.work": "idle",
         "record.previous": null, "record.existing_agent": null,
         "record.profile.environment": {"$ne": null}},
    ]};
    let pending_conversations = doc! {"pending": true};
    for (family, expected) in [
        (PendingBindingRecords::Bindings, pending_bindings),
        (PendingBindingRecords::Conversations, pending_conversations),
    ] {
        let first = PendingBindingPage::new(family, None, 1).unwrap();
        assert_eq!(first.probe_filter(), &expected);
        let (query, options) = first.into_query();
        assert_eq!(query, expected);
        assert_eq!(options.sort, Some(doc! {"_id": 1}));
        assert_eq!(options.limit, Some(1));

        let continuation = PendingBindingPage::new(family, Some("retained-id"), 200).unwrap();
        assert_eq!(continuation.probe_filter(), &expected);
        let (query, options) = continuation.into_query();
        let mut after = expected;
        after.insert("_id", doc! {"$gt": "retained-id"});
        assert_eq!(query, after);
        assert_eq!(options.sort, Some(doc! {"_id": 1}));
        assert_eq!(options.limit, Some(200));

        for invalid in [0, 201] {
            assert!(matches!(
                PendingBindingPage::new(family, Some("retained-id"), invalid),
                Err(SandboxStoreError::InvalidTransaction(
                    "binding page limit must be between 1 and 200"
                ))
            ));
        }
    }
}

#[test]
fn binding_safety_observes_only_exact_index_names() {
    use cma_gateway::binding_store::BindingSafety;

    let mut safety = BindingSafety::default();
    let refusal = SandboxStoreError::Unavailable(
        "binding uniqueness is unverified; prepare schema and restart".into(),
    );
    for name in [
        None,
        Some("record.key_sha256"),
        Some("binding_generation_agent_v2"),
        Some("binding_id_1_generation_1 "),
    ] {
        safety.observe(name);
    }
    assert_eq!(safety.require_keys(), Err(refusal.clone()));
    assert_eq!(safety.require_associations(), Err(refusal.clone()));
    assert_eq!(safety.require_preparations(), Err(refusal.clone()));
    safety.observe(Some("record.key_sha256_1"));
    assert_eq!(safety.require_keys(), Ok(()));
    assert_eq!(safety.require_associations(), Err(refusal.clone()));
    assert_eq!(safety.require_preparations(), Err(refusal.clone()));
    safety.observe(Some("binding_generation_agent"));
    assert_eq!(safety.require_associations(), Ok(()));
    assert_eq!(safety.require_preparations(), Err(refusal.clone()));
    safety.observe(Some("binding_id_1_generation_1"));
    assert_eq!(safety.require_preparations(), Ok(()));
    assert!(safety.keys_verified() && safety.associations_verified());

    let mut preparations_only = BindingSafety::default();
    preparations_only.observe(Some("binding_id_1_generation_1"));
    preparations_only.observe(None);
    preparations_only.observe(Some("binding_generation_agent_v2"));
    assert_eq!(preparations_only.require_preparations(), Ok(()));
    assert_eq!(preparations_only.require_keys(), Err(refusal.clone()));
    assert_eq!(
        preparations_only.require_associations(),
        Err(refusal.clone())
    );
    assert!(!preparations_only.keys_verified());
    assert!(!preparations_only.associations_verified());

    let mut associations_only = BindingSafety::default();
    associations_only.observe(Some("binding_generation_agent"));
    associations_only.observe(Some("record.key_sha256_1 "));
    assert_eq!(associations_only.require_associations(), Ok(()));
    assert_eq!(
        associations_only.require_preparations(),
        Err(refusal.clone())
    );
    assert_eq!(associations_only.require_keys(), Err(refusal));
    assert!(!associations_only.keys_verified());
}

#[test]
fn binding_reader_requires_decode_then_index_then_retained_reset_state() {
    use cma_gateway::binding_store::{read_binding_document, read_binding_record};

    fn decode(row: &Document) -> Result<ProviderBinding, String> {
        let record = row.get("record").ok_or("fixture record is missing")?;
        mongodb::bson::deserialize_from_bson(record.clone()).map_err(|error| error.to_string())
    }

    let binding = binding();
    let row = binding_document(&binding, 1).unwrap();
    assert_eq!(read_binding_document(&row, decode).unwrap(), binding);

    let mut invalid = row.clone();
    invalid.insert("_id", "wrong");
    invalid.insert("conversation_resets_v1", true);
    assert!(matches!(
        read_binding_document(&invalid, decode),
        Err(SandboxStoreError::Corrupt(reason)) if reason == "binding index disagrees with its record"
    ));
    invalid.remove("record");
    assert!(matches!(
        read_binding_document(&invalid, decode),
        Err(SandboxStoreError::Corrupt(reason)) if reason == "fixture record is missing"
    ));

    let mut invalid_reset = row;
    invalid_reset.insert("conversation_resets_v1", true);
    assert_eq!(
        read_binding_record(&invalid_reset, decode).unwrap(),
        binding
    );
    assert!(matches!(
        read_binding_document(&invalid_reset, decode),
        Err(SandboxStoreError::Corrupt(reason)) if reason == "invalid conversation reset state"
    ));
}

#[test]
fn managed_tool_requires_conversation_only_with_a_retained_endpoint() {
    use cma_gateway::binding_store::managed_tool_conversation_required;

    assert!(managed_tool_conversation_required(b"binding:", true, false));
    assert!(managed_tool_conversation_required(
        b"binding:agent",
        false,
        true
    ));
    assert!(managed_tool_conversation_required(
        b"binding:agent",
        true,
        true
    ));
    assert!(!managed_tool_conversation_required(
        b"binding:agent",
        false,
        false
    ));
    for unrelated in [
        b"Binding:agent".as_slice(),
        b"binding",
        b"binding/agent",
        b"manual:binding:",
    ] {
        assert!(!managed_tool_conversation_required(unrelated, true, true));
    }
}

mod mongo_peer;

#[tokio::test]
async fn continuation_retry_lookup_keeps_missing_and_corrupt_associations_distinct() {
    use cma_gateway::binding_store::BindingFenceStore;
    use layer2_core::ids::AgentCommandId;
    use layer2_core::sandbox::{
        agent_io::{
            AgentActor, AgentCommand, AgentCommandEnvelope, AgentCommandSource, AgentSourceKind,
            AGENT_IO_SCHEMA_VERSION,
        },
        binding::{BindingConversationAuthority, BindingConversationState},
    };
    use mongodb::bson::doc;

    fn read_parent(document: Document) -> Result<ProviderBinding, SandboxStoreError> {
        let value = mongodb::bson::deserialize_from_document(
            document
                .get_document("record")
                .cloned()
                .map_err(|_| SandboxStoreError::Corrupt("missing parent fixture record".into()))?,
        )
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        binding_record(&document, value)
    }

    fn read_child(document: Document) -> Result<BindingConversation, SandboxStoreError> {
        let value = mongodb::bson::deserialize_from_document(
            document.get_document("record").cloned().map_err(|_| {
                SandboxStoreError::Corrupt("missing association fixture record".into())
            })?,
        )
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        conversation_record(&document, value)
    }

    let mut parent = binding();
    parent.state = BindingState::Ready;
    parent.work = BindingWork::Idle;
    let mut child =
        BindingConversation::new(&parent, "retry-conversation".into(), NOW.into()).unwrap();
    child.state = BindingConversationState::Ready;
    let proof = BindingConversationAuthority {
        binding: parent.clone(),
        conversation: child.clone(),
    };
    let command = AgentCommand::message("fixture");
    let envelope = AgentCommandEnvelope {
        continuation: None,
        schema_version: AGENT_IO_SCHEMA_VERSION,
        command_id: AgentCommandId::generate(),
        agent_id: child.agent_id.clone(),
        owner: parent.resource_owner(),
        actor: AgentActor::Api {
            subject: parent.owner.clone(),
            delegation_id: None,
        },
        source: AgentCommandSource {
            kind: AgentSourceKind::Api,
            reference: "fixture".into(),
        },
        correlation_id: "retry-fixture".into(),
        request_fingerprint: command.fingerprint().unwrap(),
        authorization: proof.command_authority(),
        command,
    };
    let parent_document = binding_document(&parent, 1).unwrap();
    let exact_child = conversation_document(&child, 1).unwrap();
    let mut corrupt_child = exact_child.clone();
    corrupt_child
        .get_document_mut("record")
        .unwrap()
        .insert("revision", "bad");
    let (client, mut commands, peer) = mongo_peer::start([
        mongo_peer::find_reply("bindings", None),
        mongo_peer::find_reply("bindings", Some(parent_document.clone())),
        mongo_peer::find_reply("conversations", None),
        mongo_peer::find_reply("bindings", Some(parent_document.clone())),
        mongo_peer::find_reply("conversations", Some(corrupt_child)),
        mongo_peer::find_reply("bindings", Some(parent_document.clone())),
        doc! {"ok": 0, "code": 2, "errmsg": "fixture association read failed"},
        mongo_peer::find_reply("bindings", Some(parent_document.clone())),
        mongo_peer::find_reply("conversations", Some(exact_child.clone())),
        mongo_peer::find_reply("bindings", Some(parent_document)),
        mongo_peer::find_reply("conversations", Some(exact_child)),
    ])
    .await;
    let database = client.database("retry_fixture");
    let records = database.collection("bindings");
    let conversations = database.collection("conversations");
    let store = BindingFenceStore::new(&records, &conversations, true, 1);
    let mut session = client.start_session().await.unwrap();

    for _ in 0..2 {
        assert!(store
            .continuation_retry_proof(&envelope, &mut session, read_parent, read_child)
            .await
            .unwrap_or_else(|_| panic!("missing observation must not fail"))
            .is_none());
    }
    assert!(matches!(
        store
            .continuation_retry_proof(&envelope, &mut session, read_parent, read_child)
            .await,
        Err(cma_gateway::binding_store::FenceError::Domain(
            SandboxStoreError::Corrupt(_)
        ))
    ));
    assert!(matches!(
        store.continuation_retry_proof(&envelope, &mut session, read_parent, read_child).await,
        Err(cma_gateway::binding_store::FenceError::Driver(error))
            if error.to_string().contains("fixture association read failed")
    ));
    let observed = store
        .continuation_retry_proof(&envelope, &mut session, read_parent, read_child)
        .await
        .unwrap_or_else(|_| panic!("exact retained records must be readable"))
        .unwrap();
    assert_eq!(observed.binding, parent);
    assert_eq!(observed.conversation, child);

    let mut foreign = envelope;
    foreign.authorization.grant_revision = Some(2);
    assert!(store
        .continuation_retry_proof(&foreign, &mut session, read_parent, read_child)
        .await
        .unwrap_or_else(|_| panic!("incompatible authorization must not fail the read"))
        .is_none());

    let parent_query = doc! {"_id": "binding-one"};
    let child_query = doc! {
        "binding_id": "binding-one", "generation": 1_i64, "record.agent_id": child.agent_id.as_str(),
    };
    for collection in [
        "bindings",
        "bindings",
        "conversations",
        "bindings",
        "conversations",
        "bindings",
        "conversations",
        "bindings",
        "conversations",
        "bindings",
        "conversations",
    ] {
        let command = commands.try_recv().expect("exact retained lookup");
        assert_eq!(command.get_str("find").unwrap(), collection);
        assert_eq!(
            command.get_document("filter").unwrap(),
            if collection == "bindings" {
                &parent_query
            } else {
                &child_query
            }
        );
        assert!(command.get_document("lsid").is_ok());
    }
    assert!(commands.try_recv().is_err());
    peer.abort();
    assert!(peer.await.unwrap_err().is_cancelled());
}

#[tokio::test]
async fn conversation_authority_checks_original_records_after_the_parent_fence() {
    use cma_gateway::binding_store::{
        read_binding_record, read_conversation_record, BindingFenceStore, FenceError,
    };
    use layer2_core::sandbox::binding::{BindingConversationAuthority, BindingConversationState};
    use mongodb::bson::doc;

    fn decode_record<T: serde::de::DeserializeOwned>(row: &Document) -> Result<T, String> {
        let record = row.get_document("record").map_err(|error| error.to_string())?;
        mongodb::bson::deserialize_from_document(record.clone()).map_err(|error| error.to_string())
    }

    let read_parent = |row| read_binding_record(&row, decode_record);
    let read_child = |row| read_conversation_record(&row, decode_record);
    let mut parent = binding();
    parent.state = BindingState::Ready;
    parent.work = BindingWork::Idle;
    let mut child = BindingConversation::new(&parent, "authority-child".into(), NOW.into()).unwrap();
    child.state = BindingConversationState::Ready;
    let mut changed_child = child.clone();
    changed_child.revision += 1;
    let parent_row = binding_document(&parent, 11).unwrap();
    let child_row = conversation_document(&child, 11).unwrap();
    let changed_row = conversation_document(&changed_child, 11).unwrap();
    let proof = BindingConversationAuthority {
        binding: parent,
        conversation: child,
    };

    let fence_missed = doc! {"ok": 1, "n": 0, "nModified": 0};
    let fence_matched = doc! {"ok": 1, "n": 1, "nModified": 1};
    let (client, mut commands, peer) = mongo_peer::start([
        fence_missed,
        fence_matched.clone(),
        mongo_peer::find_reply("bindings", Some(parent_row.clone())),
        mongo_peer::find_reply("conversations", None),
        fence_matched.clone(),
        mongo_peer::find_reply("bindings", Some(parent_row.clone())),
        mongo_peer::find_reply("conversations", Some(changed_row)),
        fence_matched,
        mongo_peer::find_reply("bindings", Some(parent_row)),
        mongo_peer::find_reply("conversations", Some(child_row)),
    ])
    .await;
    let database = client.database("retry_fixture");
    let records = database.collection("bindings");
    let conversations = database.collection("conversations");
    let unverified = BindingFenceStore::new(&records, &conversations, false, 11);
    let mut session = client.start_session().await.unwrap();

    assert!(unverified
        .conversation_authority(None, &mut session, read_parent, read_child)
        .await
        .is_ok());
    assert!(matches!(
        unverified
            .conversation_authority(Some(&proof), &mut session, read_parent, read_child)
            .await,
        Err(FenceError::Domain(SandboxStoreError::Unavailable(reason)))
            if reason == "binding uniqueness is unverified; prepare schema and restart"
    ));
    assert!(commands.try_recv().is_err());

    let store = BindingFenceStore::new(&records, &conversations, true, 11);
    let mut observed_session = None;
    for (reads, accepted) in [(false, false), (true, false), (true, false), (true, true)] {
        let result = store
            .conversation_authority(Some(&proof), &mut session, read_parent, read_child)
            .await;
        if accepted {
            assert!(result.is_ok());
        } else {
            assert!(matches!(result, Err(FenceError::Domain(SandboxStoreError::Conflict))));
        }

        let fence = commands.try_recv().expect("parent fence");
        assert_eq!(fence.get_str("update").unwrap(), "bindings");
        let [Bson::Document(update)] = fence.get_array("updates").unwrap().as_slice() else {
            panic!("expected one parent update");
        };
        assert_eq!(
            update.get_document("q").unwrap(),
            &doc! {"_id": "binding-one", "revision": 1_i64, "document_schema_version": 11_i64}
        );
        assert_eq!(
            update.get_document("u").unwrap(),
            &doc! {"$inc": {"admission_fence": 1_i64}}
        );
        let fence_session = fence.get_document("lsid").unwrap();
        assert_eq!(observed_session.get_or_insert_with(|| fence_session.clone()), fence_session);
        if reads {
            for (collection, filter) in [
                ("bindings", doc! {"_id": "binding-one"}),
                ("conversations", doc! {"_id": "binding-one:00000000000000000001:authority-child"}),
            ] {
                let read = commands.try_recv().expect("retained record read");
                assert_eq!(read.get_str("find").unwrap(), collection);
                assert_eq!(read.get_document("filter").unwrap(), &filter);
                assert_eq!(read.get_document("lsid").unwrap(), fence_session);
            }
        }
        assert!(commands.try_recv().is_err());
    }

    peer.abort();
    assert!(peer.await.unwrap_err().is_cancelled());
}

#[tokio::test]
async fn binding_startup_observes_only_confirmed_index_definitions() {
    use cma_gateway::binding_store::{inspect_binding_schema, BindingSchemaFinding};
    use mongodb::bson::doc;
    use std::collections::BTreeSet;

    let client = mongodb::Client::with_uri_str("mongodb://127.0.0.1:1").await.unwrap();
    let database = client.database("startup_schema_fixture");
    let collections = [
        "provider_bindings",
        "binding_conversations",
        "absent_collection",
        "unavailable_collection",
    ];
    let inspect = async |_: &mongodb::Database, collection: &str| match collection {
        "provider_bindings" => Ok(Some(vec![doc! {"name": "legacy-agent"}])),
        "binding_conversations" => Ok(Some(vec![doc! {"name": "old", "key": {"record.agent_id": 1_i32}}])),
        "absent_collection" => Ok(None),
        "unavailable_collection" => Err("metadata unavailable"),
        _ => panic!("unexpected collection"),
    };
    let definitions = |collection: &str| match collection {
        "provider_bindings" => vec![
            doc! {"name": "record.key_sha256_1", "unique": true},
            doc! {"name": "missing-query"},
        ],
        "binding_conversations" => vec![
            doc! {"name": "binding_generation_agent", "unique": true},
            doc! {"name": "binding_id_1_generation_1", "unique": true},
        ],
        _ => panic!("inspect before reading definitions"),
    };
    let missing = |_: &[Document], desired: &Document| match desired.get_str("name").unwrap() {
        "record.key_sha256_1" => Ok(Vec::new()),
        "binding_generation_agent" | "missing-query" => Ok(vec![desired.clone()]),
        "binding_id_1_generation_1" => Err("index key or option drift"),
        _ => panic!("unexpected definition"),
    };

    let assessment =
        inspect_binding_schema(&database, &collections, "legacy-agent", inspect, definitions, missing).await;
    assert!(assessment.capability.keys_verified());
    assert!(!assessment.capability.associations_verified());
    assert!(assessment.capability.require_preparations().is_err());
    assert_eq!(
        assessment.findings,
        BTreeSet::from([
            BindingSchemaFinding::MissingCollection,
            BindingSchemaFinding::MissingQueryIndex,
            BindingSchemaFinding::MissingUniqueIndex,
            BindingSchemaFinding::LegacyBindingIndex,
            BindingSchemaFinding::DefinitionMismatch,
            BindingSchemaFinding::Inspection("metadata unavailable"),
        ])
    );
}
