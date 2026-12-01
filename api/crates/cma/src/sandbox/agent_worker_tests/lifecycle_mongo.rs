use super::context_overlap_fixture::StartupPrompt;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn startup_write_readback_requires_exact_evidence_and_current_custody() {
    super::context_overlap_fixture::exercise_startup_write_readback().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c3_failed_startup_settles_exact_custody_atomically() {
    for prompt in [
        StartupPrompt::Api,
        StartupPrompt::None,
        StartupPrompt::Trigger,
        StartupPrompt::Onboarding,
    ] {
        super::fixture_models::exercise_failed_startup(false, prompt).await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn c3_failed_startup_replays_only_after_confirmed_readback() {
    super::fixture_models::exercise_failed_startup(true, StartupPrompt::Api).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn expired_startup_takeover_purges_without_reopening() {
    use super::ledger_hold_tests::{scoped_receiver, ReceiverEffect};
    use crate::sandbox::agent_worker::ScheduleOutcome;
    use crate::sandbox::worker::fenced_timeout::RollbackCause;
    use layer2_core::sandbox::AgentStatus;
    use layer3_adapter::hosted::HostedMutation;
    use mongodb::bson::{doc, serialize_to_bson, DateTime, Document};

    for phase in ["executing", "fencing_rollback"] {
        let (fixture, receiver) = scoped_receiver().await;
        let agent = fixture.harness.admit(phase, Vec::new()).await;
        let admitted = fixture.lease(&agent.id).await;
        let expired = DateTime::now().timestamp_millis() - 1_000;
        let mut fields = doc! {
            "op_lease.phase": phase,
            "op_lease.deadline_at_ms": expired,
            "op_lease.lease_until_ms": expired,
            "op_lease.owner_member": "expired-fixture-member",
        };
        if phase == "fencing_rollback" {
            fields.insert(
                "op_rollback_cause",
                serialize_to_bson(&RollbackCause::Deadline).unwrap(),
            );
        }
        let result = fixture
            .database
            .collection::<Document>("agents")
            .update_one(
                doc! {"_id": agent.id.as_str(), "op_lease.op_id": &admitted.op_id},
                doc! {"$set": fields},
            )
            .await
            .unwrap();
        assert_eq!(result.modified_count, 1);
        let candidate = fixture.candidate(&agent.id).await;
        assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
        assert_eq!(
            fixture.harness.stored(&agent.id).await.status,
            AgentStatus::Failed
        );
        assert_eq!(receiver.count(ReceiverEffect::Open), 0);
        assert_eq!(receiver.count(ReceiverEffect::Purge), 1);
        let mutations = receiver.mutations();
        let [HostedMutation::PurgeSlot(purge)] = mutations.as_slice() else {
            panic!("expected only the fenced receiver purge for {phase}");
        };
        assert_eq!(purge.request.slot.as_str(), agent.id.as_str());
        assert_eq!(purge.authority_fence, admitted.op_fence + 2);
        assert_eq!(
            purge.provenance.as_ref().unwrap().originating_fence,
            admitted.originating_fence()
        );
        assert_eq!(
            purge.request.rt_op_id,
            admitted
                .effect_keys(agent.id.as_str())
                .supervisor_operation_key("rollback.fence_agent_slot")
                .as_str()
        );
        let row = fixture.row(&agent.id).await;
        let receipt = row.get_document("startup_failure_receipt").unwrap();
        assert_eq!(
            receipt.get("rollback_cause"),
            Some(&serialize_to_bson(&RollbackCause::Deadline).unwrap())
        );
        assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Idle);
        assert_eq!(receiver.count(ReceiverEffect::Purge), 1);
        fixture.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_sign_in_reaches_durable_reads_before_authentication_completes() {
    super::sign_in_tests::exercise_startup_sign_in(false, false, false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_sign_in_reaches_durable_reads_before_authentication_completes() {
    super::sign_in_tests::exercise_startup_sign_in(false, false, true).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_timeout_preserves_visible_challenge_and_cleanup_intent() {
    super::sign_in_tests::exercise_startup_sign_in(true, false, false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_startup_timeout_preserves_visible_challenge_and_cleanup_intent() {
    super::sign_in_tests::exercise_startup_sign_in(true, true, true).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn first_prompt_attached_before_sign_in_notice_preserves_both_logs() {
    super::startup_publication_tests::first_prompt_attached_before_sign_in_notice_preserves_both_logs().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_reattachment_records_over_buffer_limit_admitted_output() {
    super::sign_in_tests::exercise_retained_output_replay().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn settings_survive_reattachment_with_original_profile_and_open_receipt() {
    super::settings_replay_tests::exercise_settings_replay().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c3_open_complete_lost_reply_one_session() {
    super::settings_replay_tests::exercise_lost_open_reply().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c3_delete_during_open_never_resurrects() {
    super::settings_replay_tests::exercise_delete_during_open().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c3_corrupt_attachment_does_not_starve_later_agents() {
    super::settings_replay_tests::exercise_corrupt_attachment().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c3_reconcile_replaces_unowned_recording_and_keeps_current_recording() {
    super::settings_replay_tests::exercise_unowned_recording().await;
}
