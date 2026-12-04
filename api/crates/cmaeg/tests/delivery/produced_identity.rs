use super::*;

#[tokio::test]
async fn lost_produced_checkpoint_never_retries_the_answer() {
    let lifecycle = Arc::new(Lifecycle {
        discard_produced: true,
        ..Default::default()
    });
    let mut app = terminal_answer(lifecycle.clone(), "terminal-response", vec![]).await;
    app.routed_records
        .routed_settled(&app.fixture.state.master_keys)
        .await;
    assert!(matches!(
        app.routed.launch((*app.turn).clone()).await,
        LaunchOutcome::Admitted { .. }
    ));
    app.drain().await;
    assert_eq!(app.fake.texts(), ["terminal answer"]);
    let row = lifecycle.row(&app);
    assert!(row.consumers[0].produced_at.is_none());
    assert_eq!(row.consumers[0].state, ConsumerState::Completed);
    assert_eq!(row.consumers[0].deliveries.len(), 1);
    assert_eq!(row.consumers[0].deliveries[0].outcome, "confirmed");
    assert_eq!(
        row.consumers[0].deliveries[0].answer_response_id.as_deref(),
        Some("terminal-response")
    );
}

#[tokio::test]
async fn conflicting_provider_identity_cannot_deliver_an_answer() {
    let lifecycle = Arc::new(Lifecycle {
        discard_produced: true,
        ..Default::default()
    });
    let mut app = terminal_answer(lifecycle.clone(), "different-response", vec![]).await;
    app.provider.wait_for_reads(6).await;
    app.stop().await;
    assert!(app.fake.texts().is_empty());
    let row = lifecycle.row(&app);
    let consumer = &row.consumers[0];
    assert_eq!(consumer.response_id.as_deref(), Some("terminal-response"));
    assert!(consumer.deliveries.is_empty());
    assert_eq!(consumer.state, ConsumerState::Accepted);
}

#[tokio::test]
async fn conflicting_wire_output_ids_are_rejected_before_delivery() {
    for (frame, expected) in [
        (
            json!({"type":"response.output_text.done","item_id":"answer-item","response_id":"terminal-response","text":"terminal answer"}),
            Some("terminal-response"),
        ),
        (
            json!({"type":"response.output_text.done","item_id":"answer-item","response_id":"different-response","text":"terminal answer"}),
            None,
        ),
        (
            json!({"type":"response.output_item.done","output_index":0,"response":{"id":"different-response"},"item":{"type":"message","id":"answer-item","content":[{"type":"output_text","text":"terminal answer"}]}}),
            None,
        ),
        (
            json!({"type":"response.output_text.delta","item_id":"answer-item","response_id":"different-response","delta":"terminal answer"}),
            None,
        ),
    ] {
        let lifecycle = Arc::new(Lifecycle {
            discard_produced: true,
            ..Default::default()
        });
        let mut app =
            terminal_answer(lifecycle.clone(), "terminal-response", vec![frame.clone()]).await;
        if let Some(response) = expected {
            app.drain().await;
            assert_eq!(app.fake.texts(), ["terminal answer"]);
            let row = lifecycle.row(&app);
            let consumer = &row.consumers[0];
            assert!(consumer.produced_at.is_none());
            assert_eq!(consumer.deliveries.len(), 1);
            assert_eq!(
                consumer.deliveries[0].answer_response_id.as_deref(),
                Some(response)
            );
        } else {
            app.provider.wait_for_reads(6).await;
            app.stop().await;
            assert!(app.fake.texts().is_empty(), "{}", frame["type"]);
            let row = lifecycle.row(&app);
            assert!(row.consumers[0].deliveries.is_empty());
            assert!(row.consumers[0].produced_at.is_none());
        }
    }
}
