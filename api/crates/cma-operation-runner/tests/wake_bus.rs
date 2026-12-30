use std::{
    future::pending,
    sync::{Arc, Mutex},
    time::Duration,
};

use cma_kit_redis::{AddressPart, WakeConfig, WakeEvent};
use cma_operation_runner::wake_bus::local_wake;
use tokio::{sync::mpsc, task::JoinSet, time::timeout};

#[test]
fn wake_follows_live_scope_and_refuses_draining_members() {
    let event = WakeEvent::Discovery(7);
    assert!(local_wake(event, true, &[3, 7, 8]));
    assert!(!local_wake(event, true, &[3, 8]));
    assert!(!local_wake(event, false, &[7]));
    assert!(local_wake(WakeEvent::Subscribed, true, &[7]));
    assert!(!local_wake(WakeEvent::Subscribed, false, &[7]));
    assert!(!local_wake(WakeEvent::Subscribed, true, &[]));
}

#[tokio::test]
#[ignore = "requires a separate Valkey endpoint in CMA_TEST_VALKEY_ROUTING_URL"]
async fn queued_hint_reaches_old_owner_after_takeover_without_waking_it() {
    let endpoint =
        std::env::var("CMA_TEST_VALKEY_ROUTING_URL").expect("disposable Valkey endpoint");
    let config = || WakeConfig::parse(&endpoint, "takeover").unwrap();
    let moved_shard = 7;
    let recipients = [
        AddressPart::parse("old-member").unwrap(),
        AddressPart::parse("new-member").unwrap(),
    ];
    let placement = Arc::new(Mutex::new([vec![3, moved_shard], vec![8]]));
    let (observations, mut received) = mpsc::channel(8);
    let mut tasks = JoinSet::new();

    for (member, recipient) in recipients.iter().enumerate() {
        let (_publisher, driver) = config().wake_pair(recipient.clone(), 16);
        let placement = placement.clone();
        let observations = observations.clone();
        tasks.spawn(async move {
            driver
                .run(
                    |event| {
                        let accepted = local_wake(event, true, &placement.lock().unwrap()[member]);
                        observations.try_send((member, event, accepted)).unwrap();
                    },
                    pending(),
                )
                .await;
        });
    }

    let mut subscribed = [false; 2];
    for _ in 0..2 {
        let (member, event, accepted) = timeout(Duration::from_secs(5), received.recv())
            .await
            .expect("both replicas must subscribe")
            .unwrap();
        assert_eq!(event, WakeEvent::Subscribed);
        assert!(accepted);
        subscribed[member] = true;
    }
    assert_eq!(subscribed, [true, true]);

    let sender = AddressPart::parse("sender").unwrap();
    let (publisher, driver) = config().wake_pair(sender, 16);
    publisher.offer(&recipients[0], moved_shard);
    *placement.lock().unwrap() = [vec![3], vec![moved_shard, 8]];
    publisher.offer(&recipients[1], moved_shard);
    tasks.spawn(driver.run(|_| {}, pending()));

    let mut decisions = [None; 2];
    for _ in 0..2 {
        let (member, event, accepted) = timeout(Duration::from_secs(5), received.recv())
            .await
            .expect("both hints must reach their addressed subscribers")
            .unwrap();
        assert_eq!(event, WakeEvent::Discovery(moved_shard));
        assert!(decisions[member].replace(accepted).is_none());
    }
    assert_eq!(decisions, [Some(false), Some(true)]);
    tasks.shutdown().await;
}
