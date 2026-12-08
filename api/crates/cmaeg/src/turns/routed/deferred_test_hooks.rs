use super::tool_reply_store::ReplyClaim;
use std::{
    collections::HashMap,
    future::Future,
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};
use tokio::sync::Notify;

static DEADLINES: LazyLock<Mutex<HashMap<String, Arc<Notify>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(in crate::turns::routed) struct DeadlineGuard {
    operation: String,
    trigger: Arc<Notify>,
}
impl DeadlineGuard {
    pub(in crate::turns::routed) fn fire(&self) {
        self.trigger.notify_one();
    }
}
impl Drop for DeadlineGuard {
    fn drop(&mut self) {
        DEADLINES.lock().unwrap().remove(&self.operation);
    }
}

pub(in crate::turns::routed) fn arm_deadline(operation: &str) -> DeadlineGuard {
    let trigger = Arc::new(Notify::new());
    DEADLINES
        .lock()
        .unwrap()
        .insert(operation.into(), trigger.clone());
    DeadlineGuard {
        operation: operation.into(),
        trigger,
    }
}

pub(in crate::turns::routed) async fn send_with_deadline<T, F: Future<Output = T>>(
    operation: &str,
    default_window: Duration,
    fut: F,
) -> Result<T, tokio::time::error::Elapsed> {
    let trigger = DEADLINES.lock().unwrap().get(operation).cloned();
    match trigger {
        None => tokio::time::timeout(default_window, fut).await,
        Some(trigger) => tokio::select! {
            biased;
            res = fut => Ok(res),
            () = trigger.notified() => {
                tokio::time::timeout(Duration::ZERO, std::future::pending::<T>()).await
            }
        },
    }
}

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub(in crate::turns::routed) enum Point {
    BeforePrepare,
    AfterPrepare,
    BeforeGrantPermit,
    AfterReplySettled,
}

struct Slot {
    reached: Arc<Notify>,
    release: Arc<Notify>,
}

static HOOKS: LazyLock<Mutex<HashMap<(String, Point), Slot>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(in crate::turns::routed) struct HookGuard {
    key: (String, Point),
    pub reached: Arc<Notify>,
    pub release: Arc<Notify>,
}
impl Drop for HookGuard {
    fn drop(&mut self) {
        HOOKS.lock().unwrap().remove(&self.key);
        self.release.notify_waiters();
    }
}

pub(in crate::turns::routed) fn install(operation: &str, point: Point) -> HookGuard {
    let reached = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let key = (operation.to_owned(), point);
    HOOKS.lock().unwrap().insert(
        key.clone(),
        Slot {
            reached: reached.clone(),
            release: release.clone(),
        },
    );
    HookGuard {
        key,
        reached,
        release,
    }
}

async fn pause(operation: &str, point: Point) {
    let slot = HOOKS.lock().unwrap().remove(&(operation.to_owned(), point));
    if let Some(slot) = slot {
        slot.reached.notify_one();
        slot.release.notified().await;
    }
}

pub(super) async fn before_prepare(op_id: &Mutex<Option<String>>, claim: &ReplyClaim) {
    let id = claim.operation_parts().2.operation.clone();
    *op_id.lock().unwrap() = Some(id.clone());
    pause(&id, Point::BeforePrepare).await;
}

pub(super) async fn after_prepare(op_id: &Mutex<Option<String>>) {
    let id = op_id.lock().unwrap().clone();
    if let Some(id) = id {
        pause(&id, Point::AfterPrepare).await;
    }
}

pub(super) async fn before_grant_permit(op_id: &Mutex<Option<String>>) {
    let id = op_id.lock().unwrap().clone();
    if let Some(id) = id {
        pause(&id, Point::BeforeGrantPermit).await;
    }
}

pub(in crate::turns::routed) async fn after_reply_settled(operation: &str) {
    pause(operation, Point::AfterReplySettled).await;
}

pub(in crate::turns::routed) fn op_row_id(target_id: &str, operation: &str) -> String {
    super::storage::identifier(&("ordinary_route_tool_operation_v1", target_id, operation))
}

pub(in crate::turns::routed) fn unique_request(
    event_id: &str,
) -> crate::ingress::launch::LaunchRequest {
    let mut activity = super::test_support::fixture::message(event_id);
    activity.event_id = cmaeg_core::ids::EventId::new(event_id).unwrap();
    super::test_support::fixture::request(
        |v| v["routing"]["default_targets"] = serde_json::json!(["default"]),
        activity,
    )
}

pub(in crate::turns::routed) async fn lookup_answer(
    setup: &super::test_support::Setup,
    delivery: &super::RoutedDelivery,
    answer: &super::AcceptedAnswerIdentity,
) -> serde_json::Value {
    let channel = setup.current.channel.lock().unwrap().clone();
    let target = setup.target();
    serde_json::to_value(
        delivery
            .tool_replies()
            .accepted_answer_receipt(
                crate::auth::AgentCaller {
                    key_hash: channel.agent_key_hash,
                },
                &channel,
                super::AnswerReceiptLookup {
                    channel_id: channel.id.clone(),
                    binding_id: target.launch.provider.binding_id.clone(),
                    event_id: setup.plan.identity.event_id.clone(),
                    response_id: answer.response_id.clone(),
                    item_id: answer.item_id.clone(),
                },
            )
            .await
            .unwrap()
            .unwrap()
            .result,
    )
    .unwrap()
}

pub(in crate::turns::routed) fn answer_frame(
    response_id: &str,
    item_id: &str,
    text: &str,
) -> crate::providers::RecoveryEvent {
    let mut frame = super::test_support::recovery_frame(response_id, 0, false);
    frame.event = crate::providers::ResponsesEvent::OutputItemDone {
        index: 0,
        item: crate::providers::OutputItem::Message {
            id: item_id.into(),
            text_so_far: text.into(),
        },
    };
    frame.raw = serde_json::json!({
        "type": "response.output_item.done", "response_id": response_id, "sequence_number": 0,
        "output_index": 0,
        "item": {"id": item_id, "type": "message", "role": "assistant",
            "cmaeg_delivery": "primary_v1", "content": [{"type": "output_text", "text": text}]}
    });
    frame
}
