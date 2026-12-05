use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn staleness_alone_does_not_stop_a_running_turn() {
    let (client, name) = database("budget_platform_stale").await;
    let (store, agent, generation, _) = running_turn(&client, &name).await;
    enter(&store, ClosureReason::MeteringUnavailable).await;
    enter(&store, ClosureReason::SpendWarning).await;
    assert_eq!(
        store
            .stop_requested(&agent.id, generation, wall_clock())
            .await
            .unwrap(),
        None
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn stop_reads_are_served_from_the_cache_within_its_ttl() {
    let (client, name) = database("budget_platform_cache").await;
    let (store, agent, generation, _) = running_turn(&client, &name).await;
    let fence = || async {
        store
            .budget_settings
            .find_one(doc! {"_id": "platform"})
            .await
            .unwrap()
            .unwrap()
            .get_i64("model_budget_admission_fence")
            .ok()
    };
    let before = fence().await;
    assert_eq!(
        store
            .stop_requested(&agent.id, generation, wall_clock())
            .await
            .unwrap(),
        None
    );
    enter(&store, ClosureReason::SpendStop).await;
    assert_eq!(
        store
            .stop_requested(&agent.id, generation, wall_clock())
            .await
            .unwrap(),
        None,
        "a cached open read answers until its TTL passes"
    );
    store.age_platform_stop_cache(std::time::Duration::from_secs(5));
    assert_eq!(
        store
            .stop_requested(&agent.id, generation, wall_clock())
            .await
            .unwrap()
            .unwrap()
            .reason,
        BudgetError::PlatformExhausted
    );
    assert_eq!(fence().await, before);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_turn_end_through_the_message_checkpoint_waits_for_local_period_writers() {
    let (client, name) = database("budget_platform_turn_end").await;
    let (store, agent, generation, _) = running_turn(&client, &name).await;
    let held = store.platform.writes.lock().await;
    let recorder = DurableAgentUpdateRecorder::new(store.clone());
    let agent_id = agent.id.clone();
    let ending = tokio::spawn(async move {
        recorder
            .record_update(
                &agent_id,
                generation,
                &mut AgentMessageAssembly::default(),
                &ConversationUpdate::TurnEnded(PromptResponse::new(TurnStopReason::EndTurn)),
                layer2_core::now_rfc3339(),
            )
            .await
    });
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert!(
        !ending.is_finished(),
        "a turn end writes the period row and is scheduled behind local period writers"
    );
    drop(held);
    ending.await.unwrap().unwrap();
    let (start, _) = open_platform().period_bounds().unwrap();
    let row = store
        .model_budget
        .find_one(doc! {"_id": crate::store::budget::period_key(start)})
        .await
        .unwrap()
        .unwrap();
    let row: layer2_core::budget::PlatformPeriodLedger =
        crate::store::sandbox_mongo::read_record(&row).unwrap();
    assert_eq!(row.reserved, 0);
    client.database(&name).drop().await.unwrap();
}
