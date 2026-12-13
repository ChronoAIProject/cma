use super::*;

#[derive(Clone, Copy)]
pub(super) enum Cutoff {
    Ordinary,
    Abort,
    LostAck,
    Successor,
    Deferred,
    Parked,
    Finished,
    FinishedSuccessor,
    FinishedQueued,
}

impl Cutoff {
    pub(super) fn finished(self) -> bool {
        matches!(
            self,
            Self::Finished | Self::FinishedSuccessor | Self::FinishedQueued
        )
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn normal_completion_closes_late_stop_and_releases_its_replacement() {
    with_mongo(Scenario::Replacement(Cutoff::Finished)).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn normal_completion_closes_late_stop_before_an_independently_queued_message() {
    with_mongo(Scenario::Replacement(Cutoff::FinishedQueued)).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn normal_completion_closes_late_stop_without_releasing_a_newer_claim() {
    with_mongo(Scenario::Replacement(Cutoff::FinishedSuccessor)).await;
}

pub(super) async fn assert_finished(
    db: &mongodb::Database,
    store: &MongoSandboxStore,
    dispatched: &AdmittedAgentCommand,
    replacement: &AgentCommandId,
    successor: Option<CommandLease>,
) {
    use layer2_core::sandbox::agent_io::CommandFailureCode;
    let id = &dispatched.receipt.envelope.command_id;
    let settled = store.get_command(id).await.unwrap().unwrap();
    assert_eq!(settled.status, AgentResponseStatus::Failed);
    assert_eq!(
        settled.work.failure.as_ref().unwrap().code,
        CommandFailureCode::TargetTurnChanged
    );
    assert_eq!(settled.work.dispatch, dispatched.work.dispatch);
    assert!(settled.work.lease.is_none());
    let row = db
        .collection::<mongodb::bson::Document>("agent_commands")
        .find_one(doc! {"_id":id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert!(!row.contains_key("turn_cancel_outcome"));
    assert_eq!(
        lease(db, &settled.receipt.envelope.agent_id).await,
        successor
    );
    if successor.is_none() {
        assert_claimable(db, store, &settled, replacement).await;
    }
}

pub(super) async fn lease(db: &mongodb::Database, id: &AgentId) -> Option<CommandLease> {
    let lane = db
        .collection::<mongodb::bson::Document>("agent_command_orders")
        .find_one(doc! {"_id":id.as_str()})
        .await
        .unwrap()
        .unwrap();
    mongodb::bson::deserialize_from_bson(lane["lease"].clone()).unwrap()
}

pub(super) async fn install_successor(
    db: &mongodb::Database,
    command: &AdmittedAgentCommand,
) -> CommandLease {
    let id = &command.receipt.envelope.agent_id;
    let mut lease = lease(db, id).await.unwrap();
    let claim = &command.work.dispatch.as_ref().unwrap().claim;
    assert_eq!(lease.claim, *claim);
    // Even a new fence for the same command and holder belongs to a different claim.
    lease.claim.fence += 1;
    let expiry = layer2_core::seconds_from_rfc3339(&lease.expires_at).unwrap();
    lease.expires_at = rfc3339_at(std::time::UNIX_EPOCH + Duration::from_secs(expiry + 17));
    let result = db.collection::<mongodb::bson::Document>("agent_command_orders")
        .update_one(doc! {"_id":id.as_str(), "lease.claim.fence":i64::try_from(claim.fence).unwrap()},
                    doc! {"$set":{"lease":mongodb::bson::serialize_to_bson(&lease).unwrap()}, "$inc":{"next_fence":1_i64}})
        .await.unwrap();
    assert_eq!(result.modified_count, 1);
    lease
}

pub(super) async fn assert_claimable(
    db: &mongodb::Database,
    store: &MongoSandboxStore,
    settled: &AdmittedAgentCommand,
    replacement: &AgentCommandId,
) {
    let agent = &settled.receipt.envelope.agent_id;
    let dispatch = settled.work.dispatch.as_ref().unwrap();
    let queued = store.get_command(replacement).await.unwrap().unwrap();
    let claim_at = |at: u64| {
        let now = std::time::UNIX_EPOCH + Duration::from_secs(at);
        store.claim_observed_command(
            CommandClaimRequest {
                agent_id: agent.clone(),
                holder: "replacement-worker".into(),
                now: rfc3339_at(now),
                expires_at: rfc3339_at(now + Duration::from_secs(30)),
            },
            replacement,
            queued.revision,
        )
    };
    let now = layer2_core::seconds_from_rfc3339(&layer2_core::now_rfc3339()).unwrap();
    let prior_lease = lease(db, agent).await;
    let first = claim_at(now).await.unwrap();
    if first.is_none() {
        // Probe both sides of the actual stored lease boundary without sleeping.
        let lease = settled
            .work
            .lease
            .as_ref()
            .expect("identify the blocking lease");
        assert_eq!(lease.claim, dispatch.claim);
        let lane = db
            .collection::<mongodb::bson::Document>("agent_command_orders")
            .find_one(doc! {"_id":agent.as_str()})
            .await
            .unwrap()
            .unwrap();
        let lane_lease: CommandLease =
            mongodb::bson::deserialize_from_document(lane.get_document("lease").unwrap().clone())
                .unwrap();
        assert_eq!(
            lane_lease, *lease,
            "lane is held by this interrupt's dispatch"
        );
        let expiry = layer2_core::seconds_from_rfc3339(&lease.expires_at).unwrap();
        assert!(now < expiry);
        let before_expiry = claim_at(expiry - 1).await.unwrap();
        let at_expiry = claim_at(expiry).await.unwrap();
        let row = db
            .collection::<mongodb::bson::Document>("agent_commands")
            .find_one(doc! { "_id": settled.receipt.envelope.command_id.as_str() })
            .await
            .unwrap()
            .unwrap();
        let reason = row
            .get_document("command_reconciliation_block_v1")
            .ok()
            .and_then(|marker| marker.get_str("reason").ok());
        assert!(matches!(
            reason,
            Some("stop_response_turn_changed" | "evidence_capacity")
        ));
        assert_eq!(settled.status, AgentResponseStatus::InProgress);
        assert!(before_expiry.is_none());
        assert_eq!(at_expiry.unwrap().receipt, queued.receipt);
        eprintln!(
            "parked control held the dispatch claim with {} seconds left",
            expiry - now
        );
    }
    assert!(first.is_some_and(|claimed| claimed.receipt == queued.receipt),
            "the paired replacement must be claimable when the recorder publishes the cancelled Turn and Ready");
    assert!(
        prior_lease.is_none(),
        "the lane must be free at the cancelled cutoff before the replacement claims"
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn cancelled_turn_releases_the_lane_for_its_paired_replacement() {
    with_mongo(Scenario::Replacement(Cutoff::Ordinary)).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn aborting_the_cutoff_preserves_the_working_turn_commands_claim_and_budget() {
    with_mongo(Scenario::Replacement(Cutoff::Abort)).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn replay_after_a_lost_cutoff_acknowledgement_settles_the_turn_once() {
    with_mongo(Scenario::Replacement(Cutoff::LostAck)).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn cancelled_turn_preserves_a_successor_claim_and_its_expiry() {
    with_mongo(Scenario::Replacement(Cutoff::Successor)).await;
}

pub(super) async fn submit(
    router: &Router,
    agent: &AgentId,
    response_id: &layer2_core::ids::AgentResponseId,
    turn: u64,
    revision: u64,
    mode: Cutoff,
) -> (AgentCommandId, AgentCommandId) {
    if matches!(mode, Cutoff::FinishedQueued) {
        let (status, submitted) = submit_cancel(
            router,
            &format!("/api/v2/agents/{agent}/responses/{response_id}/controls"),
            &json!({
                "turn_sequence": turn,
                "expected_agent_revision": revision,
                "command": {"type": "cancel"},
            }),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{submitted}");
        let queued = router
            .clone()
            .oneshot(super::super::request(
                Route::ResponsesV2,
                agent,
                "independent-queued-message",
                "Continue with the next message.",
            ))
            .await
            .unwrap();
        assert_eq!(queued.status(), StatusCode::OK);
        return (
            AgentCommandId(
                submitted["control"]["receipt"]["command_id"]
                    .as_str()
                    .unwrap()
                    .into(),
            ),
            AgentCommandId(
                queued.headers()["x-cma-command-id"]
                    .to_str()
                    .unwrap()
                    .into(),
            ),
        );
    }
    let path = format!("/api/v2/agents/{}/responses/{response_id}/interrupt", agent);
    let (status, pair) = submit_cancel(
        router,
        &path,
        &json!({
            "turn_sequence": turn,
            "expected_agent_revision": revision,
            "text": "Continue with the replacement message."
        }),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{pair}");
    let command_id = |field: &str| {
        AgentCommandId(
            pair[field]["receipt"]["command_id"]
                .as_str()
                .unwrap()
                .into(),
        )
    };
    let control = command_id("control");
    let replacement = command_id("response");
    (control, replacement)
}

pub(super) async fn mark(db: &mongodb::Database, command: &AdmittedAgentCommand, mode: Cutoff) {
    use mongodb::bson::{Bson, DateTime};
    let (parked, reason, retry_after) = match mode {
        Cutoff::Deferred => (
            false,
            "evidence_capacity",
            Bson::DateTime(DateTime::from_millis(
                DateTime::now().timestamp_millis() + 60_000,
            )),
        ),
        Cutoff::Parked => (true, "invalid_evidence", Bson::Null),
        _ => return,
    };
    let marker = doc! {"version":1_i32, "parked":parked,"reason":reason,"retry_after":retry_after,
    "command_revision":command.revision as i64,"operation_sequence":command.work.dispatch.as_ref().unwrap().operation_sequence as i64};
    let updated = db.collection::<mongodb::bson::Document>("agent_commands").update_one(
        doc!{"_id":command.receipt.envelope.command_id.as_str(),"revision":command.revision as i64},
        doc!{"$set":{"command_reconciliation_block_v1":marker}}).await.unwrap();
    assert_eq!(updated.modified_count, 1);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn temporary_evidence_deferral_releases_the_paired_message_at_ready() {
    with_mongo(Scenario::Replacement(Cutoff::Deferred)).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn an_old_parked_interrupt_keeps_its_receipt_at_a_new_cutoff() {
    with_mongo(Scenario::Replacement(Cutoff::Parked)).await;
}
