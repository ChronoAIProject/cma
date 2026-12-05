//! Telegram retries a failed locator write without repeating the accepted agent turn.
use super::{custom_http_fixture::App, Phase, TargetState};
use crate::{
    activity::ConsumerState,
    telegram::media_fixture::{Answer, Fixture},
};
use reqwest::StatusCode;
use serde_json::{json, Value};
use std::time::Duration;

async fn completed(app: &App) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let plans = app.plans().await;
            if let Some(plan) = plans.first() {
                if app
                    .journal
                    .read::<TargetState>(&plan.targets[0].id)
                    .await
                    .unwrap()
                    .is_some_and(|(state, _)| matches!(state.phase, Phase::Completed { .. }))
                {
                    return;
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}
async fn send(app: &App, raw: &Value) -> (u16, Value) {
    let response = reqwest::Client::new()
        .post(&app.url)
        .header("x-telegram-bot-api-secret-token", "fixture-webhook")
        .json(raw)
        .send()
        .await
        .unwrap();
    (response.status().as_u16(), response.json().await.unwrap())
}
#[tokio::test]
async fn telegram_locator_failure_retries_original_http_after_provider_completion_without_second_post(
) {
    for lost_ack in [false, true] {
        let mut app = App::configured(false, |value| {
            value["sources"] = json!([{"type":"telegram","bot_id":"77","message_events":true,"admission":{"type":"all"}}]);
            value["partition"]["key"] = "conversation_and_sender".into();
            value["reply"]["sinks"] = json!([{"type":"source"}]);
        }, None).await;
        let record = app
            .records
            .memory
            .channels
            .lock()
            .unwrap()
            .keys()
            .next()
            .unwrap()
            .clone();
        let context = crate::connections::store::index_id(
            "telegram-message-context-v1",
            &[&record, "77", "42", "5"],
        );
        app.records.fault(context.clone(), lost_ack, false);
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let raw = json!({"update_id":101,"message":{"message_id":5,"date":now-5,
            "chat":{"id":42,"type":"private"},"from":{"id":42,"is_bot":false,"first_name":"Alice"},"text":"original"}});
        let (status, body) = send(&app, &raw).await;
        assert_eq!(status, 503, "{body}");
        completed(&app).await;
        let original = app.plans().await;
        assert_eq!(original.len(), 1);
        assert_eq!(
            app.provider
                .seen()
                .iter()
                .filter(|request| request.method == "POST")
                .count(),
            1
        );
        assert_eq!(
            app.records
                .memory
                .rows
                .lock()
                .unwrap()
                .contains_key(&context),
            lost_ack
        );
        let (status, body) = send(&app, &raw).await;
        assert_eq!(status, 202, "{body}");
        assert_eq!(body["status"], "accepted");
        assert_eq!(app.plans().await, original);
        assert!(app
            .records
            .memory
            .rows
            .lock()
            .unwrap()
            .contains_key(&context));
        app.drain().await;
        assert_eq!(
            app.provider
                .seen()
                .iter()
                .filter(|request| request.method == "POST")
                .count(),
            1
        );
    }
}

#[tokio::test]
async fn telegram_member_join_greeting_records_platform_refusal_and_deduplicates_redelivery() {
    for (answer, outcome) in [
        (Answer::ok(), "confirmed"),
        (
            Answer::json(
                StatusCode::FORBIDDEN,
                json!({"ok":false,"error_code":403,"description":"Bot cannot send to this group"}),
            ),
            "rejected",
        ),
    ] {
        let platform = Fixture::new().await;
        platform.answer(answer);
        let mut app = App::with_telegram(
            |value| {
                value["sources"] = json!([{
                    "type":"telegram","bot_id":"77","message_events":true,
                    "member_join_chat_ids":["-42"],
                    "admission":{
                        "type":"scoped","senders":{"type":"open"},
                        "chats":{"type":"allowlist","ids":["-42","-43"]},"groups":"all"
                    }
                }]);
                value["partition"]["key"] = "conversation_and_sender".into();
                value["reply"]["sinks"] = json!([{"type":"source"}]);
            },
            platform.api.clone(),
        )
        .await;
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let joined = json!({"update_id":101,"message":{
            "message_id":5,"date":now-1,"chat":{"id":-42,"type":"supergroup"},
            "message_thread_id":7,"is_topic_message":true,
            "new_chat_members":[{"id":61,"is_bot":false,"first_name":"Ada"}]
        }});
        let mut unselected = joined.clone();
        unselected["message"]["chat"]["id"] = (-43).into();
        let (status, body) = send(&app, &unselected).await;
        assert_eq!(status, 202, "{body}");
        assert_eq!(body["reason"], "system_event");
        assert!(app.plans().await.is_empty());
        assert!(platform.calls().is_empty());

        let (status, body) = send(&app, &joined).await;
        assert_eq!(status, 202, "{body}");
        assert_eq!(body["status"], "accepted");
        completed(&app).await;
        let plans = app.plans().await;
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].targets.len(), 1);
        assert_eq!(send(&app, &joined).await, (status, body));
        assert_eq!(app.plans().await, plans);
        app.drain().await;

        let calls = platform.calls();
        assert_eq!(calls.len(), 1);
        assert!(calls[0].path.ends_with("/sendMessage"));
        let sent: Value = serde_json::from_slice(&calls[0].body).unwrap();
        assert_eq!(sent["chat_id"], "-42");
        assert_eq!(sent["message_thread_id"], "7");
        assert_eq!(sent["text"], "hello world");
        assert_eq!(
            app.provider
                .seen()
                .iter()
                .filter(|call| call.method == "POST")
                .count(),
            1
        );
        let identity = &plans[0].identity;
        let activity = app
            .activity
            .latest(&identity.owner, identity.record_id.as_str())
            .await
            .unwrap();
        let event = activity
            .items
            .iter()
            .find(|event| event.event_id == identity.event_id.as_str())
            .expect("group join activity");
        assert_eq!(
            event.event_type.as_deref(),
            Some("telegram.group_members_joined")
        );
        let consumer = &event.consumers[0];
        assert_eq!(consumer.state, ConsumerState::Completed);
        assert_eq!(consumer.deliveries.len(), 1);
        let delivery = &consumer.deliveries[0];
        assert_eq!(delivery.outcome, outcome);
        assert_eq!(delivery.confirmed_at.is_some(), outcome == "confirmed");
        assert_eq!(
            delivery.platform_message_id.as_deref(),
            (outcome == "confirmed").then_some("800")
        );
    }
}
