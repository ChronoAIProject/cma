use super::super::checkpoint_lease;
use mongodb::{
    bson::Document,
    event::{command::CommandEvent, EventHandler},
};
use std::{collections::HashSet, sync::Mutex};
use tokio::sync::mpsc::{self, UnboundedReceiver};

pub(super) fn observe() -> (EventHandler<CommandEvent>, UnboundedReceiver<Option<i64>>) {
    let (sender, receiver) = mpsc::unbounded_channel();
    let requests = Mutex::new(HashSet::new());
    let observer = EventHandler::callback(move |event| match event {
        CommandEvent::Started(event) if is_renewal(&event.command) => {
            requests.lock().unwrap().insert(event.request_id);
        }
        CommandEvent::Succeeded(event) if requests.lock().unwrap().remove(&event.request_id) => {
            let matched = event
                .reply
                .get_i64("n")
                .or_else(|_| event.reply.get_i32("n").map(i64::from))
                .ok();
            let _ = sender.send(matched);
        }
        CommandEvent::Failed(event) if requests.lock().unwrap().remove(&event.request_id) => {
            let _ = sender.send(None);
        }
        _ => {}
    });
    (observer, receiver)
}

fn is_renewal(command: &Document) -> bool {
    if command.get_str("update").ok() != Some(checkpoint_lease::COLLECTION) {
        return false;
    }
    // Renewal uses a single server-time extension. Finish also writes the due
    // time, and fixture expiry uses a classic update instead of a pipeline.
    command
        .get_array("updates")
        .ok()
        .and_then(|updates| updates.first()?.as_document())
        .and_then(|update| update.get_array("u").ok())
        .and_then(|pipeline| pipeline.first()?.as_document())
        .and_then(|stage| stage.get_document("$set").ok())
        .is_some_and(|set| set.len() == 1 && set.get_document("lease_until").is_ok())
}
