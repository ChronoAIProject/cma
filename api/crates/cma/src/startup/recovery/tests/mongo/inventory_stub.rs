//! Loopback provider for the 50,000-Sandbox readiness test.

use std::io;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use super::profile;
use mongodb::Database;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::watch,
    task::JoinSet,
};

const INVENTORY_BODY: &[u8] = br#"{"apiVersion":"v1","kind":"List","metadata":{},"items":[]}"#;
const MAX_REQUEST_HEADERS: usize = 16 * 1024;

pub(super) async fn serve(
    listener: TcpListener,
    held: watch::Receiver<bool>,
    observed: watch::Sender<u32>,
    db: Database,
) -> io::Result<()> {
    let first_flushed = Arc::new(AtomicBool::new(false));
    let mut requests = JoinSet::new();
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let (stream, _) = accepted?;
                requests.spawn(handle(stream, held.clone(), observed.clone(), db.clone(), first_flushed.clone()));
            }
            Some(completed) = requests.join_next(), if !requests.is_empty() => {
                completed.map_err(io::Error::other)??;
            }
        }
    }
}

async fn handle(
    stream: TcpStream,
    mut held: watch::Receiver<bool>,
    observed: watch::Sender<u32>,
    db: Database,
    first_flushed: Arc<AtomicBool>,
) -> io::Result<()> {
    let mut reader = BufReader::new(stream).take(MAX_REQUEST_HEADERS as u64);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).await? == 0 {
        return Ok(());
    }
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).await? == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "incomplete inventory request headers",
            ));
        }
        if header == "\r\n" {
            break;
        }
    }
    let mut request = request_line.split_ascii_whitespace();
    let watched = match (request.next(), request.next()) {
        (Some("GET"), Some(path)) if path.starts_with("/apis/") => path
            .split('?')
            .next()
            .is_some_and(|path| path.ends_with("/sandboxes")),
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected provider inventory request",
            ))
        }
    };
    if watched {
        observed.send_modify(|count| *count += 1);
        held.wait_for(|released| *released).await.map_err(|_| {
            io::Error::new(
                io::ErrorKind::BrokenPipe,
                "inventory release watcher closed",
            )
        })?;
    }

    let mut stream = reader.into_inner().into_inner();
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
        INVENTORY_BODY.len()
    );
    stream.write_all(response.as_bytes()).await?;
    stream.write_all(INVENTORY_BODY).await?;
    stream.flush().await?;
    if watched && !first_flushed.swap(true, Ordering::AcqRel) {
        profile::mark_inventory(&db, true)
            .await
            .map_err(|error| io::Error::other(error.to_string()))?;
    }
    stream.shutdown().await
}
