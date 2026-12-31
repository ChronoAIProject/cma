use std::{future::Future, sync::mpsc};
use tokio::{
    task::{spawn_blocking, JoinHandle},
    time::{advance, Duration, Instant},
};

pub(crate) struct OwnerClock {
    release: mpsc::Sender<()>,
    task: JoinHandle<Result<(), mpsc::RecvError>>,
}

impl OwnerClock {
    pub(crate) fn pause() -> Self {
        // A live blocking task inhibits Tokio's automatic clock advancement
        // while the fixture waits on the network or a subprocess.
        let (release, held) = mpsc::channel();
        let task = spawn_blocking(move || held.recv());
        tokio::time::pause();
        Self { release, task }
    }

    pub(crate) async fn resume(self) {
        tokio::time::resume();
        drop(self.release);
        assert_eq!(self.task.await.unwrap(), Err(mpsc::RecvError));
    }

    pub(crate) async fn while_renewing<T, R: Future<Output = ()>>(
        &self,
        lease_ms: u64,
        challenge_started: Instant,
        mut confirm: impl FnMut() -> R,
        work: impl Future<Output = T>,
    ) -> T {
        let interval = Duration::from_millis(lease_ms / 3);
        let mut renewal_at = challenge_started + interval;
        tokio::pin!(work);
        loop {
            let step = (renewal_at - Instant::now()).min(Duration::from_millis(10));
            if !step.is_zero() {
                tokio::select! {
                    result = &mut work => return result,
                    () = wall_sleep(step) => advance(step).await,
                }
                continue;
            }
            let renewal = confirm();
            tokio::pin!(renewal);
            tokio::select! {
                () = &mut renewal => renewal_at = Instant::now() + interval,
                result = &mut work => {
                    renewal.await;
                    return result;
                }
            }
        }
    }
}

pub(crate) async fn wall_timeout<T>(limit: Duration, work: impl Future<Output = T>) -> Option<T> {
    let (_cancel, cancelled) = mpsc::channel::<()>();
    let alarm = spawn_blocking(move || cancelled.recv_timeout(limit));
    tokio::select! {
        result = work => Some(result),
        alarm = alarm => {
            assert_eq!(alarm.unwrap(), Err(mpsc::RecvTimeoutError::Timeout));
            None
        }
    }
}

pub(crate) async fn wall_sleep(duration: Duration) {
    spawn_blocking(move || std::thread::sleep(duration))
        .await
        .unwrap();
}
