//! Start a Gateway on its own ephemeral port behind a retained test origin.
use std::{io, net::SocketAddr, process::Stdio, time::Duration};
use tokio::{
    net::{TcpListener, TcpStream},
    process::{Child, Command},
    sync::{mpsc, oneshot},
    task::{JoinHandle, JoinSet},
};

#[path = "../../../cmaeg/tests/support/gateway_startup.rs"]
mod startup;

/// Keep the origin advertised by the fixture stable across Gateway restarts.
pub(crate) struct GatewayOrigin {
    address: SocketAddr,
    target: mpsc::Sender<(Option<SocketAddr>, oneshot::Sender<()>)>,
    task: JoinHandle<()>,
}

impl GatewayOrigin {
    pub(crate) async fn bind() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (target, mut changes) = mpsc::channel::<(Option<SocketAddr>, oneshot::Sender<()>)>(1);
        let task = tokio::spawn(async move {
            let mut connections = JoinSet::new();
            let mut current = None;
            loop {
                tokio::select! {
                    change = changes.recv() => {
                        let Some((address, applied)) = change else { break };
                        // Finish dropping every route to the old address before
                        // acknowledging its removal and allowing the old child to stop.
                        connections.shutdown().await;
                        current = address;
                        let _ = applied.send(());
                    }
                    Some(result) = connections.join_next() => result.unwrap(),
                    accepted = listener.accept() => {
                        let (mut incoming, _) = accepted.unwrap();
                        if let Some(target) = current {
                            connections.spawn(async move {
                                if let Ok(mut upstream) = TcpStream::connect(target).await {
                                    let _ = tokio::io::copy_bidirectional(&mut incoming, &mut upstream).await;
                                }
                            });
                        }
                    }
                }
            }
        });
        Self {
            address,
            target,
            task,
        }
    }

    pub(crate) fn url(&self) -> String {
        format!("http://{}", self.address)
    }

    async fn route_to(&self, address: Option<SocketAddr>) {
        let (applied, ready) = oneshot::channel();
        self.target.send((address, applied)).await.unwrap();
        ready.await.unwrap();
    }

    pub(crate) async fn spawn(&self, command: &mut Command) -> Child {
        let mut child = command
            .env("CMAEG_LISTEN", "127.0.0.1:0")
            .env("CMAEG_METRICS_LISTEN", "127.0.0.1:0")
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let (report, ready) = oneshot::channel();
        tokio::spawn(startup::collect(
            child.stdout.take().unwrap(),
            io::sink(),
            report,
        ));
        let addresses = startup::ready_endpoints(&mut child, ready, Duration::from_secs(10))
            .await
            .unwrap_or_else(|diagnostic| panic!("{diagnostic}"));
        self.route_to(Some(addresses.http)).await;
        child
    }

    pub(crate) async fn stop(&self, child: &mut Child) {
        self.route_to(None).await;
        child.kill().await.unwrap();
        child.wait().await.unwrap();
    }
}

impl Drop for GatewayOrigin {
    fn drop(&mut self) {
        self.task.abort();
    }
}
