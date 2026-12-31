use cma_sandbox_ops::worker::receiver_placement_rules::placement_loss_reason;

#[test]
fn placement_loss_reason_rule() {
    assert_eq!(
        placement_loss_reason(None),
        "placement expired or withdrawn"
    );
    assert_eq!(
        placement_loss_reason(Some(false)),
        "shard left the lease member"
    );
    assert_eq!(
        placement_loss_reason(Some(true)),
        "placement deadline passed or its watch closed"
    );
}

#[tokio::test(start_paused = true)]
async fn exact_expiry_refuses_before_the_effect_is_polled() {
    use cma_sandbox_ops::worker::receiver_placement::while_placed;
    use std::cell::Cell;
    use std::time::Duration;
    use tokio::time::{sleep_until, Instant};

    let started = Instant::now();
    let polled = Cell::new(false);
    let result = while_placed(|| Some(started), async {
        polled.set(true);
        7u8
    })
    .await;
    assert_eq!(result, None);
    assert!(!polled.get());
    let expiry = started + Duration::from_secs(1);
    let result = while_placed(|| Some(expiry), async {
        sleep_until(expiry).await;
        7u8
    })
    .await;
    assert_eq!(result, None);
    assert_eq!(Instant::now(), expiry);
}

#[tokio::test(start_paused = true)]
async fn revision_resamples_placement_and_stops_the_parked_effect() {
    use cma_sandbox_ops::worker::receiver_placement::while_held;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::sync::watch;
    use tokio::time::{sleep_until, Instant};

    let started = Instant::now();
    let (sender, mut revisions) = watch::channel(1);
    let deadline = Arc::new(Mutex::new(Some(started + Duration::from_secs(5))));
    let observed = Arc::clone(&deadline);
    let publish = tokio::spawn(async move {
        for (offset, deadline) in [(1, Some(started + Duration::from_secs(8))), (2, None)] {
            sleep_until(started + Duration::from_secs(offset)).await;
            *observed.lock().unwrap() = deadline;
            sender.send(offset + 1).unwrap();
        }
    });
    let result = while_held(&mut revisions, || *deadline.lock().unwrap(), async {
        sleep_until(started + Duration::from_secs(4)).await;
        7u8
    })
    .await;
    publish.await.unwrap();
    assert_eq!(result, None);
    assert_eq!(Instant::now(), started + Duration::from_secs(2));

    let (sender, mut revisions) = watch::channel(1);
    drop(sender);
    let result = while_held(
        &mut revisions,
        || Some(started + Duration::from_secs(5)),
        std::future::pending::<u8>(),
    )
    .await;
    assert_eq!(result, None);
}
