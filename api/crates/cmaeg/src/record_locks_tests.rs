use super::*;
use futures_util::{poll, FutureExt};
use std::task::Poll;

#[tokio::test]
async fn a_held_record_only_blocks_its_own_writers() {
    let locks = RecordLocks::default();
    let records: Vec<_> = (0..100)
        .map(|id| format!("00000000-0000-4000-8000-{id:012}"))
        .collect();
    let held = locks.lock(&records[0]).await;
    let mut same = Box::pin(locks.lock(&records[0]));
    assert!(poll!(&mut same).is_pending());
    let mut independent = 0;
    for record in &records[1..] {
        // Give each independent caller a fresh cooperative task budget.
        tokio::task::yield_now().await;
        if locks.lock(record).now_or_never().is_some() {
            independent += 1;
        }
    }
    assert_eq!(independent, 99, "other records acquiring a free store slot");
    drop(held);
    assert!(poll!(&mut same).is_ready());
}

#[tokio::test]
async fn capacity_and_cancelled_waiters_preserve_order_and_release_entries() {
    let locks = RecordLocks::default();
    let records: Vec<_> = (0..=MAX_ACTIVE).map(|i| i.to_string()).collect();
    let mut held = Vec::new();
    for record in &records[..MAX_ACTIVE] {
        tokio::task::yield_now().await;
        held.push(locks.lock(record).now_or_never().unwrap());
    }
    let next = &records[MAX_ACTIVE];
    let mut first = Box::pin(locks.lock(next));
    let mut second = Box::pin(locks.lock(next));
    assert!(poll!(&mut first).is_pending());
    assert!(poll!(&mut second).is_pending());
    drop(first);
    assert!(poll!(&mut second).is_pending());
    drop(held.pop());
    let Poll::Ready(guard) = poll!(&mut second) else {
        panic!("next writer must receive the free slot");
    };
    assert!(locks.lock(next).now_or_never().is_none());
    drop(guard);
    drop(held);
    assert!(locks.entries.lock().unwrap().is_empty());
    assert_eq!(locks.capacity.available_permits(), MAX_ACTIVE);
}
