//! Keep the external record services' CPU work separate from the gateway workers.
use super::fake_cma::FakeCma;
use tokio::sync::oneshot;

pub struct RecordsRuntime {
    stop: Option<oneshot::Sender<()>>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl RecordsRuntime {
    pub async fn start() -> (FakeCma, FakeCma, Self) {
        let (ready, started) = oneshot::channel();
        let (stop, stopped) = oneshot::channel();
        let worker = std::thread::Builder::new()
            .name("latency-record-services".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                    .unwrap();
                runtime.block_on(async move {
                    let channels = FakeCma::start(false).await;
                    let interactions = FakeCma::start(false).await;
                    if ready.send((channels, interactions)).is_ok() {
                        let _ = stopped.await;
                    }
                });
            })
            .unwrap();
        let (channels, interactions) = started.await.unwrap();
        (
            channels,
            interactions,
            Self {
                stop: Some(stop),
                worker: Some(worker),
            },
        )
    }
}

impl Drop for RecordsRuntime {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
