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

const MAX_REQUEST_HEADERS: usize = 16 * 1024;
const DISCOVERY: &str = "/apis/extensions.agents.x-k8s.io/v1beta1";
const TEMPLATES: &str =
    "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/fixture/sandboxtemplates";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Stage {
    Waiting,
    Discovery,
    Template,
}

pub(in crate::startup::recovery) fn provider_response(path: &str) -> serde_json::Value {
    use serde_json::json;

    let resource = |name: &str, kind: &str| {
        json!({
            "name": name, "singularName": kind.to_ascii_lowercase(),
            "kind": kind, "namespaced": true, "verbs": ["get", "list", "watch"]
        })
    };
    let resources = match path {
        "/version" => {
            return json!({
                "major": "1", "minor": "31", "gitVersion": "v1.31.0-fixture",
                "gitCommit": "fixture", "gitTreeState": "clean", "buildDate": "2026-01-01T00:00:00Z",
                "goVersion": "go1.23.0", "compiler": "gc", "platform": "linux/amd64"
            })
        }
        "/apis/agents.x-k8s.io/v1beta1" => vec![resource("sandboxes", "Sandbox")],
        DISCOVERY => vec![
            resource("sandboxclaims", "SandboxClaim"),
            resource("sandboxwarmpools", "SandboxWarmPool"),
            resource("sandboxtemplates", "SandboxTemplate"),
        ],
        _ => {
            return json!({
                "apiVersion": "v1", "kind": "List", "metadata": {"resourceVersion": "1"}, "items": []
            })
        }
    };
    json!({
        "apiVersion": "v1", "kind": "APIResourceList",
        "groupVersion": path.trim_start_matches("/apis/"), "resources": resources
    })
}

pub(super) async fn serve(
    listener: TcpListener,
    held: watch::Receiver<bool>,
    observed: watch::Sender<Stage>,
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
    observed: watch::Sender<Stage>,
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
    let method = request.next();
    let path = request
        .next()
        .and_then(|p| p.split('?').next())
        .unwrap_or_default();
    match (method, path) {
        (Some("POST"), TEMPLATES) => {
            // No template publication can settle while readiness is sampled.
            observed.send_replace(Stage::Template);
            return std::future::pending().await;
        }
        (Some("GET"), path) if path.ends_with("/sandboxes") || path.ends_with("/sandboxclaims") => {
            return Err(io::Error::other(
                "unexpected fleet inventory during native recovery",
            ));
        }
        (Some("GET"), path) if path.starts_with("/apis/") || path == "/version" => {}
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected provider inventory request",
            ))
        }
    };
    if path == DISCOVERY {
        observed.send_replace(Stage::Discovery);
        held.wait_for(|released| *released).await.map_err(|_| {
            io::Error::new(
                io::ErrorKind::BrokenPipe,
                "inventory release watcher closed",
            )
        })?;
    }

    let mut stream = reader.into_inner().into_inner();
    let body = serde_json::to_vec(&provider_response(path))?;
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    stream.write_all(response.as_bytes()).await?;
    stream.write_all(&body).await?;
    stream.flush().await?;
    if path == DISCOVERY && !first_flushed.swap(true, Ordering::AcqRel) {
        profile::mark_inventory(&db, true)
            .await
            .map_err(|error| io::Error::other(error.to_string()))?;
    }
    stream.shutdown().await
}
