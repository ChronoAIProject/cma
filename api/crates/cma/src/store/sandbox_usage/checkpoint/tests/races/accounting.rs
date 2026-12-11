use super::super::*;
use crate::store::sandbox_usage_export::CAPTURES;
use futures_util::TryStreamExt;
use layer2_core::sandbox_usage::UsageTotals;

#[derive(Debug, PartialEq)]
pub(super) struct Accounting {
    pub(super) state: SandboxUsage,
    events: Vec<UsageEvent>,
    captures: Vec<Document>,
}

pub(super) async fn accounting(db: &Database, store: &MongoSandboxStore, id: &str) -> Accounting {
    let state = store
        .sandbox_usage
        .find_one(doc! {"_id": id})
        .await
        .unwrap()
        .unwrap();
    let filter = doc! {"sandbox_id": id};
    let events: Vec<Document> = store
        .sandbox_usage_events
        .find(filter.clone())
        .sort(doc! {"revision": 1})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    let captures = db
        .collection::<Document>(CAPTURES)
        .find(filter)
        .sort(doc! {"revision": 1})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    Accounting {
        state: read_state(&state).unwrap(),
        events: events.iter().map(|row| read_event(row).unwrap()).collect(),
        captures,
    }
}

pub(super) fn assert_interval(before: &Accounting, after: &Accounting, ended_at: u64) {
    assert_eq!(after.events.len(), before.events.len() + 1);
    assert_eq!(after.captures.len(), before.captures.len() + 1);
    assert_eq!(
        &after.events[..before.events.len()],
        before.events.as_slice()
    );
    assert_eq!(
        &after.captures[..before.captures.len()],
        before.captures.as_slice()
    );

    let event = after.events.last().unwrap();
    let capture = after.captures.last().unwrap();
    let started_at = before.state.last_observed_at;
    assert!(ended_at > started_at);
    assert_eq!((event.started_at, event.ended_at), (started_at, ended_at));
    assert_eq!(event.revision, before.state.revision + 1);
    assert_eq!(event.revision, after.state.revision);
    assert_eq!(capture.get_str("_id").unwrap(), event.transaction_id());
    let seconds = ended_at - started_at;
    let allocation = &before.state.allocation;
    assert_eq!(
        event.quantity,
        UsageTotals {
            uptime_seconds: if allocation.running { seconds } else { 0 },
            cpu_millis_seconds: seconds * u64::from(allocation.cpu_millis),
            memory_mib_seconds: seconds * u64::from(allocation.memory_mib),
            disk_gib_seconds: seconds * u64::from(allocation.disk_gib),
        },
    );
    assert_eq!(
        after.state.totals,
        before.state.totals.checked_add(&event.quantity).unwrap(),
    );
    assert_eq!(after.state.last_observed_at, ended_at);
}
