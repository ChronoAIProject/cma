use super::*;
use crate::store::agent_commands::reconcile_park::FIELD;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn normal_completion_closes_late_stop_after_restart() {
    for checked in [Some(true), Some(false), None] {
        let f = Fixture::new().await;
        let result = std::panic::AssertUnwindSafe(replay(&f.store, checked))
            .catch_unwind()
            .await;
        f.cleanup().await;
        if let Err(error) = result {
            std::panic::resume_unwind(error);
        }
    }
}

async fn replay(store: &MongoSandboxStore, checked: Option<bool>) {
    let (prior, control) = pair::acknowledge_targeted_interrupt(store).await;
    // Simulate a predecessor that published the terminal without settling Stop.
    pair::finish_naturally(store, &prior, false, None).await;
    let id = &control.binding.command_id;
    let source_id = &control.binding.response_command_id;
    let pending = store.get_command(id).await.unwrap().unwrap();
    let filter = doc! {"_id": id.as_str()};
    if let Some(checked) = checked {
        seed_predecessor_park(store, &pending, "stop_response_turn_changed").await;
        if checked {
            let updated = store
                .agent_commands
                .update_one(
                    filter.clone(),
                    doc! {"$set": {format!("{FIELD}.stop_response_failure_checked"): true}},
                )
                .await
                .unwrap();
            assert_eq!(updated.matched_count, 1);
            assert_eq!(
                store.reconcile_command(source_id).await.unwrap().status,
                AgentResponseStatus::Completed
            );
        }
    }
    let source = store.get_command(source_id).await.unwrap().unwrap();
    let budget = doc! {"_id": crate::store::budget::turn_key(&prior, control.binding.turn_sequence),
    "record": {"reservation": {"settled": true}}};
    store.model_budget.insert_one(&budget).await.unwrap();
    assert!(discovered(store, &pending).await, "checked = {checked:?}");
    let applied = store.reconcile_command(id).await.unwrap();
    assert_eq!(applied.status, AgentResponseStatus::Failed);
    assert_eq!(
        applied.work.failure.as_ref().unwrap().code,
        CommandFailureCode::TargetTurnChanged
    );
    assert!(applied.work.lease.is_none());
    assert_eq!(store.reconcile_command(id).await.unwrap(), applied);
    assert_eq!(
        store.get_command_for_read(id).await.unwrap(),
        Some((applied, false))
    );
    assert!(!discovered(store, &pending).await);
    assert!(!store
        .agent_commands
        .find_one(filter)
        .await
        .unwrap()
        .unwrap()
        .contains_key("turn_cancel_outcome"));
    assert_eq!(store.get_command(source_id).await.unwrap(), Some(source));
    assert_eq!(
        store.model_budget.find_one(budget.clone()).await.unwrap(),
        Some(budget)
    );
    let lane = store
        .agent_command_orders
        .find_one(doc! {"_id": prior.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(lane.get("lease"), Some(&mongodb::bson::Bson::Null));
    assert_eq!(
        store.reconcile_command(source_id).await.unwrap().status,
        AgentResponseStatus::Completed
    );
}
