use cma_types::AgentId;

use super::AgentAuthorizationRevision;
use crate::sandbox::AgentOperationKind;

#[test]
fn credential_and_grant_revision_rotation_preserve_the_same_idempotency_scope() {
    let mut authority = AgentAuthorizationRevision {
        replay_principal: None,
        authority_id: "bridge-grant-one".into(),
        policy_revision: 1,
        grant_revision: Some(3),
    };
    let agent = AgentId("agt_existing".into());
    let scope = authority.idempotency_scope(&agent, AgentOperationKind::SendMessage);
    authority.policy_revision += 1;
    authority.grant_revision = Some(4);
    assert_eq!(
        scope,
        authority.idempotency_scope(&agent, AgentOperationKind::SendMessage)
    );
    assert_ne!(
        scope,
        authority.idempotency_scope(&agent, AgentOperationKind::Steer)
    );
    assert_ne!(
        scope,
        authority.idempotency_scope(
            &AgentId("agt_another".into()),
            AgentOperationKind::SendMessage
        )
    );
    authority.authority_id = "bridge-grant-two".into();
    assert_ne!(
        scope,
        authority.idempotency_scope(&agent, AgentOperationKind::SendMessage)
    );
}
