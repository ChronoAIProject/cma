use cma_core_store::guarded::{
    lifecycle_admission_filter, side_write_generation_filter, GuardedWriteError,
    RuntimeGenerationField,
};
use mongodb::bson::{doc, Document};
use mongodb::Client;

const AGENT: &str = "record.conversation.runtime_generation";
const SANDBOX: &str = "record.runtime.provision_generation";

fn final_statuses() -> Document {
    doc! {"status": {"$nin": ["retired", "deleted", "removed"]}}
}

#[test]
fn guarded_filters_use_the_stored_fields() {
    let filter =
        lifecycle_admission_filter("agent", Some(7), "ready", doc! {"revision": 3_i64}).unwrap();
    assert_eq!(filter.get_i64("op_lease.op_fence").unwrap(), 7);
    let conditions = filter.get_array("$and").unwrap();
    assert_eq!(conditions[0], doc! {"status": "ready"}.into());
    assert_eq!(conditions[1], final_statuses().into());
    assert_eq!(conditions[2], doc! {"revision": 3_i64}.into());
}

#[test]
fn a_metadata_write_compares_the_generation_of_its_owner() {
    let update = doc! {"$set": {"record.label": "new"}};
    for (field, own, other) in [
        (RuntimeGenerationField::AgentConversation, AGENT, SANDBOX),
        (RuntimeGenerationField::SandboxProvision, SANDBOX, AGENT),
    ] {
        let filter =
            side_write_generation_filter("id", field, 4, Document::new(), &update).unwrap();
        assert_eq!(filter.get_i64(own).unwrap(), 4);
        assert!(!filter.contains_key(other));
        assert_eq!(
            filter.get_array("$and").unwrap()[0],
            final_statuses().into()
        );
    }
}

#[test]
fn a_metadata_write_protects_both_generations() {
    let touching = [
        doc! {"$set": {AGENT: 1}},
        doc! {"$set": {SANDBOX: 1}},
        doc! {"$unset": {"record.runtime": ""}},
        doc! {"$set": {"record.conversation": {}}},
        doc! {"$set": {"record.runtime.provision_generation.value": 1}},
        doc! {"$rename": {"record.label": SANDBOX}},
        doc! {"$rename": {"record.label": AGENT}},
        doc! {"$inc": {"runtime_generation": 1}},
        doc! {"$set": {"status": "ready"}},
        doc! {"$set": {"op_lease": {}}},
    ];
    for field in [
        RuntimeGenerationField::AgentConversation,
        RuntimeGenerationField::SandboxProvision,
    ] {
        for update in &touching {
            assert!(matches!(
                side_write_generation_filter("id", field, 4, Document::new(), update),
                Err(GuardedWriteError::Invalid(message))
                    if message == "guarded mutation touches a protected lifecycle field"
            ));
        }
    }
}

#[tokio::test]
async fn the_update_macro_submits_the_guarded_transition() {
    let client = Client::with_uri_str("mongodb://127.0.0.1:1").await.unwrap();
    let agents = client.database("fixture").collection::<Document>("agents");
    let mut session = client.start_session().await.unwrap();
    // The protected fields are refused before any command, so no server is needed.
    let refused = cma_core_store::guarded_update!(
        &agents,
        &mut session,
        "agent",
        3,
        "ready",
        doc! {"$set": {"op_lease": {}}},
    )
    .await;
    assert!(matches!(
        refused,
        Err(GuardedWriteError::Invalid(message))
            if message == "guarded mutation touches a protected lifecycle field"
    ));
}
