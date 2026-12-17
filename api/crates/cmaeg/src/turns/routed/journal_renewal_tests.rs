use crate::{
    replicas::{
        config::{LEASE, RENEW},
        partition::PartitionLease,
    },
    turns::routed::test_support::{supported, Setup},
};
use std::{sync::atomic::Ordering, time::Duration};

#[tokio::test]
async fn partition_renewal_due_only_after_the_renew_interval() {
    let setup = Setup::new(supported()).await;
    let journal = setup.journal();
    let mut lease = journal
        .claim(&setup.plan, setup.target(), "worker")
        .await
        .unwrap();
    tokio::time::pause();
    let partition = PartitionLease::fixture();
    // The wall-clock snapshot must not override the captured monotonic deadline.
    lease.state.ownership.until = (journal.clock)() + LEASE.as_secs() as i64;
    lease.partition = Some(partition);
    assert!(
        !journal.renewal_due(&lease),
        "a fresh partition needs no renewal"
    );
    tokio::time::advance(RENEW - Duration::from_nanos(1)).await;
    assert!(!journal.renewal_due(&lease));
    tokio::time::advance(Duration::from_nanos(1)).await;
    assert!(journal.renewal_due(&lease));
    tokio::time::advance(Duration::from_secs(20)).await;
    assert!(journal.renewal_due(&lease));
}

#[tokio::test]
async fn non_partition_renewal_due_keeps_the_twenty_second_threshold() {
    let setup = Setup::new(supported()).await;
    let journal = setup.journal();
    let lease = journal
        .claim(&setup.plan, setup.target(), "worker")
        .await
        .unwrap();
    assert!(lease.partition.is_none());
    assert!(!journal.renewal_due(&lease));
    setup.server.memory.clock.fetch_add(9, Ordering::SeqCst);
    assert!(!journal.renewal_due(&lease));
    setup.server.memory.clock.fetch_add(1, Ordering::SeqCst);
    assert!(journal.renewal_due(&lease));
}
