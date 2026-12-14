use super::*;

use crate::sandbox::agent_worker::support::effects::{
    AgentOperationClaim, AgentPurgePlan, ScopedAgentConnections, ScopedAgentControls,
    ScopedAgentOperations,
};
use crate::sandbox::agent_worker::support::lifecycle_failure::{
    AgentStartupPersistence, StartupAttemptPersistence, StartupOpenMaterial,
};
use crate::sandbox::agent_worker::ConnectionSweep;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, ExecError, OperationContext, Outcome, RollbackCause, TimeoutPersistence,
};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{AgentStartupClaim, AgentStartupReady};
use layer3_adapter::wire::v4::{
    MutationProvenance, OpenAgentCompletePayload, OpenAgentSignInNotice,
};

pub(in crate::sandbox::agent_worker_tests) fn memory_startup_persistence(
    store: Arc<InMemorySandboxStore>,
) -> Box<dyn AgentStartupPersistence> {
    Box::new(MemoryStartup(store))
}

pub(super) fn effects(
    store: Arc<InMemorySandboxStore>,
    targets: &[Agent],
) -> ScopedAgentOperations {
    let effects = Arc::new(FixtureEffects {
        store,
        targets: targets.iter().map(|agent| agent.id.clone()).collect(),
    });
    ScopedAgentOperations {
        controls: effects.clone(),
        connections: effects,
    }
}

struct FixtureEffects {
    store: Arc<InMemorySandboxStore>,
    targets: Vec<AgentId>,
}

#[async_trait::async_trait]
impl ScopedAgentControls for FixtureEffects {
    async fn due_control_in(
        &self,
        scope: &WorkScope<'_>,
        now: SystemTime,
        limit: u16,
        receiver_holds: &BTreeSet<AgentId>,
    ) -> Result<Vec<ScopedCandidate<AgentId>>, SandboxStoreError> {
        let ready_at = rfc3339_at(now);
        let mut candidates = Vec::new();
        for id in &self.targets {
            let Some(agent) = self.store.get_agent(id).await? else {
                continue;
            };
            if agent.status != AgentStatus::Stopping
                || agent.requested_stop_reason != Some(AgentStopReason::Owner)
                || agent.work.ready_at > ready_at
                || receiver_holds.contains(id)
                || !agent
                    .operation_lease()
                    .is_some_and(|lease| lease.op_kind == MajorOpKind::StopAgent)
            {
                continue;
            }
            let candidate = ScopedCandidate {
                id: agent.id,
                shard_id: layer2_core::sandbox_shard_id(agent.sandbox_id.as_str()),
                sandbox_id: agent.sandbox_id,
                placement_revision: scope.placement_revision,
            };
            if scope.accepts(&candidate) {
                candidates.push(candidate);
                if candidates.len() == usize::from(limit) {
                    break;
                }
            }
        }
        Ok(candidates)
    }

    async fn claim_control_in(
        &self,
        _: &WorkScope<'_>,
        _: &ScopedCandidate<AgentId>,
        _: SystemTime,
        _: Option<u64>,
    ) -> Result<Option<AgentOperationClaim>, SandboxStoreError> {
        panic!("the stale receiver must be refused before claiming the Stop")
    }

    async fn confirm_claim(
        &self,
        _: &AgentOperationClaim,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        panic!("no Stop claim is admitted in the acquisition fixture")
    }

    async fn run_control(&self, _: &AgentOperationClaim) -> Result<Outcome, ExecError> {
        panic!("no Stop effect is authorized in the acquisition fixture")
    }
}

#[async_trait::async_trait]
impl ScopedAgentConnections for FixtureEffects {
    async fn reconcile_in(
        &self,
        _: &WorkScope<'_>,
        _: SystemTime,
    ) -> Result<usize, SandboxStoreError> {
        Ok(0)
    }

    async fn reconcile_slice_in(
        &self,
        _: &WorkScope<'_>,
        _: SystemTime,
        _: &mut ConnectionSweep,
    ) -> Result<bool, SandboxStoreError> {
        Ok(true)
    }

    async fn attach_ready(
        &self,
        claim: &AgentOperationClaim,
        receipt: &AgentStartupReady,
    ) -> Result<(), SandboxStoreError> {
        let admitted = claim.startup.as_ref().expect("the scoped startup claim");
        assert_eq!(receipt.agent_id, admitted.agent.id);
        let published = self.store.get_agent(&receipt.agent_id).await?.unwrap();
        assert_eq!(published.status, AgentStatus::Ready);
        assert_eq!(
            published.conversation.conversation_id.as_deref(),
            Some(receipt.conversation_id.as_str())
        );
        assert_eq!(
            published.conversation.runtime_generation,
            Some(receipt.runtime_generation)
        );
        Ok(())
    }
}

tokio::task_local! {
    pub(in crate::sandbox::agent_worker_tests) static REFUSED_SKILL: std::cell::RefCell<
        Option<(AgentId, crate::store::startup_open::StartupSkillFailure)>
    >;
}

struct MemoryStartup(Arc<InMemorySandboxStore>);

impl AgentStartupPersistence for MemoryStartup {
    fn scope<'a>(
        &'a self,
        claim: &'a AgentStartupClaim,
        scope_is_current: &'a (dyn Fn() -> bool + Sync),
    ) -> Box<dyn StartupAttemptPersistence + 'a> {
        Box::new(MemoryAttempt {
            store: self.0.as_ref(),
            claim,
            scope_is_current,
        })
    }
}

struct MemoryAttempt<'a> {
    store: &'a InMemorySandboxStore,
    claim: &'a AgentStartupClaim,
    scope_is_current: &'a (dyn Fn() -> bool + Sync),
}

#[async_trait::async_trait]
impl TimeoutPersistence for MemoryAttempt<'_> {
    async fn mark_fencing_rollback(
        &self,
        _: &OperationContext,
        cause: Option<RollbackCause>,
    ) -> Result<Confirmed<RollbackCause>, SandboxStoreError> {
        if REFUSED_SKILL
            .try_with(|observed| {
                assert_eq!(observed.borrow().as_ref().unwrap().0, self.claim.agent.id);
                assert_eq!(cause, Some(RollbackCause::EffectRefused));
            })
            .is_ok()
        {
            return Ok(Confirmed::Superseded);
        }
        panic!("the healthy Agent must complete startup without rollback")
    }

    async fn schedule_retry(
        &self,
        _: &OperationContext,
        _: i64,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        panic!("the healthy Agent must complete its first authorized startup attempt")
    }
}

#[async_trait::async_trait]
impl StartupAttemptPersistence for MemoryAttempt<'_> {
    fn observe_startup_skill_failure(
        &self,
        failure: crate::store::startup_open::StartupSkillFailure,
    ) {
        let _ = REFUSED_SKILL.try_with(|observed| {
            assert!(observed
                .replace(Some((self.claim.agent.id.clone(), failure)))
                .is_none());
        });
    }

    async fn server_time_ms(&self) -> Result<Option<i64>, SandboxStoreError> {
        let elapsed = SystemTime::UNIX_EPOCH.elapsed().unwrap();
        Ok(Some(i64::try_from(elapsed.as_millis()).unwrap()))
    }

    fn observe_startup_hold(&self, _: i64) {
        panic!("the healthy fixture runtime must accept Open")
    }

    async fn publish_open_notice(
        &self,
        _: &OperationContext,
        _: OpenAgentSignInNotice,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        panic!("the already-authorized fixture must not require sign-in")
    }

    async fn confirmed_rollback_lease(
        &self,
        _: &OperationContext,
    ) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
        panic!("the fixture does not admit a rollback")
    }

    async fn open_material(&self) -> Result<Option<StartupOpenMaterial>, SandboxStoreError> {
        if !(self.scope_is_current)() {
            return Ok(None);
        }
        Ok(Some(StartupOpenMaterial {
            originating_fence: self.claim.lease.originating_fence(),
            payload: self.store.startup_open_payload(self.claim)?,
        }))
    }

    async fn pin_open_payload(
        &self,
        context: &OperationContext,
        payload: &OpenAgentCompletePayload,
        provenance: &MutationProvenance,
        resolved_skills: Option<&[layer2_core::sandbox::ResolvedAgentSkill]>,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        if !(self.scope_is_current)() {
            return Ok(Confirmed::Superseded);
        }
        assert_eq!(context.lease, self.claim.lease);
        assert_eq!(
            provenance.originating_fence,
            self.claim.lease.originating_fence()
        );
        self.store
            .pin_startup_open_with_skills(self.claim, payload, resolved_skills)?;
        Ok(Confirmed::Applied(()))
    }

    fn observe_worktree_refusal(&self, _: crate::store::startup_open::StartupWorktreeRefusal) {
        unreachable!()
    }

    async fn read_worktree_refusal(
        &self,
        _: &OperationContext,
    ) -> Result<Option<crate::store::startup_open::StartupWorktreeRefusal>, SandboxStoreError> {
        Ok(None)
    }

    async fn reserve_purge(
        &self,
        _: &OperationContext,
    ) -> Result<Option<AgentPurgePlan>, SandboxStoreError> {
        panic!("the acquisition fixture does not authorize a purge")
    }

    async fn publish_failed(
        &self,
        _: &OperationContext,
        _: crate::store::startup_open::StartupRollbackProof,
        _: RollbackCause,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        panic!("the healthy Agent must publish Ready")
    }
}
