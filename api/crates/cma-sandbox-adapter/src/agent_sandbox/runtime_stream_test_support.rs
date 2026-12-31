pub type TeardownBarrierSlot =
    std::sync::Arc<std::sync::Mutex<Option<std::sync::Arc<TeardownBarrier>>>>;

pub struct TeardownBarrier {
    entered_tx: std::sync::Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    release_rx: std::sync::Mutex<Option<tokio::sync::oneshot::Receiver<()>>>,
}

pub struct TeardownControl {
    pub entered: tokio::sync::oneshot::Receiver<()>,
    pub release: tokio::sync::oneshot::Sender<()>,
}

impl TeardownBarrier {
    // formal: no decision — Pair the existing entry and release channels for a fixture.
    fn pair() -> (std::sync::Arc<Self>, TeardownControl) {
        let (entered_tx, entered) = tokio::sync::oneshot::channel();
        let (release, release_rx) = tokio::sync::oneshot::channel();
        (
            std::sync::Arc::new(Self {
                entered_tx: std::sync::Mutex::new(Some(entered_tx)),
                release_rx: std::sync::Mutex::new(Some(release_rx)),
            }),
            TeardownControl { entered, release },
        )
    }

    // formal: blocked — Signal and hold the test teardown at the original boundary. | Tokio oneshot and fixture lock | Take each endpoint once and release on signal or sender drop. | ephemeral_open_holds_physical_slot_until_stream_teardown_completes
    pub(super) async fn hold(&self) {
        if let Some(tx) = self
            .entered_tx
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            let _ = tx.send(());
        }
        let release = self
            .release_rx
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(release) = release {
            let _ = release.await;
        }
    }
}

// formal: no decision — Replace the fixture slot with its next one-use barrier.
pub fn arm_teardown_barrier(slot: &TeardownBarrierSlot) -> TeardownControl {
    let (barrier, control) = TeardownBarrier::pair();
    *slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(barrier);
    control
}
