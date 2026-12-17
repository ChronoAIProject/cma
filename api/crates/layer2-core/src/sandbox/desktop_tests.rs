use super::*;
use crate::{Authorization, Caller, Capability};

struct Resources;
#[async_trait::async_trait]
impl SandboxResourceReader for Resources {
    async fn sandbox_resources(
        &self,
        _: &Sandbox,
    ) -> Result<SandboxResourceReading, SandboxResourceReadError> {
        panic!("desktop authorization must not read resource usage")
    }
}

async fn desktop_fixture(
    machine: bool,
    isolated: bool,
    status: SandboxStatus,
    bound: bool,
    agent_status: AgentStatus,
) -> DesktopService {
    desktop_service(
        desktop_sandbox(machine, status, bound),
        isolated,
        agent_status,
    )
    .await
}

fn desktop_sandbox(machine: bool, status: SandboxStatus, bound: bool) -> Sandbox {
    let mut root = sandbox();
    root.status = status;
    if machine {
        root.profile.content.runtime_image = Some(format!("runtime@sha256:{}", "a".repeat(64)));
        root.profile
            .content
            .environment_variables
            .push(crate::profiles::EnvironmentVariable {
                name: "CMA_MACHINE_INCLUDED".into(),
                value: "1".into(),
            });
    }
    root.runtime = bound.then(|| RuntimeBinding {
        boot_id: None,
        runtime_id: "runtime-test".into(),
        runtime_version: "runtime-image".into(),
        provision_generation: Some(1),
        bound_at: NOW.into(),
    });
    if bound {
        root.lifecycle.runtime_generation_high_water = 1;
    }
    root
}

async fn desktop_service(
    root: Sandbox,
    isolated: bool,
    agent_status: AgentStatus,
) -> DesktopService {
    let adapter = open_fencing::fixture_adapter(root.id.clone());
    let store = desktop_store(root, isolated, agent_status).await;
    DesktopService::new(
        AgentReadService::new(store.clone(), Arc::new(Resources)).with_sessions(store),
        adapter,
    )
}

async fn desktop_store(
    root: Sandbox,
    isolated: bool,
    agent_status: AgentStatus,
) -> Arc<store::InMemorySandboxStore> {
    let store = Arc::new(store::InMemorySandboxStore::default());
    store.create_sandbox(root).await.unwrap();
    store.create_workspace(workspace()).await.unwrap();
    store.create_worktree(worktree()).await.unwrap();
    let mut a = agent();
    a.status = agent_status;
    a.profile.content.isolated_agent = isolated;
    a.conversation.conversation_id = Some("conversation".into());
    a.conversation.runtime_generation = Some(1);
    a.work.settle(a.work.ready_at.clone());
    store.create_agent(a).await.unwrap();
    store
}

#[tokio::test(start_paused = true)]
async fn desktop_discovery_checks_owner_once_at_entry_and_once_before_release() {
    use crate::account_deletion::{AccountDeletionError, AccountStanding};
    use crate::resource_access::*;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    struct Probe {
        checks: AtomicUsize,
        revoke: bool,
    }
    #[async_trait::async_trait]
    impl AccountStanding for Probe {
        async fn erasing(&self, _: &SubjectId) -> Result<bool, AccountDeletionError> {
            tokio::time::sleep(std::time::Duration::from_millis(1600)).await;
            Ok(self.checks.fetch_add(1, SeqCst) != 0 && self.revoke)
        }
    }
    #[async_trait::async_trait]
    impl OrganizationAuthority for Probe {
        async fn organization_context(
            &self,
            _: &Caller,
            _: &str,
            _: &SubjectId,
        ) -> Result<CallerContext, MembershipError> {
            panic!("personal desktop")
        }
        async fn organization_choices(
            &self,
            _: &Caller,
            _: &str,
        ) -> Result<Vec<OrganizationChoice>, MembershipError> {
            panic!("personal desktop")
        }
    }
    #[async_trait::async_trait]
    impl crate::sandbox::desktop::RetainedRuntimeHydrator for Probe {
        async fn hydrate(&self, _: &Sandbox, _: &RuntimeBinding) -> layer3_adapter::Result<()> {
            assert_eq!(self.checks.load(SeqCst), 1);
            Ok(())
        }
    }

    let owner = Caller::new(
        SubjectId("owner".into()),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    for revoke in [false, true] {
        let probe = Arc::new(Probe {
            checks: AtomicUsize::new(0),
            revoke,
        });
        let root = desktop_sandbox(true, SandboxStatus::Active, true);
        let adapter = open_fencing::fixture_adapter(root.id.clone());
        let store = desktop_store(root, false, AgentStatus::Ready).await;
        let access = ResourceAccessService::new(store.clone(), probe.clone())
            .with_account_standing(probe.clone());
        let reads = AgentReadService::new(store.clone(), Arc::new(Resources))
            .with_resource_access(Arc::new(access))
            .with_sessions(store);
        let service = DesktopService::new(reads, adapter)
            .with_admission(DesktopAdmission::Protected)
            .with_runtime_hydrator(probe.clone());
        let result = service.available(&owner, &AgentId("agt_test".into())).await;
        if revoke {
            assert!(matches!(result, Err(DesktopError::RuntimeUnavailable)));
        } else {
            result.unwrap();
        }
        assert_eq!(probe.checks.load(SeqCst), 2);
    }
}

#[tokio::test]
async fn desktop_uses_sandbox_configuration_without_changing_frozen_conversation_grants() {
    let service = desktop_fixture(true, false, SandboxStatus::Active, true, AgentStatus::Ready)
        .await
        .with_admission(DesktopAdmission::Protected);
    let owner = Caller::new(
        SubjectId("owner".into()),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    let id = AgentId("agt_test".into());
    assert!(service.available(&owner, &id).await.is_ok());
    assert!(matches!(
        service.open(&owner, &id).await,
        Err(DesktopError::AuthorityUnavailable)
    ));
    let other = Caller::new(SubjectId("other".into()), owner.authorization.clone());
    assert!(matches!(
        service.available(&other, &id).await,
        Err(DesktopError::Unavailable)
    ));
    let denied = Caller::new(owner.subject, Authorization::new([]));
    assert!(matches!(
        service.available(&denied, &id).await,
        Err(DesktopError::Unavailable)
    ));
}

#[tokio::test]
async fn desktop_refuses_headless_isolated_paused_and_unbound_sandboxes() {
    let owner = Caller::new(
        SubjectId("owner".into()),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    for (machine, isolated, status, bound) in [
        (false, false, SandboxStatus::Active, true),
        (true, true, SandboxStatus::Active, true),
        (true, false, SandboxStatus::Paused, true),
        (true, false, SandboxStatus::Active, false),
    ] {
        let service = desktop_fixture(machine, isolated, status, bound, AgentStatus::Ready)
            .await
            .with_admission(DesktopAdmission::Protected);
        assert!(matches!(
            service.available(&owner, &AgentId("agt_test".into())).await,
            Err(DesktopError::Unavailable)
        ));
    }
}

#[tokio::test]
async fn desktop_startup_requires_an_active_owned_machine_and_refuses_terminal_agents() {
    let owner = Caller::new(
        SubjectId("owner".into()),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    let other = Caller::new(SubjectId("other".into()), owner.authorization.clone());
    let id = AgentId("agt_test".into());
    for sandbox_status in [
        SandboxStatus::Provisioning,
        SandboxStatus::Active,
        SandboxStatus::Reviving,
        SandboxStatus::Paused,
    ] {
        for agent_status in [
            AgentStatus::Starting,
            AgentStatus::Ready,
            AgentStatus::Working,
            AgentStatus::WaitingApproval,
            AgentStatus::Paused,
            AgentStatus::Stopping,
            AgentStatus::Stopped,
            AgentStatus::Restarting,
            AgentStatus::Deleting,
            AgentStatus::Failed,
            AgentStatus::Deleted,
        ] {
            let service = desktop_fixture(true, false, sandbox_status, true, agent_status)
                .await
                .with_admission(DesktopAdmission::Protected);
            let expected = sandbox_status == SandboxStatus::Active
                && matches!(
                    agent_status,
                    AgentStatus::Starting
                        | AgentStatus::Ready
                        | AgentStatus::Working
                        | AgentStatus::WaitingApproval
                );
            assert_eq!(service.available(&owner, &id).await.is_ok(), expected);
            assert!(service.available(&other, &id).await.is_err());
        }
    }
}

#[path = "desktop/admission_tests.rs"]
mod admission;

#[path = "desktop/open_fencing_tests.rs"]
mod open_fencing;
