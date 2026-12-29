use cma_gateway::binding_documents::{
    binding_document, binding_record, conversation_document, conversation_record, integer,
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
