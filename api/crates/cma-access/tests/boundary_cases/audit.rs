use cma_access::{
    audit::{authorization_audit, AuditResource},
    AccessDecision,
};
use cma_types::{
    resource_access::{
        AccessError, ResourceActor, ResourceCapability, ResourceOwner, ResourceTarget,
    },
    AgentId, Authorization, Caller, Capability, SandboxId, SubjectId,
};

#[test]
fn authorization_audit_fields_and_refusals() {
    let subject = SubjectId::new("owner");
    let owner = ResourceOwner::Person {
        subject: subject.clone(),
    };
    let caller = Caller::new(
        subject.clone(),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    let actor = ResourceActor::Human {
        subject: subject.clone(),
    };
    let target = ResourceTarget::Agent {
        agent_id: AgentId("agent".into()),
    };
    let denied = AccessDecision::personal(&caller, &SubjectId::new("other"));
    let denied_scope =
        || -> Result<AuditResource<'_>, AccessError> { panic!("denied scope is never read") };
    assert_eq!(
        authorization_audit(
            &denied,
            &actor,
            &target,
            ResourceCapability::ManageSharing,
            denied_scope
        )
        .unwrap_err(),
        AccessError::NotFound,
    );
    let allowed = AccessDecision::personal(&caller, &subject);
    assert_eq!(
        authorization_audit(
            &allowed,
            &actor,
            &target,
            ResourceCapability::ViewFiles,
            || Err(AccessError::RevalidationRequired),
        )
        .unwrap_err(),
        AccessError::RevalidationRequired,
    );
    let audit = authorization_audit::<AccessError>(
        &allowed,
        &actor,
        &target,
        ResourceCapability::ViewFiles,
        || {
            Ok(AuditResource {
                sandbox_id: SandboxId("sandbox".into()),
                sandbox_created_at: "2026-01-01T00:00:00Z",
                owner,
                policy_revision: 7,
            })
        },
    )
    .unwrap();
    audit.validate().unwrap();
    assert!(cma_types::seconds_from_rfc3339(&audit.captured_at).is_some());
    let mut wire = serde_json::to_value(&audit).unwrap();
    wire.as_object_mut().unwrap().remove("captured_at");
    assert_eq!(
        wire,
        serde_json::json!({
            "target": {"kind": "agent", "agent_id": "agent"},
            "sandbox_id": "sandbox",
            "sandbox_created_at": "2026-01-01T00:00:00Z",
            "owner": {"kind":"person", "subject":"owner"},
            "actor": {"kind":"human", "subject":"owner"},
            "policy_revision": 7,
            "capability": "view_files",
            "observations": [{
                "capabilities": ["view_details", "view_history", "view_artifacts", "view_files",
                    "interact", "resolve_approval", "operate_agent", "manage_sandbox", "manage_bridge", "manage_sharing"],
                "basis": {"kind":"personal_owner"}
            }]
        })
    );
}
