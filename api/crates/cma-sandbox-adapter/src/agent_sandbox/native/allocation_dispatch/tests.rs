use std::{
    error::Error as StdError,
    io,
    net::SocketAddr,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

use crate::CreateDisposition;
use kube::api::ApiResource;
use serde_json::{json, Value};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::{oneshot, Mutex},
    time::timeout,
};

use super::*;
use crate::agent_sandbox::native::{allocation_rollback::tests::Journal, connection::standard_client};
use crate::create_allocation::{
    with_allocation_dispatch, AllocationDispatchJournal, CreateAllocation,
};

const TEST_LIMIT: Duration = Duration::from_secs(10);

fn fixture(
    address: SocketAddr,
    activate: Option<oneshot::Sender<TcpListener>>,
) -> (
    Api<DynamicObject>,
    DynamicObject,
    AllocationPost,
    Arc<AtomicUsize>,
) {
    let mut config = kube::Config::new(format!("http://{address}").parse().unwrap());
    config.connect_timeout = Some(Duration::from_millis(250));
    let transport = standard_client(config).unwrap();
    let attempts = Arc::new(AtomicUsize::new(0));
    let counted = attempts.clone();
    let activate = Arc::new(Mutex::new(activate));
    let service = tower::service_fn(move |request: http::Request<kube::client::Body>| {
        let transport = transport.clone();
        let counted = counted.clone();
        let activate = activate.clone();
        async move {
            if request.method() == http::Method::POST {
                counted.fetch_add(1, Ordering::Relaxed);
            }
            let response = transport.send(request).await;
            let activation = activate.lock().await.take();
            if let Some(listen) = activation {
                assert_eq!(
                    create_outcome::outcome(CreatePolicy::Allocation, &response),
                    CreateDisposition::NotSent
                );
                let error = response.as_ref().unwrap_err() as &(dyn StdError + 'static);
                assert!(
                    std::iter::successors(Some(error), |&cause| cause.source()).any(|cause| {
                        cause
                            .downcast_ref::<io::Error>()
                            .is_some_and(|error| error.kind() == io::ErrorKind::ConnectionRefused)
                    })
                );
                listen
                    .send(TcpListener::bind(address).await.unwrap())
                    .unwrap();
            }
            response
        }
    });
    let resource = ApiResource::erase::<k8s_openapi::api::core::v1::Pod>(&());
    let api = Api::namespaced_with(kube::Client::new(service, "fixture"), "fixture", &resource);
    let desired: DynamicObject = serde_json::from_value(json!({
        "apiVersion": "v1", "kind": "Pod",
        "metadata": {"namespace": "fixture", "name": "allocation"},
    }))
    .unwrap();
    let post = AllocationPost {
        allocation: CreateAllocation {
            sandbox_id: "fixture-sandbox".into(),
            allocation_id: "fixture-allocation".into(),
            originating_fence: 1,
            operation_id: "fixture-operation".into(),
            runtime_generation: 1,
        },
        scope: HomeVolumeScope::from_authority("fixture", &["fixture"]).unwrap(),
        namespace: "fixture".into(),
        resource: AllocationResource::Sandbox,
        name: desired.name_any(),
        request_digest: request_digest(&desired).unwrap(),
    };
    (api, desired, post, attempts)
}

async fn read_request(listener: &TcpListener, expected_line: &str) -> (TcpStream, Vec<u8>) {
    let (socket, _) = listener.accept().await.unwrap();
    let mut reader = BufReader::new(socket);
    let mut headers = reader.lines();
    assert_eq!(headers.next_line().await.unwrap().unwrap(), expected_line);
    let mut length = 0;
    while let Some(line) = headers.next_line().await.unwrap() {
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap();
            }
        }
    }
    let mut body = vec![0; length];
    headers.get_mut().read_exact(&mut body).await.unwrap();
    reader = headers.into_inner();
    (reader.into_inner(), body)
}

fn admitted_object(body: &[u8], expected_marker: &str) -> Value {
    let mut object: Value = serde_json::from_slice(body).unwrap();
    assert_eq!(
        object["metadata"]["annotations"][DISPATCH_ANNOTATION],
        expected_marker
    );
    object["metadata"]["uid"] = json!("fixture-uid");
    object["metadata"]["resourceVersion"] = json!("7");
    object
}

async fn respond(mut socket: TcpStream, object: &Value) {
    let body = object.to_string();
    socket.write_all(format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len(),
    ).as_bytes()).await.unwrap();
}

#[tokio::test]
async fn refused_connect_then_success_delivers_one_post_and_records_object() {
    let reservation = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = reservation.local_addr().unwrap();
    let (listen, server) = oneshot::channel::<TcpListener>();
    let (api, desired, post, attempts) = fixture(address, Some(listen));
    drop(reservation);
    let journal = Arc::new(Journal::default());
    let marker = cma_runtime_wire::provider_finality::provider_request_digest(&post).unwrap();
    let sending = with_allocation_dispatch(
        post.allocation.clone(),
        journal.clone(),
        create(&api, &desired, post.clone(), |_, _| Ok(())),
    );
    let serving = async {
        let listener = server.await.unwrap();
        let (socket, body) =
            read_request(&listener, "POST /api/v1/namespaces/fixture/pods? HTTP/1.1").await;
        respond(socket, &admitted_object(&body, &marker)).await;
    };
    let (result, ()) = timeout(TEST_LIMIT, async { tokio::join!(sending, serving) })
        .await
        .unwrap();
    assert_eq!(attempts.load(Ordering::Relaxed), 2);
    assert_eq!(result.unwrap().uid().as_deref(), Some("fixture-uid"));
    assert_eq!(
        journal.begin_post(&post).await.unwrap(),
        AllocationSend::Observe(Some(AllocationObject {
            uid: "fixture-uid".into(),
            resource_version: "7".into(),
        }))
    );
}

#[tokio::test]
async fn unanswered_post_is_observed_without_sending_a_second_post() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (api, desired, post, attempts) = fixture(listener.local_addr().unwrap(), None);
    let journal = Arc::new(Journal::default());
    let marker = cma_runtime_wire::provider_finality::provider_request_digest(&post).unwrap();
    let sending = with_allocation_dispatch(
        post.allocation.clone(),
        journal.clone(),
        create(&api, &desired, post.clone(), |_, _| Ok(())),
    );
    let serving = async {
        let (socket, body) =
            read_request(&listener, "POST /api/v1/namespaces/fixture/pods? HTTP/1.1").await;
        let object = admitted_object(&body, &marker);
        drop(socket);
        let (socket, body) = read_request(
            &listener,
            "GET /api/v1/namespaces/fixture/pods/allocation HTTP/1.1",
        )
        .await;
        assert!(body.is_empty());
        respond(socket, &object).await;
    };
    let (result, ()) = timeout(TEST_LIMIT, async { tokio::join!(sending, serving) })
        .await
        .unwrap();
    assert_eq!(attempts.load(Ordering::Relaxed), 1);
    assert_eq!(result.unwrap().uid().as_deref(), Some("fixture-uid"));
    assert_eq!(
        journal.begin_post(&post).await.unwrap(),
        AllocationSend::Observe(Some(AllocationObject {
            uid: "fixture-uid".into(),
            resource_version: "7".into(),
        }))
    );
}

#[tokio::test]
async fn three_refused_connects_close_the_exact_send_right() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (api, desired, post, attempts) = fixture(listener.local_addr().unwrap(), None);
    drop(listener);
    let journal = Arc::new(Journal::default());
    let sending = with_allocation_dispatch(
        post.allocation.clone(),
        journal.clone(),
        create(&api, &desired, post.clone(), |_, _| Ok(())),
    );
    let result = timeout(TEST_LIMIT, sending).await.unwrap();
    assert_eq!(attempts.load(Ordering::Relaxed), 3);
    assert!(matches!(result, Err(cma_sandbox_contract::error::AdapterError::Rejected(message))
        if message == "Create provider request was not sent after three attempts"));
    assert_eq!(
        journal.begin_post(&post).await.unwrap(),
        AllocationSend::Refused
    );
}

#[tokio::test]
async fn recorded_post_requires_the_original_sandbox_and_generation() {
    let (_api, desired, post, attempts) = fixture(([127, 0, 0, 1], 1).into(), None);

    with_allocation_dispatch(
        post.allocation.clone(),
        Arc::new(Journal::default()),
        async {
            let sandbox = post.allocation.sandbox_id.as_str();
            let generation = post.allocation.runtime_generation;
            assert_eq!(
                recorded_post(sandbox, generation, &post.scope, post.resource, &desired),
                Ok(Some(post.clone())),
            );

            for (sandbox, generation) in [("other-fixture", generation), (sandbox, generation + 1)] {
                assert_eq!(
                    recorded_post(sandbox, generation, &post.scope, post.resource, &desired),
                    Err(AdapterError::Rejected(
                        "provider POST belongs to another Create allocation".into(),
                    )),
                );
            }
        },
    )
    .await;
    assert_eq!(attempts.load(Ordering::Relaxed), 0);
}
