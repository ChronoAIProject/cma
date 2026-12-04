use super::{fake_provider::FakeProviderConfig, support::Fixture};
use cmaeg::ingress::launch::{LaunchOutcome, TurnLauncher};
use serde_json::json;
#[tokio::test]
async fn messages_tools_and_final_snapshots_project_once_in_order() {
    let frames = vec![
        json!({"type":"response.in_progress","response":{"id":"response-1"}}),
        json!({"type":"response.output_item.added","output_index":0,"item":{"type":"message","id":"m1"}}),
        json!({"type":"response.output_text.delta","item_id":"m1","delta":"draft"}),
        json!({"type":"response.output_text.done","item_id":"m1","text":"answer"}),
        json!({"type":"response.output_item.done","output_index":0,"item":{"type":"message","id":"m1","content":[{"type":"output_text","text":"answer"}]}}),
        json!({"type":"response.output_item.added","output_index":1,"item":{"type":"mcp_call","id":"t1","name":"send_message","status":"in_progress"}}),
        json!({"type":"response.mcp_call.in_progress","item_id":"t1"}),
        json!({"type":"response.mcp_call.completed","item_id":"t1"}),
        json!({"type":"response.output_item.done","output_index":1,"item":{"type":"mcp_call","id":"t1","name":"send_message","status":"completed"}}),
        json!({"type":"response.future"}),
        json!({"type":"response.completed","response":{"output":[{"type":"message","content":[{"type":"output_text","text":"final answer"}]}]}}),
    ];
    let mut fixture = Fixture::new(
        FakeProviderConfig {
            frames: Some(frames),
            ..Default::default()
        },
        Default::default(),
        4,
    )
    .await;
    assert!(matches!(
        fixture.runner.launch(fixture.request("projection")).await,
        LaunchOutcome::Admitted { .. }
    ));
    let result = fixture.terminal().await;
    result.assert_completed();
    assert_eq!(result.replies, ["answer"]);
    assert_eq!(result.states[0]["phase"]["response_id"], "response-1");
    assert_eq!(result.states[0]["delivery"]["cursor"], 10);
    fixture.fake.close().await;
}
#[tokio::test]
async fn incomplete_failed_and_oversized_outputs_remain_explicit() {
    for (terminal, kind) in [
        (
            json!({"type":"response.incomplete","incomplete_details":{"reason":"max_output_tokens"}}),
            "incomplete",
        ),
        (
            json!({"type":"response.failed","error":{"code":"rejected","message":"provider rejected turn"}}),
            "failed",
        ),
        (
            json!({"type":"response.output_text.delta","item_id":"m1","delta":"x".repeat(256*1024+1)}),
            "failed",
        ),
    ] {
        let mut fixture = Fixture::new(
            FakeProviderConfig {
                frames: Some(vec![
                    json!({"type":"response.created","response":{"id":"r"}}),
                    terminal.clone(),
                ]),
                ..Default::default()
            },
            Default::default(),
            4,
        )
        .await;
        assert!(matches!(
            fixture.runner.launch(fixture.request("terminal")).await,
            LaunchOutcome::Admitted { .. }
        ));
        if terminal["type"] == "response.output_text.delta" {
            fixture.cma.routed_phase(&fixture.keys, "accepted").await;
            fixture.fake.wait_for_reads(2).await;
            fixture.runner.stop();
            fixture.runner.stopped().await;
            assert!(
                fixture.outcomes.try_recv().is_err(),
                "oversize input cannot deliver an answer"
            );
        } else {
            let result = fixture.terminal().await;
            result.assert_completed();
            assert_eq!(
                result.replies,
                [cmaeg::DeliveryConfig::default().failure_text],
                "{kind}"
            );
        }
        fixture.fake.close().await;
    }
}

#[tokio::test]
async fn routed_turn_activity_preserves_provider_native_identity_through_snapshot_and_replay() {
    use cmaeg::{activity::Change, turns::observer::ActivityObserver};
    use cmaeg_core::ids::{EventId, RecordId};
    use futures_util::future::BoxFuture;
    use std::sync::{Arc, Mutex};
    #[derive(Default)]
    struct Observed(Mutex<Vec<Change>>);
    impl ActivityObserver for Observed {
        fn checkpoint<'a>(
            &'a self,
            _: &'a RecordId,
            _: &'a EventId,
            change: Change,
        ) -> BoxFuture<'a, ()> {
            Box::pin(async move {
                self.0.lock().unwrap().push(change);
            })
        }
    }
    for native in [Some("agt_provider_native"), None] {
        let observed = Arc::new(Observed::default());
        let mut fixture = Fixture::new(FakeProviderConfig {
            frames: Some(vec![
                json!({"type":"response.created","response":{"id":"r","conversation":{"id":native}}}),
                json!({"type":"response.completed","response":{"output":[]}}),
            ]),
            ..Default::default()
        }, Default::default(), 4).await;
        fixture.routed_deps.custom.activity = observed.clone();
        fixture.runner = fixture.with_preparation(Default::default());
        let request = fixture.request("native-identity");
        let alias = request.conversation_id.to_string();
        assert_ne!(native, Some(alias.as_str()));
        assert!(matches!(
            fixture.runner.launch(request).await,
            LaunchOutcome::Admitted { .. }
        ));
        if native.is_none() {
            fixture.cma.routed_phase(&fixture.keys, "unknown").await;
            assert!(fixture.fake.log().iter().all(|call| call.method != "GET"));
            assert!(observed
                .0
                .lock()
                .unwrap()
                .iter()
                .all(|change| change.agent_id.is_none()));
            continue;
        }
        fixture.terminal().await.assert_completed();
        let identities = observed
            .0
            .lock()
            .unwrap()
            .iter()
            .filter_map(|change| change.agent_id.clone())
            .collect::<Vec<_>>();
        assert_eq!(identities, vec![native.unwrap_or("agt_test").to_owned()]);
        assert_eq!(
            fixture
                .fake
                .log()
                .iter()
                .map(|request| request.method.as_str())
                .collect::<Vec<_>>(),
            ["PUT", "POST", "GET", "GET"]
        );
        fixture.fake.close().await;
    }
}

#[tokio::test]
async fn a_terminal_answer_before_acceptance_is_delivered_once_and_acknowledged() {
    for (terminal, kind) in [
        (
            json!({"type":"response.failed","error":{"code":"rejected","message":"provider rejected turn"}}),
            "failed",
        ),
        (
            json!({"type":"response.completed","response":{"output":[{"type":"message","content":[{"type":"output_text","text":"done"}]}]}}),
            "completed",
        ),
    ] {
        let mut fixture = Fixture::new(
            FakeProviderConfig {
                frames: Some(vec![terminal]),
                ..Default::default()
            },
            Default::default(),
            4,
        )
        .await;
        // The answer reaches delivery, so the source must not be told to
        // redeliver an event whose answer its user already has.
        let outcome = fixture.runner.launch(fixture.request("unaccepted")).await;
        assert!(
            matches!(outcome, LaunchOutcome::Admitted { .. }),
            "{kind}: {outcome:?}"
        );
        let outcomes = fixture.terminal().await;
        outcomes.assert_completed();
        assert_eq!(
            outcomes.replies,
            [if kind == "completed" {
                "done".to_owned()
            } else {
                cmaeg::DeliveryConfig::default().failure_text
            }]
        );
        fixture.fake.close().await;
    }
}

#[tokio::test]
async fn a_closed_sink_is_recorded_after_durable_admission() {
    let mut fixture = Fixture::new(
        FakeProviderConfig {
            frames: Some(vec![
                json!({"type":"response.failed","error":{"code":"rejected","message":"provider rejected turn"}}),
            ]),
            ..Default::default()
        },
        Default::default(),
        4,
    )
    .await;
    let (_, closed) = tokio::sync::mpsc::channel(1);
    drop(std::mem::replace(&mut fixture.outcomes, closed));
    assert!(matches!(
        fixture
            .runner
            .launch(fixture.request("undeliverable"))
            .await,
        LaunchOutcome::Admitted { .. }
    ));
    let states = fixture.cma.routed_settled(&fixture.keys).await;
    assert_eq!(states.len(), 1);
    assert!(states[0].to_string().contains("delivery_closed"));
    assert_eq!(fixture.fake.admitted().len(), 1);
}
