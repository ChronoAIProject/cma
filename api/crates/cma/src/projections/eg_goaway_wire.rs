//! Observe the server's final GOAWAY at the local connection-balancing boundary.
use std::{io, net::SocketAddr, time::Duration};

use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    net::{TcpListener, TcpStream},
    sync::oneshot,
    task::JoinHandle,
};

pub(super) const AGE: Duration = Duration::from_secs(2);

pub(super) struct Server {
    pub(super) address: SocketAddr,
    stop: oneshot::Sender<()>,
    task: JoinHandle<io::Result<()>>,
}

impl Server {
    pub(super) async fn start(app: axum::Router, age: Duration) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (stop, stopped) = oneshot::channel();
        let task = tokio::spawn(crate::http_serving::serve(listener, app, age, async {
            stopped.await.expect("stop owned AM");
        }));
        Self {
            address,
            stop,
            task,
        }
    }

    pub(super) async fn stop(self) {
        self.stop.send(()).unwrap();
        self.task.await.unwrap().unwrap();
    }
}

pub(super) struct Route {
    pub(super) address: SocketAddr,
    pub(super) goaway: oneshot::Receiver<u32>,
    pub(super) drop_old: oneshot::Sender<()>,
    pub(super) old_closed: oneshot::Receiver<()>,
    pub(super) task: JoinHandle<()>,
}

impl Route {
    pub(super) async fn start(first: SocketAddr, second: SocketAddr) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (goaway, observed) = oneshot::channel();
        let (drop_old, cut) = oneshot::channel();
        let (close, old_closed) = oneshot::channel();
        let task = tokio::spawn(async move {
            let (old, _) = listener.accept().await.unwrap();
            let old = async move {
                let upstream = TcpStream::connect(first).await.unwrap();
                tokio::select! {
                    result = forward_observed(old, upstream, goaway) => result.unwrap(),
                    result = cut => result.expect("explicit reply-loss signal"),
                }
                close.send(()).unwrap();
            };
            let new = async move {
                let (mut client, _) = listener.accept().await.unwrap();
                // A third connection would indicate an unexpected extra reconnect.
                drop(listener);
                let mut upstream = TcpStream::connect(second).await.unwrap();
                tokio::io::copy_bidirectional(&mut client, &mut upstream)
                    .await
                    .unwrap();
            };
            tokio::join!(old, new);
        });
        Self {
            address,
            goaway: observed,
            drop_old,
            old_closed,
            task,
        }
    }
}

async fn forward_observed(
    client: TcpStream,
    server: TcpStream,
    goaway: oneshot::Sender<u32>,
) -> io::Result<()> {
    let (mut client_rx, mut client_tx) = client.into_split();
    let (mut server_rx, mut server_tx) = server.into_split();
    let upstream = async {
        tokio::io::copy(&mut client_rx, &mut server_tx).await?;
        server_tx.shutdown().await
    };
    let downstream = async {
        let mut goaway = Some(goaway);
        loop {
            let mut header = [0; 9];
            if server_rx.read(&mut header[..1]).await? == 0 {
                return client_tx.shutdown().await;
            }
            server_rx.read_exact(&mut header[1..]).await?;
            let len = u32::from_be_bytes([0, header[0], header[1], header[2]]) as usize;
            let mut body = vec![0; len];
            server_rx.read_exact(&mut body).await?;
            client_tx.write_all(&header).await?;
            client_tx.write_all(&body).await?;
            if header[3] == 7 {
                let last = u32::from_be_bytes(body[..4].try_into().unwrap()) & 0x7fff_ffff;
                // The initial maximum-ID GOAWAY permits the PING round trip.
                // The subsequent GOAWAY fences streams above the actual last ID.
                if last < 0x7fff_ffff {
                    assert_eq!(u32::from_be_bytes(body[4..8].try_into().unwrap()), 0);
                    goaway
                        .take()
                        .expect("single final GOAWAY")
                        .send(last)
                        .unwrap();
                }
            }
        }
    };
    tokio::try_join!(upstream, downstream)?;
    Ok(())
}
