use super::super::skill_material_tests::{install_scoped_skill_worker, runtime_skill};
use super::*;
use layer2_core::agent_ownership::{test_support::MemoryOwnershipStore, OwnershipCoordinator};
use layer2_core::{Authorization, Caller, Capability};

pub(super) struct ScopedSkillFixture {
    pub(super) harness: Harness,
    pub(super) resolver: Arc<ScriptedSkills>,
    pub(super) owner: Arc<OwnershipCoordinator>,
    pub(super) placement: Arc<MemoryOwnershipStore>,
    pub(super) pending: Agent,
}

impl ScopedSkillFixture {
    pub(super) async fn new() -> Self {
        let material = runtime_skill("7.0", 'a', "archive");
        let resolver = ScriptedSkills::new([Ok(vec![]), Ok(vec![material])]);
        let (mut harness, placement, owner) = Harness::with_scoped_startup(resolver.clone()).await;
        let admitted = harness.admit("publication-skill", vec![]).await;
        placement.set_parent(admitted.id.clone(), admitted.sandbox_id.clone());
        let ready = harness.drive_ready(&admitted.id).await;
        let pending = AgentOperationService::new(harness.store.clone(), harness.registry.clone())
            .install_skill(
                &Caller::new(
                    ready.owner.clone(),
                    Authorization::new([Capability::UseOwnSandboxes]),
                ),
                &ready.id,
                SkillRef {
                    source: SkillSource::Ornn,
                    id: SkillId::new("research"),
                    version: Some("7.0".into()),
                },
            )
            .await
            .unwrap();
        harness.now = SystemTime::now();
        Self {
            harness,
            resolver,
            owner,
            placement,
            pending,
        }
    }

    pub(super) fn inject(&mut self, fault: Fault) -> Arc<PublicationStore> {
        let store = Arc::new(PublicationStore {
            inner: self.harness.store.clone(),
            attempts: AtomicUsize::new(0),
            fault,
            ownership: Some(self.placement.clone()),
        });
        install_scoped_skill_worker(
            &mut self.harness,
            self.resolver.clone(),
            self.owner.clone(),
            store.clone(),
        );
        store
    }
}
