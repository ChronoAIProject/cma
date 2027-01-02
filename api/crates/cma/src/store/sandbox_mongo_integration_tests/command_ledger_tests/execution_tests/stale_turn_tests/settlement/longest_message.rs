//! The longest message that an Agent accepts is checked like a short one.
use super::unclear_send::{counted_writes, History, Owned};
use super::*;
use crate::sandbox::UnclearSendCheck;
use std::time::Duration;

/// This character until the text is as long as an Agent accepts.
fn longest(character: &str) -> String {
    let text = character.repeat(MAX_AGENT_MESSAGE_BYTES / character.len());
    assert_eq!(text.len(), MAX_AGENT_MESSAGE_BYTES);
    text
}

async fn stored_bytes(case: &Owned, id: &AgentCommandId) -> i64 {
    let row = case
        .store
        .agent_commands
        .find_one(doc! {"_id": id.as_str()})
        .projection(doc! {"_id": 0, "bytes": {"$bsonSize": "$$ROOT"}})
        .await
        .unwrap()
        .unwrap();
    i64::from(row.get_i32("bytes").unwrap())
}

/// A message with its edit, whose only write got lost.
pub(super) async fn lost(text: &str) -> (Owned, UnclearSendCheck, AgentCommandId) {
    let case = Owned::prepare_with("stale_turn_longest", History::Rows).await;
    let (input, _writes) = counted_writes(Some("synthetic lost write"));
    let check = case.check(input, false).await;
    let id = case.reserve_text("longest-message", text).await;
    case.edit(&id, text).await;
    case.run(&case.worker(&check), &id).await;
    assert_eq!(
        case.delivery().await,
        AgentOperationDelivery::RecoveryRequired
    );
    (case, check, id)
}

/// Neither the characters of both texts nor the stored form of the history
/// decide anything. Each character that JSON escapes is stored as it is.
#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn stale_turn_longest_message_is_asked_about_by_the_running_loop() {
    for history in [History::Rows, History::Segments, History::Certified] {
        for character in ["\u{1}", "\u{1f600}"] {
            Box::pin(closes_by_itself(history, character)).await;
        }
    }
}

async fn closes_by_itself(history: History, character: &str) {
    let text = longest(character);
    let case = Owned::prepare_with("stale_turn_longest_loop", history).await;
    let (input, writes) = counted_writes(Some("synthetic lost write"));
    let check = case.check(input, false).await;
    let worker = case.worker(&check);
    check.let_the_runtime_answer();
    let running = check.start();
    let id = case.reserve_text("longest-message", &text).await;
    case.edit(&id, &text).await;
    case.run(&worker, &id).await;
    let waited = case.until_closed().await;
    let bytes = stored_bytes(&case, &id).await;
    println!("{history:?} {character:?}: {bytes} bytes stored, closed after {waited:?}");
    let other = bytes - 2 * MAX_AGENT_MESSAGE_BYTES as i64;
    assert!(
        (1..16 * 1024).contains(&other),
        "{other} bytes beside both texts"
    );
    assert!(waited < Duration::from_secs(15), "closed after {waited:?}");
    assert_eq!(running.calls(), (1, 0));
    case.assert_not_received(&id).await;
    assert_eq!(writes.load(Ordering::SeqCst), 1);
    running.stop().await;
    case.finish().await;
}

/// The whole command is decoded, so damage beside the facts of the turn counts too.
#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn stale_turn_damaged_command_is_not_asked_about() {
    let (case, mut check, id) = lost(&longest("x")).await;
    check.let_the_runtime_answer();
    let commands = &case.store.agent_commands;
    let key = doc! {"_id": id.as_str()};
    let intact = commands.find_one(key.clone()).await.unwrap().unwrap();
    let envelope = "record.receipt.envelope";
    for damage in [
        doc! {"$set": {"record.unknown": true}},
        doc! {"$set": {"record.receipt.unknown": true}},
        doc! {"$set": {format!("{envelope}.unknown"): true}},
        doc! {"$unset": {format!("{envelope}.authorization"): ""}},
        doc! {"$set": {format!("{envelope}.command.input.content"): []}},
        doc! {"$set": {"key_sha256": "0".repeat(64)}},
        doc! {"$set": {"agent_order": 0_i64}},
        doc! {"$set": {"response_id": ""}},
        doc! {"$set": {"queued_input.text": ""}},
        doc! {"$set": {"record.queued_input_required": 1_i32}},
    ] {
        commands
            .update_one(key.clone(), damage.clone())
            .await
            .unwrap();
        check.ask().await;
        assert_eq!(check.calls(), (0, 0), "{damage}");
        assert_eq!(check.holds(), ["invalid_scan_state"], "{damage}");
        assert!(case.agent().await.conversation.active_turn.is_some());
        commands.replace_one(key.clone(), &intact).await.unwrap();
    }
    check.ask().await;
    assert_eq!(check.calls(), (1, 0), "{:?}", check.holds());
    case.assert_not_received(&id).await;
    case.finish().await;
}

/// A check that read more than an ordinary one leaves the turn alone for a while.
#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn stale_turn_large_check_rests_before_the_next_one() {
    let (case, mut check, id) = lost(&longest("x")).await;
    // Without an answer a check reads the command once and rests for nothing.
    check.ask().await;
    check.ask().await;
    assert_eq!(check.calls(), (2, 0), "{:?}", check.holds());
    // A longer row beside the texts makes the next check a large one.
    let key = doc! {"_id": id.as_str()};
    let pad = doc! {"$set": {"pad": "p".repeat(1024 * 1024)}};
    case.store
        .agent_commands
        .update_one(key, pad)
        .await
        .unwrap();
    check.ask().await;
    assert_eq!(check.calls(), (3, 0), "{:?}", check.holds());
    check.assert_rests_for_one_round();
    check.ask().await;
    check.sweep().await;
    check.sweep().await;
    assert_eq!(check.calls(), (3, 0), "{:?}", check.holds());
    check.end_rest();
    check.let_the_runtime_answer();
    check.ask().await;
    assert_eq!(check.calls(), (4, 0), "{:?}", check.holds());
    case.assert_not_received(&id).await;
    case.finish().await;
}
