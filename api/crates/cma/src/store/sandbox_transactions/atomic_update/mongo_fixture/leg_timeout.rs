//! Exercise the first image update leg timeout against MongoDB.

use super::*;
use crate::sandbox::worker::fenced_timeout::{RollbackCause, TimeoutPersistence};
use crate::store::sandbox_maintenance::mongo_integration_tests::database;

impl MongoSandboxStore {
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
}
