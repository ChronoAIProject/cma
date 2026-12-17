use super::{member, pod, reflected_client, AgentSandboxClient, RuntimeHandle, HANDLE, NAME};
use bytes::Bytes;
use futures_util::{stream, StreamExt};
use http::{Request, Response};
use http_body_util::StreamBody;
use hyper::body::Frame;
use kube::{client::Body, Client};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    convert::Infallible,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::time::{sleep_until, Instant};

struct Reply {
    headers_ms: u64,
    status: u16,
    frames: Vec<(u64, Value)>,
    eof: bool,
}

fn watch(frames: Vec<(u64, Value)>) -> Reply {
    Reply {
        headers_ms: 0,
        status: 200,
        frames,
        eof: false,
    }
}

fn added(obj: Value) -> Value {
    json!({"type":"ADDED","object":obj})
}
fn bookmark() -> Value {
    json!({"type":"BOOKMARK","object":{"apiVersion":"v1","kind":"Pod",
        "metadata":{"resourceVersion":"21","annotations":{"k8s.io/initial-events-end":"true"}}}})
}
fn gone() -> Value {
    json!({"apiVersion":"v1","kind":"Status","code":410,"reason":"Expired","status":"Failure"})
}

#[derive(Default)]
struct Calls {
    member: Vec<String>,
    pod: Vec<String>,
    member_frame_ms: Vec<u64>,
}

fn fixture(members: Vec<Reply>, pods: Vec<Reply>) -> (AgentSandboxClient, Arc<Mutex<Calls>>) {
    let mut members = VecDeque::from(members);
    let mut pods = VecDeque::from(pods);
    let calls = Arc::new(Mutex::new(Calls::default()));
    let recorded = calls.clone();
    let start = Instant::now();
    let service = tower::service_fn(move |req: Request<Body>| {
        let uri = req.uri();
        assert_eq!(req.method(), http::Method::GET);
        let query = uri.query().unwrap();
        assert!(
            query.contains("watch=true")
                && query.contains(&format!("fieldSelector=metadata.name%3D{NAME}"))
        );
        let mut calls = recorded.lock().unwrap();
        let is_member = uri.path().ends_with("/sandboxes");
        let reply = if is_member {
            calls.member.push(query.to_owned());
            members.pop_front().expect("unexpected member request")
        } else {
            assert!(uri.path().ends_with("/pods"));
            calls.pod.push(query.to_owned());
            pods.pop_front().expect("unexpected Pod request")
        };
        let reads = recorded.clone();
        async move {
            sleep_until(start + Duration::from_millis(reply.headers_ms)).await;
            let frames = stream::iter(reply.frames).then(move |(ms, event)| {
                let calls = reads.clone();
                async move {
                    sleep_until(start + Duration::from_millis(ms)).await;
                    if is_member {
                        calls
                            .lock()
                            .unwrap()
                            .member_frame_ms
                            .push(start.elapsed().as_millis() as u64);
                    }
                    Ok::<_, Infallible>(Frame::data(Bytes::from(format!("{event}\n"))))
                }
            });
            let tail = if reply.eof {
                stream::empty().boxed()
            } else {
                stream::pending().boxed()
            };
            Ok::<_, Infallible>(
                Response::builder()
                    .status(reply.status)
                    .body(StreamBody::new(frames.chain(tail)))
                    .unwrap(),
            )
        }
    });
    (reflected_client(Client::new(service, "test")), calls)
}

fn pending_member() -> Value {
    let mut obj = member("member-uid");
    obj["status"]["conditions"][0]["status"] = json!("False");
    added(obj)
}

fn replacement() -> Value {
    let mut obj = pod(0);
    obj["metadata"]["uid"] = json!("replacement");
    added(obj)
}

#[tokio::test(start_paused = true)]
async fn sibling_updates_are_consumed_once_while_reconnect_headers_are_pending() {
    let mut frames = vec![(1, pending_member())];
    for at in 10..40 {
        frames.push((at, bookmark()));
    }
    frames.push((60, added(member("member-uid"))));
    let first = Reply {
        eof: true,
        ..watch(vec![(1, added(pod(0))), (3, bookmark())])
    };
    let next = Reply {
        headers_ms: 88_054,
        ..watch(vec![(88_056, replacement())])
    };
    let (client, calls) = fixture(vec![watch(frames)], vec![first, next]);
    let start = Instant::now();
    let got = client
        .wait_ready(&RuntimeHandle(HANDLE.into()), Duration::from_secs(90))
        .await
        .unwrap();
    let calls = calls.lock().unwrap();
    assert_eq!(
        calls.member_frame_ms.last(),
        Some(&60),
        "sibling frame must be consumed while reconnect opens"
    );
    assert_eq!(got.pod_uid, "replacement");
    assert_eq!(start.elapsed(), Duration::from_millis(88_056));
    assert_eq!((calls.member.len(), calls.pod.len()), (1, 2));
    assert!(calls.pod[1].contains("resourceVersion=21"));
}

#[tokio::test(start_paused = true)]
async fn relist_waits_for_a_fresh_owned_pod_after_early_eof_or_expiration() {
    for early_eof in [true, false] {
        let mut frames = vec![(1, added(pod(0)))];
        if !early_eof {
            frames.extend([
                (2, bookmark()),
                (3, json!({"type":"ERROR","object":gone()})),
            ]);
        }
        let first = Reply {
            eof: early_eof,
            ..watch(frames)
        };
        let mut foreign = pod(0);
        foreign["metadata"]["ownerReferences"][0]["uid"] = json!("foreign");
        let (client, calls) = fixture(
            vec![watch(vec![
                (1, pending_member()),
                (75, added(member("member-uid"))),
            ])],
            vec![
                first,
                watch(vec![(100, added(foreign)), (120, replacement())]),
            ],
        );
        let start = Instant::now();
        let got = client
            .wait_ready(&RuntimeHandle(HANDLE.into()), Duration::from_secs(1))
            .await
            .unwrap();
        assert_eq!(
            got.pod_uid, "replacement",
            "old or foreign Pod supplied a binding"
        );
        assert_eq!(start.elapsed(), Duration::from_millis(120));
        let calls = calls.lock().unwrap();
        assert_eq!((calls.member.len(), calls.pod.len()), (1, 2));
        assert!(calls.pod[1].split('&').any(|v| v == "resourceVersion="));
    }
}

#[tokio::test(start_paused = true)]
async fn bare_http_gone_discards_the_expired_cursor() {
    let first = Reply {
        eof: true,
        ..watch(vec![(1, pending_member()), (2, bookmark())])
    };
    let expired = Reply {
        status: 410,
        eof: true,
        ..watch(vec![(3, gone())])
    };
    let (client, calls) = fixture(
        vec![
            first,
            expired,
            watch(vec![(6, added(member("member-uid")))]),
        ],
        vec![watch(vec![(1, added(pod(0)))])],
    );
    let start = Instant::now();
    client
        .wait_ready(&RuntimeHandle(HANDLE.into()), Duration::from_secs(1))
        .await
        .unwrap();
    let calls = calls.lock().unwrap();
    assert_eq!((calls.member.len(), calls.pod.len()), (3, 1));
    assert!(calls.member[1].contains("resourceVersion=21"));
    assert!(
        calls.member[2].split('&').any(|v| v == "resourceVersion="),
        "expired cursor reused"
    );
    assert_eq!(start.elapsed(), Duration::from_millis(6));
}

#[tokio::test(start_paused = true)]
async fn peer_backoff_and_caller_deadline_do_not_delay_or_repeat_member_observation() {
    for external in [true, false] {
        let transient = json!({"type":"ERROR","object":{"apiVersion":"v1","kind":"Status","code":503,"reason":"ServiceUnavailable","status":"Failure"}});
        let (client, calls) = fixture(
            vec![watch(vec![
                (10, pending_member()),
                (30, bookmark()),
                (65, pending_member()),
            ])],
            vec![
                watch(vec![(1, transient)]),
                Reply {
                    headers_ms: 88_054,
                    ..watch(vec![])
                },
            ],
        );
        let handle = RuntimeHandle(HANDLE.into());
        let (outer, inner) = if external {
            (75, 180_000)
        } else {
            (180_000, 75)
        };
        let start = Instant::now();
        let result = tokio::time::timeout(
            Duration::from_millis(outer),
            client.wait_ready(&handle, Duration::from_millis(inner)),
        )
        .await;
        if external {
            assert!(result.is_err());
        } else {
            assert!(result
                .unwrap()
                .unwrap_err()
                .to_string()
                .contains("Sandbox readiness is still pending"));
        }
        assert_eq!(start.elapsed(), Duration::from_millis(75));
        tokio::time::advance(Duration::from_secs(180)).await;
        let calls = calls.lock().unwrap();
        assert_eq!(
            calls.member_frame_ms,
            [10, 30, 65],
            "sibling blocked during peer backoff or reconnect"
        );
        assert_eq!((calls.member.len(), calls.pod.len()), (1, 2));
    }
}
