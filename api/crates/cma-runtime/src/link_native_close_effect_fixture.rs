#![cfg(target_os = "linux")]

use super::super::{router, Supervisor};
use axum::body::{to_bytes, Body};
use axum::extract::{ConnectInfo, Request, State};
use axum::middleware::{from_fn_with_state, Next};
use axum::response::Response;
use cma_runtime_wire::owner_protocol::{TransportOwner, OWNER_HEADER};
use cma_runtime_wire::wire::v4::{ControlRequest, ControlResponse, MutationProvenance};
use std::net::SocketAddr;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, Notify};

const AGENT: &str = "agent-1";
const STOP_FENCE: u64 = 7;

struct Observations {
    supervisor: Arc<Supervisor>,
    bridge: Arc<crate::bridge::Bridge>,
    provenance: MutationProvenance,
    ordinary_peer: OnceLock<SocketAddr>,
    close_peer: OnceLock<SocketAddr>,
    events: mpsc::UnboundedSender<String>,
    release: Notify,
}

fn event(stage: &str) -> String {
    let micros = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_micros();
    format!("{stage} {micros}\n")
}

async fn observe(
    State(observations): State<Arc<Observations>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
    next: Next,
) -> Response {
    if request.uri().path() != "/runtime/control" {
        return next.run(request).await;
    }
    let (parts, body) = request.into_parts();
    let bytes = to_bytes(body, 4096).await.unwrap();
    let frame: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let request = Request::from_parts(parts, Body::from(bytes));
    match frame["t"].as_str() {
        Some("resources") => {
            observations
                .ordinary_peer
                .set(peer)
                .expect("one ordinary request");
            let response = next.run(request).await;
            assert!(response.status().is_success());
            assert!(!observations.bridge.is_ended());
            observations.events.send(event("held")).unwrap();
            observations.release.notified().await;
            response
        }
        Some("stop_agent") => {
            let ControlRequest::StopAgent(frame) = serde_json::from_value(frame).unwrap() else {
                unreachable!("Stop wire tag already checked");
            };
            assert_ne!(*observations.ordinary_peer.get().unwrap(), peer);
            observations
                .close_peer
                .set(peer)
                .expect("one strict Stop wire request");
            let owner =
                TransportOwner::from_header(request.headers()[OWNER_HEADER].to_str().unwrap())
                    .unwrap();
            assert_eq!(owner.agent_id, AGENT);
            assert_eq!(owner.epoch, frame.authority_fence);
            assert_eq!(frame.provenance.as_ref(), Some(&observations.provenance));
            assert_eq!(frame.request.slot.as_str(), AGENT);
            assert!(!observations.bridge.is_ended());
            observations.events.send(event("wire")).unwrap();
            let response = next.run(request).await;
            assert!(observations.bridge.is_ended());
            assert!(observations.supervisor.bridge(AGENT).await.is_none());
            let (parts, body) = response.into_parts();
            let bytes = to_bytes(body, 4096).await.unwrap();
            let ControlResponse::StopAgent(receipt) = serde_json::from_slice(&bytes).unwrap()
            else {
                panic!("expected strict Stop receipt");
            };
            assert_eq!(receipt.authority_fence, frame.authority_fence);
            assert_eq!(receipt.receipt.rt_op_id, frame.request.rt_op_id);
            assert_eq!(receipt.receipt.slot.as_str(), AGENT);
            assert_eq!(receipt.receipt.live_processes, 0);
            observations.events.send(event("effect")).unwrap();
            Response::from_parts(parts, Body::from(bytes))
        }
        _ => next.run(request).await,
    }
}

async fn exchange_observations() {
    let target = std::env::var("CMA_NATIVE_CLOSE_COORDINATION").unwrap();
    let target: SocketAddr = target.parse().unwrap();
    assert!(target.ip().is_loopback());
    let mut stream = BufReader::new(TcpStream::connect(target).await.unwrap());
    let fixture = Supervisor::bootstrapped_slot_fixture().await;
    let supervisor = fixture.supervisor.clone();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    stream
        .get_mut()
        .write_all(format!("{}\n", listener.local_addr().unwrap()).as_bytes())
        .await
        .unwrap();
    let mut token = String::new();
    assert_ne!(stream.read_line(&mut token).await.unwrap(), 0);
    let authentication =
        crate::control_auth::ControlAuth::from_token(token.trim_end().to_owned()).unwrap();
    let provenance = fixture.provenance(STOP_FENCE);
    let mut identity = serde_json::to_vec(&provenance).unwrap();
    identity.push(b'\n');
    stream.get_mut().write_all(&identity).await.unwrap();
    let (events, mut event_stream) = mpsc::unbounded_channel();
    let observations = Arc::new(Observations {
        bridge: supervisor.bridge(AGENT).await.unwrap(),
        provenance,
        supervisor: Arc::clone(&supervisor),
        ordinary_peer: OnceLock::new(),
        close_peer: OnceLock::new(),
        release: Notify::new(),
        events,
    });
    let app = router(supervisor)
        .layer(from_fn_with_state(observations.clone(), observe))
        .layer(from_fn_with_state(
            authentication,
            crate::control_auth::authenticate,
        ));
    let runtime = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    );
    let protocol = async {
        for expected in ["held", "wire", "effect"] {
            let event = event_stream.recv().await.unwrap();
            assert_eq!(event.split_whitespace().next(), Some(expected));
            stream.get_mut().write_all(event.as_bytes()).await.unwrap();
        }
        let mut command = String::new();
        stream.read_line(&mut command).await.unwrap();
        assert_eq!(command, "release\n");
        observations.release.notify_one();
        command.clear();
        stream.read_line(&mut command).await.unwrap();
        assert_eq!(command, "verify\n");
        assert!(observations.bridge.is_ended());
        assert!(observations.supervisor.bridge(AGENT).await.is_none());
        stream
            .get_mut()
            .write_all(event("closed").as_bytes())
            .await
            .unwrap();
    };
    tokio::select! {
        result = runtime => panic!("runtime fixture stopped: {result:?}"),
        () = protocol => {}
    }
}

#[tokio::test]
#[ignore = "receiver subprocess for the Layer 3 native strict Stop control"]
async fn runtime_receiver() {
    tokio::time::timeout(Duration::from_secs(15), exchange_observations())
        .await
        .expect("bounded close effect receiver");
}
