use cma_core_store::command_authorization_audit::{decode_page, document, page, read};
use layer2_core::ids::AgentCommandId;
use layer2_core::resource_access::{
    ResourceActor, ResourceAuthorityObservation, ResourceAuthorizationAudit,
    ResourceAuthorizationBasis, ResourceCapability, ResourceOwner, ResourceTarget,
};
use layer2_core::sandbox::agent_io::{
    AgentAuthorizationRevision, AgentCommandSource, AgentSourceKind, CommandAuthorizationAudit,
    CommandAuthorizationEffect, CommandLedgerError,
};
use layer2_core::sandbox::{store::PageRequest, AgentOperationKind};
use layer2_core::{AgentId, SandboxId, SubjectId};
use mongodb::bson::{Bson, Document};
use mongodb::Client;

const VERSION: i64 = 1;

fn audit() -> CommandAuthorizationAudit {
    let agent = AgentId("agt_audit_fixture".into());
    let at = "2026-10-05T00:00:00Z";
    let owner = ResourceOwner::Person {
        subject: SubjectId("fixture-owner".into()),
    };
    let actor = ResourceActor::Human {
        subject: SubjectId("fixture-owner".into()),
    };
    CommandAuthorizationAudit {
        schema_version: 1,
        id: "f52982c13aad5b15ed3214a30a8fb79068e4fd7a82eb401c711ab6dd8f7e0f11".into(),
        command_id: AgentCommandId("cmd_audit_fixture".into()),
        agent_id: agent.clone(),
        actor: actor.clone(),
        owner: owner.clone(),
        source: AgentCommandSource {
            kind: AgentSourceKind::Api,
            reference: "fixture".into(),
        },
        command_kind: AgentOperationKind::SendMessage,
        credential_authority: AgentAuthorizationRevision {
            authority_id: "fixture".into(),
            policy_revision: 0,
            grant_revision: None,
            replay_principal: None,
        },
        command_revision: 1,
        recorded_at: at.into(),
        effect: CommandAuthorizationEffect::Admission,
        resources: vec![ResourceAuthorizationAudit {
            target: ResourceTarget::Agent { agent_id: agent },
            sandbox_id: SandboxId("sbx_audit_fixture".into()),
            sandbox_created_at: at.into(),
            owner,
            actor,
            policy_revision: 0,
            capability: ResourceCapability::Interact,
            captured_at: at.into(),
            observations: vec![ResourceAuthorityObservation {
                capabilities: vec![ResourceCapability::Interact],
                basis: ResourceAuthorizationBasis::PersonalOwner,
            }],
        }],
    }
}

#[test]
fn audit_row_round_trips_and_refuses_mismatched_envelope() {
    let audit = audit();
    let row = document(&audit, VERSION).unwrap();
    assert_eq!(
        row.keys().map(String::as_str).collect::<Vec<_>>(),
        ["_id", "document_schema_version", "command_id", "record"]
    );
    assert_eq!(row.get("_id"), Some(&Bson::String(audit.id.clone())));
    assert_eq!(
        row.get("command_id"),
        Some(&Bson::String("cmd_audit_fixture".into()))
    );
    assert_eq!(row.get("document_schema_version"), Some(&Bson::Int64(1)));
    assert_eq!(read(&row, VERSION).unwrap(), audit);

    for (key, replacement) in [
        ("_id", Bson::String("foreign".into())),
        ("command_id", Bson::String("cmd_other".into())),
        ("document_schema_version", Bson::Int32(1)),
        ("document_schema_version", Bson::Int64(2)),
    ] {
        let mut damaged = row.clone();
        damaged.insert(key, replacement);
        assert!(matches!(
            read(&damaged, VERSION),
            Err(CommandLedgerError::Corrupt)
        ));
    }
}

#[tokio::test]
async fn invalid_audit_page_is_refused_before_the_database() {
    let client = Client::with_uri_str("mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=10")
        .await
        .unwrap();
    let collection = client.database("fixture").collection::<Document>("audits");
    for limit in [0, 201] {
        let request = PageRequest {
            limit,
            cursor: Some(String::new()),
        };
        let result = page(
            &collection,
            &AgentCommandId("cmd_audit_fixture".into()),
            &request,
            VERSION,
        )
        .await;
        assert!(matches!(result, Err(CommandLedgerError::Invalid)));
    }
}

#[test]
fn audit_page_checks_command_identity_before_truncation_and_keeps_the_retained_cursor() {
    let audit = audit();
    let row = document(&audit, VERSION).unwrap();
    let overflow = decode_page(&[row.clone(), row.clone()], &audit.command_id, 1, VERSION).unwrap();
    assert_eq!(overflow.items, [audit.clone()]);
    assert_eq!(overflow.next, Some(audit.id));
    assert_eq!(
        decode_page(std::slice::from_ref(&row), &audit.command_id, 1, VERSION)
            .unwrap()
            .next,
        None
    );
    assert!(matches!(
        decode_page(&[row], &AgentCommandId("cmd_foreign".into()), 1, VERSION),
        Err(CommandLedgerError::Corrupt)
    ));
}
