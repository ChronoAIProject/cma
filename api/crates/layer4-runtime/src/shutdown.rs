//! Process termination handling and bounded HTTP graceful drain.

const GRACEFUL_DRAIN_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(250);
const PID1_GRACEFUL_DRAIN_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(25);

pub(crate) struct ShutdownSignal {
    triggered: tokio::sync::watch::Receiver<bool>,
}

impl ShutdownSignal {
    pub(crate) fn install() -> Self {
        let (tx, rx) = tokio::sync::watch::channel(false);
        #[cfg(unix)]
        let mut terminate =
            match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
                Ok(signal) => Some(signal),
                Err(error) => {
                    tracing::warn!(%error, "could not install termination signal handler");
                    None
                }
            };
        tokio::spawn(async move {
            let interrupt = async {
                if let Err(error) = tokio::signal::ctrl_c().await {
                    tracing::warn!(%error, "could not install interrupt signal handler");
                    std::future::pending::<()>().await;
                }
            };
            #[cfg(unix)]
            let terminate = async move {
                match terminate.as_mut() {
                    Some(signal) => {
                        signal.recv().await;
                    }
                    None => std::future::pending::<()>().await,
                }
            };
            #[cfg(not(unix))]
            let terminate = std::future::pending::<()>();
            tokio::select! {
                () = interrupt => {}
                () = terminate => {}
            }
            let _ = tx.send(true);
        });
        Self { triggered: rx }
    }

    pub(crate) fn is_triggered(&self) -> bool {
        *self.triggered.borrow()
    }

    pub(crate) async fn wait(&mut self) {
        if *self.triggered.borrow() {
            return;
        }
        let _ = self.triggered.wait_for(|triggered| *triggered).await;
    }
}

pub(crate) async fn shutdown_desktop_if_not_pid1(supervisor: &crate::supervisor::Supervisor) {
    // As container PID 1, the kernel tears down the PID namespace immediately
    // on exit; avoid polling /proc for desktop shutdown on the critical path.
    if std::process::id() != 1 {
        supervisor.shutdown_desktop().await;
    }
}

pub(crate) async fn serve_with_bounded_drain(
    listener: tokio::net::TcpListener,
    router: axum::Router,
    supervisor: std::sync::Arc<crate::supervisor::Supervisor>,
    shutdown: ShutdownSignal,
) -> Result<(), String> {
    let drain_timeout = if std::process::id() == 1 {
        PID1_GRACEFUL_DRAIN_TIMEOUT
    } else {
        GRACEFUL_DRAIN_TIMEOUT
    };
    let result = serve_bounded(listener, router, shutdown, drain_timeout).await;
    shutdown_desktop_if_not_pid1(&supervisor).await;
    result
}

async fn serve_bounded(
    listener: tokio::net::TcpListener,
    router: axum::Router,
    mut shutdown: ShutdownSignal,
    drain_timeout: std::time::Duration,
) -> Result<(), String> {
    // Runtime WebSockets carry interactive desktop and conversation frames.
    // Flush small frames immediately instead of waiting for TCP coalescing.
    use axum::serve::ListenerExt as _;
    let listener = listener.tap_io(|stream| {
        if let Err(error) = stream.set_nodelay(true) {
            tracing::warn!(%error, "could not disable runtime TCP coalescing");
        }
    });
    let (draining_tx, draining_rx) = tokio::sync::oneshot::channel::<()>();
    let serve = async move {
        axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                shutdown.wait().await;
                let _ = draining_tx.send(());
            })
            .await
    };
    tokio::pin!(serve);
    let result = tokio::select! {
        biased;
        result = &mut serve => Some(result),
        draining = draining_rx => match draining {
            Ok(()) => match tokio::time::timeout(drain_timeout, &mut serve).await {
                Ok(result) => Some(result),
                Err(_) => {
                    tracing::info!("runtime supervisor graceful drain timed out");
                    None
                }
            },
            Err(_) => Some(serve.await),
        },
    };
    match result {
        Some(res) => res.map_err(|error| format!("serve runtime supervisor: {error}")),
        None => Ok(()),
    }
}
