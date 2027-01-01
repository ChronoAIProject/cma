use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use cma_core_store::reconciliation_wait::{
    rules::{reconciliation_answer, ReconciliationAnswer, ReconciliationEnd},
    wait_for_reconciliation, wait_for_reconciliation_with_deadline,
};
use tokio::sync::{oneshot, Mutex, Semaphore};

/// The slots belong to the process, so these tests take turns.
static TURN: Mutex<()> = Mutex::const_new(());

#[tokio::test(start_paused = true)]
async fn a_late_reconciliation_is_refused_but_runs_to_its_end() {
    type End = ReconciliationEnd<u8, u16>;
    assert_eq!(
        reconciliation_answer(End::Finished(1)),
        ReconciliationAnswer::Result(1)
    );
    assert_eq!(
        reconciliation_answer(End::Stopped(2)),
        ReconciliationAnswer::Lost(2)
    );
    assert_eq!(
        reconciliation_answer(End::Late),
        ReconciliationAnswer::RunsOn
    );

    let _turn = TURN.lock().await;
    let second = Duration::from_secs(1);
    let finished = wait_for_reconciliation_with_deadline("read", second, async { 7 }).await;
    assert_eq!(finished, Ok(7));
    let stopped =
        wait_for_reconciliation_with_deadline("read", second, async { panic!("fixture") });
    let stopped: Result<(), String> = stopped.await;
    assert_eq!(
        stopped,
        Err("read task terminated before completion".into())
    );

    let (release, blocked) = oneshot::channel::<()>();
    let (done, ended) = oneshot::channel::<()>();
    let ran = Arc::new(AtomicBool::new(false));
    let mark = Arc::clone(&ran);
    let late = wait_for_reconciliation_with_deadline("read", 2 * second, async move {
        let _ = blocked.await;
        mark.store(true, Ordering::SeqCst);
        let _ = done.send(());
    });
    assert_eq!(
        late.await,
        Err("read exceeded its 2 second deadline".into())
    );
    assert!(!ran.load(Ordering::SeqCst));
    release.send(()).unwrap();
    ended.await.unwrap();
    assert!(ran.load(Ordering::SeqCst));
}

#[tokio::test(start_paused = true)]
async fn a_full_reconciliation_list_starts_no_other() {
    let _turn = TURN.lock().await;
    let gate = Arc::new(Semaphore::new(0));
    let started = Arc::new(Semaphore::new(0));
    let pending = |_| {
        let (gate, started) = (Arc::clone(&gate), Arc::clone(&started));
        tokio::spawn(wait_for_reconciliation("held", async move {
            started.add_permits(1);
            gate.acquire().await.unwrap().forget();
        }))
    };
    let held: Vec<_> = (0..16).map(pending).collect();
    started.acquire_many(16).await.unwrap().forget();
    let ran = Arc::new(AtomicBool::new(false));
    let mark = Arc::clone(&ran);
    let refused =
        wait_for_reconciliation("read", async move { mark.store(true, Ordering::SeqCst) });
    let full = "read cannot start while 16 prior reconciliations remain pending";
    assert_eq!(refused.await, Err(full.into()));
    assert!(!ran.load(Ordering::SeqCst));

    // A caller that waited 30 seconds gets its answer, but its task keeps the slot.
    for caller in held {
        assert_eq!(
            caller.await.unwrap(),
            Err("held exceeded its 30 second deadline".into())
        );
    }
    assert_eq!(
        wait_for_reconciliation("read", async {}).await,
        Err(full.into())
    );
    gate.add_permits(16);
    while wait_for_reconciliation("read", async {}).await.is_err() {
        tokio::task::yield_now().await;
    }
}
