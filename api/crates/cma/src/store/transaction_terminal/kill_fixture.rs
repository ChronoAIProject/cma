//! Local MongoDB replies for cleanup tests. The real driver sends every kill.
use mongodb::{
    bson::{doc, Document},
    options::ClientOptions,
};
use std::{future::Future, sync::Arc};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

pub(crate) async fn options<F, Reply>(reply: F) -> ClientOptions
where
    F: Fn() -> Reply + Send + Sync + 'static,
    Reply: Future<Output = Document> + Send + 'static,
{
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let address = listener.local_addr().unwrap();
    let reply = Arc::new(reply);
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            tokio::spawn(serve(socket, Arc::clone(&reply)));
        }
    });
    ClientOptions::parse(format!("mongodb://{address}/"))
        .await
        .unwrap()
}

async fn serve<F, Reply>(mut socket: TcpStream, reply: Arc<F>)
where
    F: Fn() -> Reply + Send + Sync + 'static,
    Reply: Future<Output = Document> + Send + 'static,
{
    let mut header = [0_u8; 16];
    while socket.read_exact(&mut header).await.is_ok() {
        let length = i32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
        let mut body = vec![0; length - header.len()];
        socket.read_exact(&mut body).await.unwrap();
        let command = Document::from_reader(&body[5..]).unwrap();
        let name = command.keys().next().unwrap();
        let answer = match name.as_str() {
            "hello" | "ismaster" | "isMaster" => doc! {
                "ok": 1, "isWritablePrimary": true, "ismaster": true, "msg": "isdbgrid",
                "logicalSessionTimeoutMinutes": 30_i32, "minWireVersion": 0, "maxWireVersion": 25,
                "maxBsonObjectSize": 16_777_216, "maxMessageSizeBytes": 48_000_000,
                "maxWriteBatchSize": 100_000,
            },
            "killSessions" => {
                assert_eq!(command.get_array("killSessions").unwrap().len(), 1);
                reply().await
            }
            "endSessions" => doc! {"ok": 1},
            _ => panic!("unexpected fixture command {name}"),
        };
        let bson = mongodb::bson::serialize_to_vec(&answer).unwrap();
        let mut message = Vec::new();
        message.extend_from_slice(&(21 + bson.len() as i32).to_le_bytes());
        message.extend_from_slice(&1_i32.to_le_bytes());
        message.extend_from_slice(&header[4..8]);
        message.extend_from_slice(&2013_i32.to_le_bytes());
        message.extend_from_slice(&[0; 5]);
        message.extend_from_slice(&bson);
        if socket.write_all(&message).await.is_err() {
            return;
        }
    }
}

pub(crate) async fn refused() -> ClientOptions {
    options(|| async {
        doc! {"ok": 0, "code": 13_i32, "codeName": "Unauthorized", "errmsg": "refused"}
    })
    .await
}

/// Keep the server reply in flight until the test releases all stalled requests.
pub(crate) async fn stalled(
    capacity: usize,
    started: Arc<std::sync::atomic::AtomicUsize>,
    ready: Arc<tokio::sync::Notify>,
    release: tokio::sync::watch::Receiver<bool>,
) -> ClientOptions {
    use std::sync::atomic::Ordering;
    options(move || {
        let started = Arc::clone(&started);
        let ready = Arc::clone(&ready);
        let mut release = release.clone();
        async move {
            if started.fetch_add(1, Ordering::SeqCst) + 1 == capacity {
                ready.notify_one();
            }
            release.wait_for(|&released| released).await.unwrap();
            doc! {"ok": 1}
        }
    })
    .await
}
