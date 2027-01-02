use cma_conversation_service::receipt_rules::*;
use cma_types::{SubjectId, resource_access::{CredentialSource, ResourceActor}};
use cma_conversation_types::sandbox::AgentOperationKind;

#[test]
fn receipt_window_preserves_deadline_priority_and_the_original_answer() {
    let answer = Ok::<u64, ()>(41);

    assert!(matches!(control_receipt_window(Some(0), 0, answer), ControlReceiptWindow::CredentialExpired));
    assert!(matches!(control_receipt_window(Some(12), 0, answer), ControlReceiptWindow::DeadlineElapsed));
    assert!(matches!(control_receipt_window(None, 13, Err::<u64, ()>(())), ControlReceiptWindow::DeadlineElapsed));
    assert!(matches!(control_receipt_window(Some(12), 13, answer), ControlReceiptWindow::InTime(41)));
}

#[test]
fn targeted_receipt_requires_interrupt() {
    assert!(control_receipt_command(AgentOperationKind::Interrupt));
    assert!(!control_receipt_command(AgentOperationKind::Steer));
}

#[test]
fn independent_receipts_check_the_resource_first() {
    let actor = ResourceActor::Human { subject: SubjectId::new("a") };
    assert_eq!(
        control_receipt_credential(false, &actor, &CredentialSource::<u64>::Independent { expires_at: Some(9) }),
        ControlReceiptCredential::Refused,
    );
    assert_eq!(
        control_receipt_credential(true, &actor, &CredentialSource::<u64>::Independent { expires_at: Some(9) }),
        ControlReceiptCredential::ResourceFirst,
    );
    assert_eq!(
        control_receipt_credential(true, &actor, &CredentialSource::<u64>::Retained),
        ControlReceiptCredential::AuthorityFirst,
    );
    assert_eq!(
        control_receipt_credential(true, &actor, &CredentialSource::<u64>::Delegated { grant_digest: [0; 32] }),
        ControlReceiptCredential::AuthorityFirst,
    );
    for credential in [
        CredentialSource::<u64>::Binding,
        CredentialSource::IdentityProxy { grant_digest: [0; 32] },
        CredentialSource::RequestBoundRead { expires_at: 9 },
    ] {
        assert_eq!(control_receipt_credential(true, &actor, &credential), ControlReceiptCredential::Refused);
    }
}

#[test]
fn receipt_key_requires_its_original_digest_in_the_same_scope() {
    assert!(control_receipt_key(
        ControlReceiptKey { scope: "scope", digest: "requested" },
        ControlReceiptKey { scope: "scope", digest: "requested" },
    ));
    assert!(!control_receipt_key(
        ControlReceiptKey { scope: "scope", digest: "different" },
        ControlReceiptKey { scope: "scope", digest: "requested" },
    ));
}

#[test]
fn retained_actor_cannot_borrow_the_receipt_of_another_incarnation() {
    use cma_types::{SubjectId, resource_access::{ResourceActor, ResourceOwner}};
    let owner = ResourceOwner::Person { subject: SubjectId::new("owner") };
    let actor = ResourceActor::Human { subject: SubjectId::new("owner") };
    let scope = |created| ControlReceiptIdentity { owner: &owner, actor: &actor, agent: "agent", created };

    assert!(control_receipt_identity(scope("first"), scope("first")));
    assert!(!control_receipt_identity(scope("first"), scope("later")));
    let api = ResourceActor::Api {
        subject: SubjectId::new("owner"),
        delegation_id: Some("first".to_owned()),
    };
    let another_grant = ResourceActor::Api {
        subject: SubjectId::new("owner"),
        delegation_id: Some("second".to_owned()),
    };
    assert!(!control_receipt_identity(
        scope("first"),
        ControlReceiptIdentity { actor: &api, ..scope("first") },
    ));
    assert!(!control_receipt_identity(
        ControlReceiptIdentity { actor: &api, ..scope("first") },
        ControlReceiptIdentity { actor: &another_grant, ..scope("first") },
    ));
}

#[test]
fn retained_authority_requires_the_original_replay_principal() {
    use cma_conversation_types::sandbox::agent_io::AgentAuthorizationRevision;
    let authority = |replay_principal| AgentAuthorizationRevision {
        authority_id: "power".to_owned(), policy_revision: 5, grant_revision: None, replay_principal,
    };
    let original = authority(None);

    assert!(control_receipt_authority(&original, &original));
    assert!(!control_receipt_authority(&original, &authority(Some("changed".to_owned()))));
}
