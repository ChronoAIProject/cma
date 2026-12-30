use cma_access::{
    binding::{same_lineage, valid_binding_context, BindingLineage},
    CallerContext,
};
use cma_types::{
    resource_access::{CredentialContext, CredentialSource, ResourceActor, ResourceOwner},
    AgentId, Authorization, Caller, Capability, SandboxId, SubjectId, WorkspaceId, WorktreeId,
};

fn binding_context() -> CallerContext {
    let subject = SubjectId::new("owner");
    CallerContext {
        credential_source: CredentialSource::Binding,
        caller: Caller::new(
            subject.clone(),
            Authorization::new([Capability::UseBindingConversations]),
        ),
        credential: CredentialContext {
            issuer: "binding:local".into(),
            credential_id: "id".into(),
            subject: subject.clone(),
        },
        actor: ResourceActor::Api {
            subject,
            delegation_id: None,
        },
        memberships: vec![],
    }
}

#[test]
fn binding_credential_requires_exact_source_issuer_capability_and_actor() {
    let baseline = binding_context();
    assert!(valid_binding_context(&baseline));
    let mut context = baseline.clone();
    context.credential_source = CredentialSource::Retained;
    assert!(!valid_binding_context(&context));
    let mut context = baseline.clone();
    context.credential.issuer = "binding:other".into();
    assert!(!valid_binding_context(&context));
    let mut context = baseline.clone();
    context.caller.authorization = Authorization::new([
        Capability::UseBindingConversations,
        Capability::UseOwnSandboxes,
    ]);
    assert!(!valid_binding_context(&context));
    let mut context = baseline;
    context.actor = ResourceActor::Api {
        subject: SubjectId::new("other"),
        delegation_id: None,
    };
    assert!(!valid_binding_context(&context));
    context.actor = ResourceActor::Api {
        subject: SubjectId::new("owner"),
        delegation_id: Some("grant".into()),
    };
    assert!(!valid_binding_context(&context));
}

#[test]
fn binding_lineage_checks_every_parent_and_both_owner_identities() {
    let person = ResourceOwner::Person {
        subject: SubjectId::new("owner"),
    };
    let org = ResourceOwner::Organization {
        subject: SubjectId::new("owner"),
    };
    let sandbox = SandboxId("sandbox".into());
    let workspace = WorkspaceId("workspace".into());
    let worktree = WorktreeId("worktree".into());
    let agent = AgentId("agent".into());
    let agent_owner = SubjectId::new("owner");
    let lineage = || BindingLineage {
        owner: &person,
        sandbox: &sandbox,
        workspace: &workspace,
        worktree: &worktree,
        agent: &agent,
        agent_owner: &agent_owner,
    };
    assert!(same_lineage(lineage(), lineage()));
    assert!(!same_lineage(
        lineage(),
        BindingLineage {
            owner: &org,
            ..lineage()
        }
    ));
    assert!(!same_lineage(
        lineage(),
        BindingLineage {
            sandbox: &SandboxId("other".into()),
            ..lineage()
        }
    ));
    assert!(!same_lineage(
        lineage(),
        BindingLineage {
            workspace: &WorkspaceId("other".into()),
            ..lineage()
        }
    ));
    assert!(!same_lineage(
        lineage(),
        BindingLineage {
            worktree: &WorktreeId("other".into()),
            ..lineage()
        }
    ));
    assert!(!same_lineage(
        lineage(),
        BindingLineage {
            agent: &AgentId("other".into()),
            ..lineage()
        }
    ));
    assert!(!same_lineage(
        lineage(),
        BindingLineage {
            agent_owner: &SubjectId::new("other"),
            ..lineage()
        }
    ));
}

use std::sync::{Arc, Mutex};

use cma_access::binding::{
    authorize_binding, AuthenticatedBinding, BindingAccessAuthority, BindingAccessSession,
    BindingResources,
};
use cma_types::resource_access::{AccessError, ResourceCapability, ResourceTarget};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Refusal {
    Access(AccessError),
    Unavailable,
    Invalidated,
    LineageRead,
    OwnerErasing,
}

impl From<AccessError> for Refusal {
    fn from(value: AccessError) -> Self {
        Self::Access(value)
    }
}

struct Ports {
    calls: Arc<Mutex<Vec<&'static str>>>,
    foreign_caller: bool,
    foreign_grants: bool,
    stale: bool,
    owner_erasing: bool,
    lineage: Result<bool, Refusal>,
}

struct Session {
    caller: Caller,
    calls: Arc<Mutex<Vec<&'static str>>>,
}

#[async_trait::async_trait]
impl BindingAccessSession for Session {
    type Proof = (&'static str, u64);
    type Error = Refusal;

    fn caller(&self) -> Caller {
        self.calls.lock().unwrap().push("caller");
        self.caller.clone()
    }

    async fn resolve(&self, target: &AgentId) -> Result<Self::Proof, Self::Error> {
        self.calls.lock().unwrap().push("resolve");
        assert_eq!(target.as_str(), "agt_example");
        Ok(("binding", 18))
    }
}

#[async_trait::async_trait]
impl BindingAccessAuthority for Ports {
    type Proof = (&'static str, u64);
    type Error = Refusal;

    async fn authenticate(
        &self,
        credential: &str,
    ) -> Result<Option<AuthenticatedBinding<Self::Proof, Self::Error>>, Self::Error> {
        self.calls.lock().unwrap().push("authenticate");
        assert_eq!(credential, "id");
        let subject = if self.foreign_caller {
            "other"
        } else {
            "owner"
        };
        Ok(Some(Box::new(Session {
            caller: Caller::new(
                SubjectId::new(subject),
                Authorization::new([if self.foreign_grants {
                    Capability::UseOwnSandboxes
                } else {
                    Capability::UseBindingConversations
                }]),
            ),
            calls: self.calls.clone(),
        })))
    }

    async fn validate(&self, proof: &Self::Proof) -> Result<(), Self::Error> {
        self.calls.lock().unwrap().push("validate");
        assert_eq!(*proof, ("binding", 18));
        if self.stale {
            return Err(Refusal::Invalidated);
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl BindingResources for Ports {
    type Proof = (&'static str, u64);
    type Error = Refusal;
    type Snapshot = Result<bool, Refusal>;

    async fn read_binding_snapshot(
        &self,
        target: &ResourceTarget,
    ) -> Result<Self::Snapshot, Self::Error> {
        self.calls.lock().unwrap().push("snapshot");
        assert_eq!(
            *target,
            ResourceTarget::Agent {
                agent_id: AgentId("agt_example".into())
            }
        );
        Ok(self.lineage.clone())
    }

    fn matches_binding(
        snapshot: &Self::Snapshot,
        _: &ResourceTarget,
        _: &Self::Proof,
    ) -> Result<bool, Self::Error> {
        snapshot.clone()
    }

    fn binding_identity(proof: &Self::Proof) -> (&str, u64) {
        *proof
    }

    async fn require_binding_owner(
        &self,
        _: &Self::Snapshot,
        _: &ResourceTarget,
    ) -> Result<(), Self::Error> {
        self.calls.lock().unwrap().push("owner");
        if self.owner_erasing {
            return Err(Refusal::OwnerErasing);
        }
        Ok(())
    }
}

#[tokio::test]
async fn binding_hides_invalid_custody_or_target_before_port_unavailability() {
    let context = binding_context();
    let mut foreign = context.clone();
    foreign.credential_source = CredentialSource::Retained;
    let agent = ResourceTarget::Agent {
        agent_id: AgentId("agt_example".into()),
    };
    let parent = ResourceTarget::Sandbox {
        sandbox_id: SandboxId("sandbox".into()),
    };
    let ports = Ports {
        calls: Arc::default(),
        foreign_caller: false,
        foreign_grants: false,
        stale: false,
        owner_erasing: false,
        lineage: Ok(true),
    };
    for (context, target, expected) in [
        (&foreign, &agent, Refusal::Access(AccessError::NotFound)),
        (&context, &parent, Refusal::Access(AccessError::NotFound)),
        (&context, &agent, Refusal::Unavailable),
    ] {
        let result = authorize_binding(
            &ports,
            None::<&dyn BindingAccessAuthority<Proof = (&'static str, u64), Error = Refusal>>,
            Refusal::Unavailable,
            context,
            target,
            ResourceCapability::Interact,
        )
        .await;
        assert_eq!(result.err(), Some(expected));
    }
    assert!(ports.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn binding_refuses_a_foreign_caller_before_resolution_and_checks_lineage_before_validation() {
    let context = binding_context();
    let target = ResourceTarget::Agent {
        agent_id: AgentId("agt_example".into()),
    };
    for (foreign_caller, lineage, stale, owner_erasing, capability, expected, calls) in [
        (
            true,
            Ok(false),
            true,
            false,
            ResourceCapability::Interact,
            Some(Refusal::Access(AccessError::NotFound)),
            vec!["authenticate", "caller"],
        ),
        (
            false,
            Ok(false),
            true,
            false,
            ResourceCapability::Interact,
            Some(Refusal::Access(AccessError::NotFound)),
            vec!["authenticate", "caller", "resolve", "snapshot"],
        ),
        (
            false,
            Err(Refusal::LineageRead),
            true,
            false,
            ResourceCapability::Interact,
            Some(Refusal::LineageRead),
            vec!["authenticate", "caller", "resolve", "snapshot"],
        ),
        (
            false,
            Ok(true),
            true,
            false,
            ResourceCapability::ManageSharing,
            Some(Refusal::Invalidated),
            vec!["authenticate", "caller", "resolve", "snapshot", "validate"],
        ),
        (
            false,
            Ok(true),
            false,
            false,
            ResourceCapability::ManageSharing,
            Some(Refusal::Access(AccessError::Forbidden)),
            vec!["authenticate", "caller", "resolve", "snapshot", "validate"],
        ),
        (
            false,
            Ok(true),
            false,
            true,
            ResourceCapability::Interact,
            Some(Refusal::OwnerErasing),
            vec![
                "authenticate",
                "caller",
                "resolve",
                "snapshot",
                "validate",
                "owner",
            ],
        ),
        (
            false,
            Ok(true),
            false,
            false,
            ResourceCapability::Interact,
            None,
            vec![
                "authenticate",
                "caller",
                "resolve",
                "snapshot",
                "validate",
                "owner",
            ],
        ),
    ] {
        let ports = Ports {
            calls: Arc::default(),
            foreign_caller,
            foreign_grants: false,
            lineage,
            stale,
            owner_erasing,
        };
        let result = authorize_binding(
            &ports,
            Some(&ports),
            Refusal::Unavailable,
            &context,
            &target,
            capability,
        )
        .await;
        assert_eq!(*ports.calls.lock().unwrap(), calls);
        if let Some(expected) = expected {
            assert_eq!(result.err(), Some(expected));
        } else {
            let granted = result.unwrap();
            assert_eq!(granted.snapshot, Ok(true));
            assert_eq!(granted.proof, ("binding", 18));
            assert_eq!(
                granted.decision.require(ResourceCapability::Interact),
                Ok(())
            );
            assert_eq!(
                granted.decision.require(ResourceCapability::ManageSandbox),
                Err(AccessError::Forbidden)
            );
        }
    }
}

#[tokio::test]
async fn binding_refuses_a_session_with_different_grants() {
    let context = binding_context();
    let target = ResourceTarget::Agent {
        agent_id: AgentId("agt_example".into()),
    };
    let ports = Ports {
        calls: Arc::default(),
        foreign_caller: false,
        foreign_grants: true,
        stale: false,
        owner_erasing: false,
        lineage: Ok(true),
    };
    let result = authorize_binding(
        &ports,
        Some(&ports),
        Refusal::Unavailable,
        &context,
        &target,
        ResourceCapability::Interact,
    )
    .await;
    assert_eq!(result.err(), Some(Refusal::Access(AccessError::NotFound)));
    assert_eq!(*ports.calls.lock().unwrap(), ["authenticate", "caller"]);
}
