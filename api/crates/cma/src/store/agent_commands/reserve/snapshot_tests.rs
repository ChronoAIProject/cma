use super::{build_pipeline, MongoSandboxStore};
use crate::store::agent_commands::reserve::fences::read_reservation_parent;
use crate::store::sandbox_admission_mongo_integration_tests::sandbox;
use crate::store::sandbox_maintenance::mongo_integration_tests::ready_agent;
use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::request;
use crate::store::sandboxes::admitted_sandbox_document;
use layer2_core::profiles::{content_digest, EnvironmentVariable};
use layer2_core::sandbox::agent_io::validate_command_reservation;
use layer2_core::sandbox::store::{SandboxAdmission, SandboxAdmissionName};
use layer2_core::sandbox::SandboxStatus;
use mongodb::bson::Document;

fn remove_field(row: &mut Document, path: &str) {
    match path.split_once('.') {
        Some((field, rest)) => {
            if let Ok(child) = row.get_document_mut(field) {
                remove_field(child, rest);
            }
        }
        None => {
            row.remove(path);
        }
    }
}

#[tokio::test]
async fn batched_reservation_preserves_the_admitted_profile() {
    let mut parent = sandbox("sbx_profile", "launch-profile");
    let content = &mut parent.profile.content;
    content.environment_variables.push(EnvironmentVariable {
        name: "PROJECT_MODE".into(),
        value: "test".into(),
    });
    content.software_install_commands.push("true".into());
    parent.profile.digest = content_digest(content).unwrap();
    let name = SandboxAdmissionName::Exact(parent.name.clone());
    let now = parent.created_at.clone();
    let admission = SandboxAdmission::new(parent, name, 4, now.clone()).unwrap();
    let mut active = admission.sandbox;
    active.transition(SandboxStatus::Active, now, None).unwrap();
    let mut row = admitted_sandbox_document(
        &active,
        2,
        &admission.name,
        &admission.admission_fingerprint,
    )
    .unwrap();
    let agent = ready_agent(&active, "agt_profile");
    let command = request(&agent, &active, "profile-message");

    // Collection handles supply the names for the real batched pipeline.
    let client = mongodb::Client::with_uri_str("mongodb://localhost:1")
        .await
        .unwrap();
    let store = MongoSandboxStore::audit_handles(&client, "batched_reservation");
    let pipeline = build_pipeline(&store, &command, None, false, None);
    for stage in pipeline
        .iter()
        .take_while(|stage| !stage.contains_key("$replaceWith"))
    {
        if let Ok(fields) = stage.get_document("$set") {
            for (path, expression) in fields {
                assert_eq!(expression.as_str(), Some("$$REMOVE"));
                remove_field(&mut row, path);
            }
        }
    }

    let decoded = read_reservation_parent(&row, None).unwrap();
    assert_eq!(decoded.profile, active.profile);
    validate_command_reservation(&command, &agent, &decoded).unwrap();
}

#[tokio::test]
async fn paired_interrupt_checks_both_command_ids_and_message_budget_in_one_snapshot() {
    use layer2_core::sandbox::agent_io::AgentCommand;
    use mongodb::bson::doc;

    let parent = sandbox("sbx_pair", "paired-profile");
    let agent = ready_agent(&parent, "agt_pair");
    let mut control = request(&agent, &parent, "control");
    control.envelope.command = AgentCommand::Interrupt;
    let replacement = request(&agent, &parent, "replacement");
    let client = mongodb::Client::with_uri_str("mongodb://localhost:1")
        .await
        .unwrap();
    let store = MongoSandboxStore::audit_handles(&client, "paired_reservation");
    let id = control.envelope.command_id.as_str();
    let next = replacement.envelope.command_id.as_str();
    assert_ne!(id, next);
    for (pair, filter) in [
        (None, doc! {"_id": id}),
        (Some(&replacement), doc! {"_id": {"$in": [id, next]}}),
    ] {
        let pipeline = build_pipeline(&store, &control, None, false, pair);
        let lookup = |name: &str| {
            pipeline
                .iter()
                .filter_map(|step| step.get_document("$lookup").ok())
                .find(|stage| stage.get_str("as").ok() == Some(name))
        };
        let ids = lookup("command_id_exists").unwrap();
        assert_eq!(
            ids.get_array("pipeline").unwrap()[0]
                .as_document()
                .unwrap()
                .get_document("$match")
                .unwrap(),
            &filter
        );
        assert_eq!(lookup("budget_settings").is_some(), pair.is_some());
    }
}
