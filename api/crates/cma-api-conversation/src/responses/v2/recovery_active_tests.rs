use super::*;
use axum::body::BodyDataStream;

async fn open(
    app: &Router,
    owner: &Owner,
    lease: Arc<AgentObservationAuthority>,
    path: &str,
) -> BodyDataStream {
    let result = observation_scope(lease, read(app, path, owner.agent.owner.as_str())).await;
    assert_eq!(result.status(), StatusCode::OK);
    result.into_body().into_data_stream()
}

async fn frame(body: &mut BodyDataStream) -> Value {
    let bytes = body.next().await.expect("frame before EOF").unwrap();
    let mut values = events(&bytes);
    assert_eq!(values.len(), 1);
    values.pop().unwrap()
}

#[tokio::test]
async fn one_hundred_active_turns_and_both_subscriptions_survive_overlapping_reconnects() {
    let (original, reads, store, commands, owners) = seeded_owners(false).await;
    let (reads, _, facts) = shared_tests::install(reads, store.clone(), &owners[0].agent);
    let app = routes(&commands, reads);
    tokio::time::timeout(
        Duration::from_secs(60),
        handoff(&original, &app, &store, &owners, &facts),
    )
    .await
    .expect("all active handoffs finish");
}

async fn handoff(
    original: &Router,
    app: &Router,
    store: &Arc<InMemorySandboxStore>,
    owners: &[Owner],
    facts: &shared_tests::Facts,
) {
    let wave = &tokio::sync::Barrier::new(owners.len());
    join_all(owners.iter().map(|owner| async move {
        let subject = owner.agent.owner.as_str();
        let (id, command) = submit(original, &owner.agent, subject, "active-turn").await;
        let claim = start_turn(store, &owner.agent, subject, &command).await;
        let header = store.get_agent(&owner.agent.id).await.unwrap().unwrap();
        let turn = header.conversation.active_turn.expect("dispatched turn");
        let lease = authority(owner, 3);
        let activity_path = |cursor: &Value| {
            format!(
                "/api/v2/agents/{}/events?follow=true&after_cursor={}",
                owner.agent.id,
                cursor.as_str().unwrap()
            )
        };
        let mut old_activity = open(
            app,
            owner,
            lease.clone(),
            &activity_path(&owner.expected_history.last().unwrap()["cursor"]),
        )
        .await;
        let mut old_response = open(
            app,
            owner,
            lease.clone(),
            &format!("/api/v2/responses/{id}/events"),
        )
        .await;
        let last = frame(&mut old_activity).await;
        let created = frame(&mut old_response).await;
        assert_eq!(created["type"], "response.created");
        assert_eq!(created["response"]["id"], id);
        assert_eq!(created["sequence_number"], 0);

        // All 200 original subscriptions are open. Reconnect history while
        // the original is retained, then close its fenced body before the next wave.
        wave.wait().await;
        lease.revoke();
        facts.unavailable.store(true, Ordering::SeqCst);
        let path = activity_path(&last["cursor"]);
        let mut history = open(app, owner, authority(owner, 4), &path).await;
        wave.wait().await;
        assert!(
            old_activity.next().await.is_none(),
            "expired custody released a frame"
        );
        let response_path = format!("/api/v2/responses/{id}/events?starting_after=0");
        let mut response = open(app, owner, authority(owner, 4), &response_path).await;
        wave.wait().await;
        let current = store.get_agent(&owner.agent.id).await.unwrap().unwrap();
        assert_eq!(current.conversation.active_turn, Some(turn));
        assert_eq!(
            store
                .reconcile_command(&claim.command_id)
                .await
                .unwrap()
                .status,
            AgentResponseStatus::InProgress
        );
        finish_turn(store, &owner.agent, subject, &claim).await;
        let expected = payload(read(original, &response_path, subject).await).await;
        let terminal = expected.last().unwrap();
        assert_eq!(terminal["type"], "response.completed");
        assert_eq!(terminal["response"]["id"], id);
        assert_eq!(
            terminal["response"]["output"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()["content"][0]["text"],
            format!("Reply for {subject}.")
        );
        for body in [&mut old_response, &mut response] {
            for event in &expected {
                assert_eq!(&frame(body).await, event);
            }
            assert!(body.next().await.is_none());
        }
        let expected = payload(
            read(
                original,
                &path.replace("follow=true", "follow=false"),
                subject,
            )
            .await,
        )
        .await;
        assert!(!expected.is_empty());
        let gap = json!({"agent_id": owner.agent.id, "incarnation": last["incarnation"],
                         "turn_sequence": turn, "frames": null, "reason": "reconnected"});
        let mut saw_gap = false;
        for (offset, event) in expected.iter().enumerate() {
            let mut next = frame(&mut history).await;
            if next == gap {
                assert!(!saw_gap, "duplicate reconnect notice");
                saw_gap = true;
                next = frame(&mut history).await;
            }
            assert_eq!(event["agent_id"], owner.agent.id.as_str());
            assert_eq!(
                event["sequence"],
                last["sequence"].as_u64().unwrap() + 1 + offset as u64
            );
            assert_eq!(&next, event);
        }
        assert!(saw_gap, "active subscription reported the reconnect");
        assert!(store
            .get_agent(&owner.agent.id)
            .await
            .unwrap()
            .unwrap()
            .conversation
            .active_turn
            .is_none());
    }))
    .await;
}
