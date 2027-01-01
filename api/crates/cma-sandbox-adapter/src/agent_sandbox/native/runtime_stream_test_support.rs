use super::AgentSandboxClient;

pub(in crate::agent_sandbox::native) type TeardownBarrierSlot =
    std::sync::Arc<std::sync::Mutex<Option<std::sync::Arc<TeardownBarrier>>>>;

pub(crate) struct TeardownBarrier {
    entered_tx: std::sync::Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    release_rx: std::sync::Mutex<Option<tokio::sync::oneshot::Receiver<()>>>,
}

#[doc(hidden)]
pub struct TeardownControl {
    pub entered: tokio::sync::oneshot::Receiver<()>,
    pub release: tokio::sync::oneshot::Sender<()>,
}

impl TeardownBarrier {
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

impl AgentSandboxClient {
    #[doc(hidden)]
    // formal: no decision — Install the exact barrier for the next stream in the fixture.
    pub fn arm_next_stream_teardown_barrier(&self) -> TeardownControl {
        let (barrier, control) = TeardownBarrier::pair();
        *self
            ._stream_teardown_barrier
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(barrier);
        control
    }
}

impl AgentSandboxClient {
    pub(super) fn with_stream_teardown_fixture(
        &self,
        stream: super::RuntimeStream,
    ) -> super::RuntimeStream {
        let slot = self._stream_teardown_barrier.clone();
        stream.with_teardown_wait(move || {
            let barrier = slot
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()?;
            Some(async move { barrier.hold().await })
        })
    }
}
