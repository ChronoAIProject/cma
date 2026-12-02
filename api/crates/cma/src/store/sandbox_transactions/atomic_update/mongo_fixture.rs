use super::PausedImageUpdate;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof,
    RollbackCause, TimeoutPersistence,
};
use crate::store::sandbox_maintenance::mongo_integration_tests::database;
use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{SandboxStore, WorktreeStore};
use layer2_core::sandbox::{Agent, AgentStatus, Sandbox, SandboxStatus, Worktree, WorktreeStatus};
use mongodb::bson::doc;

impl MongoSandboxStore {
    pub(crate) async fn publish_original_image_fixture(
        &self,
        ctx: &OperationContext,
        reviving: &Sandbox,
        runtime: &layer3_adapter::RuntimeHandle,
        observed: &layer3_adapter::RuntimeStatus,
    ) -> Sandbox {
        use layer2_core::sandbox::store::{
            SandboxLifecycleAgentScope, SandboxLifecycleMutation, SandboxMutationGuard,
        };
        use layer2_core::sandbox::{RuntimeBinding, SandboxEventKind};
        let payload = "a".repeat(64);
        assert_eq!(
            self.confirm_revive_batch_dispatch(ctx, reviving, runtime, observed, &payload, &[],)
                .await
                .unwrap(),
            Confirmed::Applied(())
        );
        let at = layer2_core::now_rfc3339();
        assert_eq!(
            self.publish_retained_revive(ctx, &payload, &"b".repeat(64), None, |current| {
                assert!(current.agents.is_empty());
                assert_eq!(current.runtime, *runtime);
                assert_eq!(current.receiver.boot_id, observed.boot_id);
                assert_eq!(current.sandbox.in_flight_operation(), Some(&current.lease));
                let mut next = current.sandbox.clone();
                let original_image = next
                    .retained_runtime_binding()
                    .unwrap()
                    .runtime_version
                    .clone();
                next.publish_same_image_revival(
                    &current.lease,
                    RuntimeBinding {
                        runtime_id: runtime.0.clone(),
                        runtime_version: original_image,
                        provision_generation: Some(observed.generation),
                        boot_id: Some(observed.boot_id.clone()),
                        bound_at: at.clone(),
                    },
                    at.clone(),
                )
                .unwrap();
                assert!(next.in_flight_operation().is_none());
                assert_eq!(next.operation_lease(), Some(&current.lease));
                Ok((
                    SandboxLifecycleMutation {
                        guard: SandboxMutationGuard::capture(&current.sandbox),
                        sandbox: next,
                        agents: Vec::new(),
                        agent_scope: SandboxLifecycleAgentScope::Touched,
                        appended_at: at,
                        events: vec![SandboxEventKind::StatusChanged {
                            from: SandboxStatus::Reviving,
                            to: SandboxStatus::Active,
                        }],
                    },
                    Vec::new(),
                    Vec::new(),
                ))
            },)
                .await
                .unwrap(),
            Confirmed::Applied(())
        );
        self.get_sandbox(&reviving.id).await.unwrap().unwrap()
    }

    /// Commit Op 7 without its publisher's continuation: the process stopped
    /// after Active committed and before Op 8 was admitted.
    pub(crate) async fn publish_original_image_without_followup_fixture(
        &self,
        ctx: &OperationContext,
        reviving: &Sandbox,
    ) -> Sandbox {
        let source = reviving.retained_runtime_binding().unwrap();
        let runtime = layer3_adapter::RuntimeHandle::new(source.runtime_id.clone());
        let observation: layer3_adapter::RuntimeStatus =
            serde_json::from_value(serde_json::json!({
                "sandbox_id": reviving.id.as_str(),
                "generation": ctx.runtime_generation,
                "home_identity": &reviving.retained_home_recovery().unwrap().home_identity,
                "boot_id": "c".repeat(32),
                "installation_ready": true,
                "credential_ready": true,
                "restore_pending": false,
                "agent_processes": 0,
            }))
            .unwrap();
        self.publish_original_image_fixture(ctx, reviving, &runtime, &observation)
            .await
    }

    /// Hold an Active follow-up behind one Agent whose turn has not settled.
    pub(crate) async fn seed_working_followup_agent(&self, sandbox: &Sandbox) -> Agent {
        use crate::store::sandbox_maintenance::mongo_integration_tests::{
            insert_agent, ready_agent,
        };
        let mut agent = ready_agent(sandbox, "agt-b4-followup-working");
        agent.status = AgentStatus::Working;
        insert_agent(self, &agent, &sandbox.updated_at).await;
        agent
    }

    /// Settle the held Agent's turn so the follow-up may fence and park it.
    pub(crate) async fn settle_followup_agent_fixture(&self, working: &Agent) -> Agent {
        let mut ready = working.clone();
        ready.status = AgentStatus::Ready;
        let result = self
            .agents
            .replace_one(
                doc! {"_id": working.id.as_str()},
                crate::store::agents::agent_document(&ready).unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(result.matched_count, 1);
        ready
    }

    pub(crate) async fn admit_image_update_followup_fixture(
        &self,
        expected: &Sandbox,
        revive: &OperationContext,
    ) -> OperationContext {
        use crate::store::agent_log_segments::transaction_scope::TransactionScope;
        let admitted_at_ms = self
            .sandbox_phases("active")
            .server_time_ms()
            .await
            .unwrap();
        let mut session = self.client.start_session().await.unwrap();
        let scope = TransactionScope::start(&mut session).await.unwrap();
        let (session, rotating, lease) = self
            .stage_image_update_followup(
                scope,
                expected,
                &revive.lease.owner_member,
                revive.owner_epoch,
                admitted_at_ms,
            )
            .await
            .unwrap_or_else(|error| match error {
                super::ApplyError::Domain(error) => panic!("{error}"),
                super::ApplyError::Driver(error) => panic!("{error}"),
            })
            .unwrap();
        assert!(matches!(
            commit_transaction(session).await,
            CommitOutcome::Committed
        ));
        assert_eq!(rotating.status, SandboxStatus::Rotating);
        assert!(rotating.pending_followup_update().is_none());
        assert_eq!(lease.op_kind, MajorOpKind::UpdateSandboxImage);
        assert_ne!(lease.op_id, revive.lease.op_id);
        assert_eq!(lease.op_fence, revive.lease.op_fence + 1);
        self.read_admitted_sandbox_operation(
            &expected.id,
            layer2_core::sandbox_shard_id(expected.id.as_str()),
        )
        .await
        .unwrap()
        .unwrap()
    }

    pub(crate) async fn seed_paused_image_update_fixture(
        &self,
        image: &str,
    ) -> (Sandbox, Sandbox, OperationContext) {
        let paused = self
            .seed_retained_paused_sandbox("sbx-b4-paused-intent")
            .await;
        let admitted_at_ms = self
            .sandbox_phases("paused")
            .server_time_ms()
            .await
            .unwrap();
        let mut session = self.client.start_session().await.unwrap();
        start_transaction(&mut session).await.unwrap();
        let at = layer2_core::now_rfc3339();
        let (reviving, lease, intent) = self
            .stage_paused_image_update(
                &mut session,
                &paused,
                PausedImageUpdate {
                    request_id: "fixture-parent",
                    first_leg_id: "fixture-original-revive",
                    target_image: image,
                    owner_member: "fixture-owner",
                    owner_epoch: 1,
                    admitted_at_ms,
                    at: &at,
                    evidence: None,
                },
            )
            .await
            .unwrap_or_else(|error| match error {
                super::ApplyError::Domain(error) => panic!("{error}"),
                super::ApplyError::Driver(error) => panic!("{error}"),
            });
        assert!(matches!(
            commit_transaction(&mut session).await,
            CommitOutcome::Committed
        ));
        start_transaction(&mut session).await.unwrap();
        let replay = self
            .replay_paused_image_update(
                &mut session,
                &paused.id,
                &paused.owner,
                "fixture-parent",
                image,
            )
            .await
            .unwrap_or_else(|_| panic!("paused update receipt was not replayable"));
        assert_eq!(replay, Some((reviving.clone(), intent)));
        session.abort_transaction().await.unwrap();
        let ctx = self
            .read_admitted_sandbox_operation(
                &paused.id,
                layer2_core::sandbox_shard_id(paused.id.as_str()),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(ctx.lease, lease);
        assert_eq!(ctx.lease.op_kind, MajorOpKind::ReviveSandbox);
        assert_eq!(reviving.pending_followup_update(), Some(image));
        assert_eq!(
            reviving.retained_runtime_binding(),
            paused.retained_runtime_binding()
        );
        (paused, reviving, ctx)
    }

    pub(crate) async fn exercise_first_image_update_leg_timeout() {
        use layer2_core::sandbox::agent_io::{CommandFailure, CommandFailureCode};

        let (client, name, store) = database().await;
        let target = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
        let (paused, _, mut ctx) = store.seed_paused_image_update_fixture(&target).await;
        let phases = store.sandbox_phases("reviving");
        let now = phases.server_time_ms().await.unwrap();
        let expired = now - 1;
        let predicate = crate::store::work_schema::sandbox_phase_filter(
            "reviving",
            &ctx,
            OpExecPhase::Executing,
            true,
        )
        .unwrap();
        assert_eq!(
            store
                .sandboxes
                .update_one(
                    predicate,
                    doc! {"$set": {"op_lease.deadline_at_ms": expired}},
                )
                .await
                .unwrap()
                .matched_count,
            1
        );
        ctx.lease.deadline_at_ms = expired;
        assert_eq!(
            phases
                .mark_fencing_rollback(&ctx, Some(RollbackCause::Deadline))
                .await
                .unwrap(),
            Confirmed::Applied(RollbackCause::Deadline),
        );
        ctx.lease.phase = OpExecPhase::FencingRollback;
        assert!(allocation_finality(&ctx, 1).is_none());
        assert_eq!(
            store
                .get_sandbox(&paused.id)
                .await
                .unwrap()
                .unwrap()
                .pending_followup_update(),
            Some(target.as_str())
        );
        let proof = allocation_finality(&ctx, 0).unwrap();
        let custody = Self::retained_revive_fixture_custody(&client, &name).await;
        let at = layer2_core::now_rfc3339();
        assert_eq!(
            store
                .publish_rolled_back_revive(
                    &custody,
                    &ctx,
                    (proof, RollbackCause::Deadline),
                    CommandFailure {
                        code: CommandFailureCode::SandboxReviveTimeout,
                        at: at.clone()
                    },
                    &"d".repeat(64),
                    |current| {
                        assert_eq!(current.in_flight_operation(), Some(&ctx.lease));
                        let mut next = current.clone();
                        next.lifecycle.runtime_provision = None;
                        next.hydrate_pending_followup_update(None).unwrap();
                        next.transition(SandboxStatus::Paused, at, None).unwrap();
                        next.validate().unwrap();
                        Ok(next)
                    },
                )
                .await
                .unwrap(),
            Confirmed::Applied(())
        );
        let final_row = store
            .sandboxes
            .find_one(doc! {"_id": paused.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        let final_state = store.get_sandbox(&paused.id).await.unwrap().unwrap();
        assert_eq!(final_state.status, SandboxStatus::Paused);
        assert_eq!(final_state.operation_lease(), Some(&ctx.lease));
        assert!(final_state.in_flight_operation().is_none());
        assert_eq!(final_state.lifecycle.home, paused.lifecycle.home);
        assert_eq!(
            final_state.retained_runtime_binding(),
            paused.retained_runtime_binding()
        );
        assert!(final_state.pending_followup_update().is_none());
        assert!(!final_row.contains_key("op_image_update_target"));
        assert!(!final_row.contains_key("op_image_update_start_target"));
        assert_eq!(
            final_row
                .get_document("op_lease")
                .unwrap()
                .get_str("op_kind")
                .unwrap(),
            "revive_sandbox"
        );
        client.database(&name).drop().await.unwrap();
    }

    pub(crate) async fn take_over_image_update_fixture(
        &self,
        ctx: &OperationContext,
    ) -> OperationContext {
        self.reassign_image_update_fixture(ctx, "fixture-successor", ctx.owner_epoch + 1)
            .await
    }

    pub(crate) async fn reassign_image_update_fixture(
        &self,
        ctx: &OperationContext,
        member: &str,
        epoch: u64,
    ) -> OperationContext {
        let phases = self.sandbox_phases("rotating");
        let expired = phases.server_time_ms().await.unwrap() - 1;
        let mut incumbent = ctx.clone();
        let mut predicate =
            crate::store::work_schema::sandbox_phase_filter("rotating", ctx, ctx.lease.phase, true)
                .unwrap();
        predicate.insert("op_lease.lease_until_ms", ctx.lease.lease_until_ms);
        let result = self
            .sandboxes
            .update_one(
                predicate,
                doc! {"$set": {"op_lease.lease_until_ms": expired}},
            )
            .await
            .unwrap();
        assert_eq!(result.matched_count, 1);
        incumbent.lease.lease_until_ms = expired;
        let successor = match phases
            .claim_expired_operation(&incumbent, member, epoch)
            .await
            .unwrap()
        {
            Confirmed::Applied(successor) => successor,
            other => panic!("fixture takeover did not advance custody: {other:?}"),
        };
        assert_eq!(successor.lease.deadline_at_ms, ctx.lease.deadline_at_ms);
        assert_eq!(
            successor.lease.originating_fence(),
            ctx.lease.originating_fence()
        );
        assert_eq!(successor.lease.op_fence, ctx.lease.op_fence + 1);
        successor
    }

    /// Seed the output position and already parked child for Phase B tests.
    pub(crate) async fn seed_parked_image_update_agent(
        &self,
        sandbox: &Sandbox,
        ctx: &OperationContext,
    ) -> Agent {
        use crate::store::sandbox_maintenance::mongo_integration_tests::{
            insert_agent, ready_agent,
        };
        let mut agent = ready_agent(sandbox, "agt-b4-original");
        agent.status = AgentStatus::Paused;
        insert_agent(self, &agent, &sandbox.updated_at).await;
        self.create_worktree(Worktree {
            id: agent.worktree_id.clone(),
            workspace_id: agent.workspace_id.clone(),
            sandbox_id: sandbox.id.clone(),
            owner: sandbox.owner.clone(),
            name: "wt-1".into(),
            path: "/home/cma/update/.worktrees/wt-1".into(),
            branch: "cma/wt-1".into(),
            base_commit: "a".repeat(40),
            status: WorktreeStatus::Ready,
            agent_id: Some(agent.id.clone()),
            revision: 1,
        })
        .await
        .unwrap();
        let lease = mongodb::bson::serialize_to_document(&ctx.lease).unwrap();
        let result = self
            .agents
            .update_one(
                doc! {"_id": agent.id.as_str()},
                doc! {"$set": {"op_lease": lease}},
            )
            .await
            .unwrap();
        assert_eq!(result.matched_count, 1);
        agent.hydrate_operation_lease(Some(ctx.lease.clone()));
        agent
    }

    pub(crate) async fn seed_active_image_update_fixture(
        &self,
        image: &str,
    ) -> (Sandbox, OperationContext) {
        self.seed_worker_image_update_fixture(image, false, "fixture-owner")
            .await
    }

    pub(crate) async fn expire_image_update_anchor_fixture(&self, ctx: &OperationContext) -> i64 {
        let leg = self
            .read_anchored_image_rollback(ctx)
            .await
            .unwrap()
            .unwrap();
        let now = self
            .sandbox_phases("rotating")
            .server_time_ms()
            .await
            .unwrap();
        assert!(now < leg.deadline_at_ms);
        let expired = now - 1;
        let mut predicate = crate::store::work_schema::sandbox_phase_filter(
            "rotating",
            ctx,
            OpExecPhase::FencingRollback,
            true,
        )
        .unwrap();
        predicate.insert(
            "op_image_update_rollback.deadline_at_ms",
            leg.deadline_at_ms,
        );
        let result = self
            .sandboxes
            .update_one(
                predicate,
                doc! {"$set": {"op_image_update_rollback.deadline_at_ms": expired}},
            )
            .await
            .unwrap();
        assert_eq!(result.matched_count, 1);
        expired
    }
}

pub(super) fn allocation_finality(
    ctx: &OperationContext,
    surviving_pods: usize,
) -> Option<QuiescenceProof> {
    QuiescenceProof::confirm(
        ctx,
        QuiescenceEvidence::Allocation {
            authority: QuiescenceAuthority {
                action_key: ctx.quiescence_key().to_string(),
                runtime_generation: ctx.runtime_generation,
                owner_member: ctx.lease.owner_member.clone(),
                owner_epoch: ctx.owner_epoch,
            },
            target: ctx.quiescence_target.clone(),
            late_requests_fenced: true,
            inventory_complete: true,
            surviving_pods,
        },
    )
}
