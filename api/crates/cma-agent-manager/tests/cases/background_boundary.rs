use cma_agent_manager::background::{BackgroundBudget, BackgroundWork};
use std::{future::pending, time::Duration};
use tokio::{sync::oneshot, time::Instant};

#[tokio::test(start_paused = true)]
async fn foreground_allows_one_shared_chain_and_deferral_cannot_be_woken_early() {
    let budget = BackgroundBudget::with_concurrency(3);
    let _reservation = budget.reserve(1).unwrap();
    let _foreground = budget.foreground();
    let first = BackgroundWork::new(
        budget.clone(),
        "first",
        Duration::from_secs(5),
        Duration::from_secs(30),
    );
    let second = BackgroundWork::new(
        budget,
        "second",
        Duration::from_secs(5),
        Duration::from_secs(30),
    );
    let (started, in_progress) = oneshot::channel();
    let (finish, release) = oneshot::channel();
    let active = tokio::spawn({
        let first = first.clone();
        async move {
            first
                .run(|| async {
                    started.send(()).unwrap();
                    release.await.unwrap();
                    Ok(7)
                })
                .await
        }
    });
    in_progress.await.unwrap();
    assert!(!first.wake_idle());
    assert_eq!(
        first
            .run(|| async { panic!("active sweep started twice") })
            .await
            .unwrap(),
        None::<()>,
    );
    let before = Instant::now();
    assert_eq!(
        second
            .run(|| async { panic!("foreground allowed a second shared chain") })
            .await
            .unwrap(),
        None::<()>,
    );
    let deferred = second.next_run_at();
    assert!(
        (Duration::from_millis(188)..=Duration::from_millis(250)).contains(&(deferred - before))
    );
    assert!(!second.wake_idle());
    assert_eq!(second.next_run_at(), deferred);

    finish.send(()).unwrap();
    assert_eq!(active.await.unwrap().unwrap(), Some(7));
    assert!(first.next_run_at() > Instant::now());
    assert!(first.wake_idle());
    assert_eq!(first.next_run_at(), Instant::now());
    assert_eq!(first.run(|| async { Ok(9) }).await.unwrap(), Some(9));
}

#[tokio::test(start_paused = true)]
async fn yielded_and_timed_out_attempts_keep_distinct_waits_and_remain_pending() {
    let work = BackgroundWork::new(
        BackgroundBudget::new(),
        "resumable",
        Duration::from_secs(1),
        Duration::from_secs(30),
    );

    let yielded = Instant::now();
    assert_eq!(
        work.run_resumable(|| async { Ok(false) }).await.unwrap(),
        Some(false)
    );
    assert!((Duration::from_millis(188)..=Duration::from_millis(250))
        .contains(&(work.next_run_at() - yielded)));
    assert!(!work.wake_idle());

    let timed_out = work.run(|| pending::<Result<(), _>>()).await.unwrap_err();
    assert!(timed_out
        .to_string()
        .contains("resumable background deadline exceeded"));
    assert!((Duration::from_millis(1500)..=Duration::from_secs(2))
        .contains(&(work.next_run_at() - Instant::now())));
    assert!(!work.wake_idle());
}
