use std::sync::Mutex;

use cma_access::guild_launch::{authorize_guild_launch, GuildLaunchResources};
use cma_types::{
    resource_access::{AccessError, ResourceCapability, ResourceOwner, ResourceTarget},
    AgentId, SandboxId, SubjectId,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Refusal {
    Hidden,
    Erasing,
    Unavailable,
}

impl From<AccessError> for Refusal {
    fn from(error: AccessError) -> Self {
        assert_eq!(error, AccessError::NotFound);
        Self::Hidden
    }
}

struct Resources {
    standing: Result<(), Refusal>,
    snapshot: Result<ResourceOwner, Refusal>,
    target: ResourceTarget,
    calls: Mutex<Vec<&'static str>>,
}

#[async_trait::async_trait]
impl GuildLaunchResources for Resources {
    type Snapshot = ResourceOwner;
    type Error = Refusal;

    async fn require_standing(&self, owner: &SubjectId) -> Result<(), Self::Error> {
        assert_eq!(owner.as_str(), "owner");
        self.calls.lock().unwrap().push("standing");
        self.standing
    }

    async fn read_snapshot(&self, target: &ResourceTarget) -> Result<Self::Snapshot, Self::Error> {
        assert_eq!(target, &self.target);
        self.calls.lock().unwrap().push("snapshot");
        self.snapshot.clone()
    }

    fn snapshot_owner(
        snapshot: &Self::Snapshot,
        _target: &ResourceTarget,
    ) -> Result<ResourceOwner, Self::Error> {
        Ok(snapshot.clone())
    }
}

#[tokio::test]
async fn guild_grant_checks_scope_and_standing_before_authorizing() {
    use ResourceCapability as Cap;

    let owner = SubjectId::new("owner");
    let personal = ResourceOwner::Person {
        subject: owner.clone(),
    };
    let agent = ResourceTarget::Agent {
        agent_id: AgentId("agent".into()),
    };
    let sandbox = ResourceTarget::Sandbox {
        sandbox_id: SandboxId("sandbox".into()),
    };
    for (target, capability, standing, snapshot, expected, calls) in [
        (
            &agent,
            Cap::ManageSandbox,
            Ok(()),
            Ok(personal.clone()),
            Some(Refusal::Hidden),
            &[][..],
        ),
        (
            &agent,
            Cap::Interact,
            Err(Refusal::Erasing),
            Ok(personal.clone()),
            Some(Refusal::Erasing),
            &["standing"][..],
        ),
        (
            &agent,
            Cap::Interact,
            Ok(()),
            Err(Refusal::Unavailable),
            Some(Refusal::Unavailable),
            &["standing", "snapshot"][..],
        ),
        (
            &agent,
            Cap::OperateAgent,
            Ok(()),
            Ok(ResourceOwner::Person {
                subject: SubjectId::new("other"),
            }),
            Some(Refusal::Hidden),
            &["standing", "snapshot"][..],
        ),
        (
            &sandbox,
            Cap::ManageSandbox,
            Ok(()),
            Ok(ResourceOwner::Organization {
                subject: owner.clone(),
            }),
            Some(Refusal::Hidden),
            &["standing", "snapshot"][..],
        ),
        (
            &sandbox,
            Cap::ManageSandbox,
            Ok(()),
            Ok(personal.clone()),
            None,
            &["standing", "snapshot"][..],
        ),
        (
            &agent,
            Cap::Interact,
            Ok(()),
            Ok(personal.clone()),
            None,
            &["standing", "snapshot"][..],
        ),
    ] {
        let resources = Resources {
            standing,
            snapshot,
            target: target.clone(),
            calls: Mutex::new(Vec::new()),
        };
        let result = authorize_guild_launch(&resources, &owner, target, capability).await;
        assert_eq!(resources.calls.into_inner().unwrap(), calls);
        if let Some(error) = expected {
            assert_eq!(result.err(), Some(error));
        } else {
            let granted = result.unwrap();
            assert_eq!(granted.snapshot, personal);
            assert_eq!(granted.caller.subject, owner);
            assert_eq!(granted.caller.authorization.iter().count(), 0);
            assert_eq!(
                granted.decision.capabilities().collect::<Vec<_>>(),
                [capability]
            );
            assert!(granted.decision.is_guild_launch());
        }
    }
}
