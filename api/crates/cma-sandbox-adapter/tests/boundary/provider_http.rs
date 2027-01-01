use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_adapter::{
    provider_client::OpenSandboxHttp,
    provider_client_policy::{
        cleanup_authority_allows, cleanup_delete_route, cleanup_preflight, CleanupDeleteRoute,
    },
    provider_model::{ProviderError, ProviderImage, ProviderSandboxRequest},
};
use sha2::{Digest, Sha256};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::JoinHandle,
};

async fn request(stream: &mut TcpStream) -> String {
    let mut received = Vec::new();
    let header_end = loop {
        let mut buffer = [0; 1024];
        let count = stream.read(&mut buffer).await.unwrap();
        assert!(count > 0);
        received.extend_from_slice(&buffer[..count]);
        if let Some(end) = received.windows(4).position(|window| window == b"\r\n\r\n") {
            break end + 4;
        }
    };
    let length = String::from_utf8_lossy(&received[..header_end])
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .map_or(0, |(_, value)| value.trim().parse::<usize>().unwrap());
    while received.len() < header_end + length {
        let mut buffer = [0; 1024];
        let count = stream.read(&mut buffer).await.unwrap();
        assert!(count > 0);
        received.extend_from_slice(&buffer[..count]);
    }
    String::from_utf8(received).unwrap()
}

async fn provider(replies: Vec<String>) -> (OpenSandboxHttp, JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        let mut requests = Vec::new();
        for reply in replies {
            let (mut stream, _) = listener.accept().await.unwrap();
            requests.push(request(&mut stream).await);
            stream.write_all(reply.as_bytes()).await.unwrap();
            stream.shutdown().await.unwrap();
        }
        requests
    });
    (
        OpenSandboxHttp::new(format!("http://{addr}/"), "fixture-key"),
        task,
    )
}

fn reply(status: u16, body: &str) -> String {
    format!(
        "HTTP/1.1 {status} Fixture\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

#[test]
fn provider_client_keeps_header_scope() {
    let client = OpenSandboxHttp::new("https://provider.example/", "fixture-key");
    assert_eq!(client.base_url(), "https://provider.example");
    assert_eq!(
        client.auth_header(),
        ("OPEN-SANDBOX-API-KEY", "fixture-key")
    );
}

#[tokio::test]
async fn provider_create_preserves_the_original_response_bytes() {
    let body = r#"{ "id": "runtime-one", "metadata": {}, "extra": 7 }"#;
    let (client, observed) = provider(vec![reply(202, body)]).await;
    let draft = ProviderSandboxRequest {
        funded_until: None,
        image: ProviderImage {
            uri: "image".into(),
        },
        entrypoint: Vec::new(),
        env: Default::default(),
        resource_limits: Default::default(),
        timeout: None,
        metadata: Default::default(),
        volumes: Vec::new(),
    };
    let (sandbox, digest) = client.create_receipted(&draft).await.unwrap();
    assert_eq!(sandbox.id, "runtime-one");
    assert_eq!(digest, format!("{:x}", Sha256::digest(body.as_bytes())));
    let sent = observed.await.unwrap();
    assert!(sent[0].starts_with("POST /v1/sandboxes HTTP/1.1"));
    assert!(sent[0]
        .to_ascii_lowercase()
        .contains("open-sandbox-api-key: fixture-key"));
}

#[tokio::test]
async fn provider_get_refuses_bad_status_and_oversize() {
    let (client, observed) = provider(vec![
        reply(302, r#"{ "id": "wrong" }"#),
        "HTTP/1.1 200 OK\r\nContent-Length: 4194305\r\nConnection: close\r\n\r\n".into(),
        reply(299, r#"{ "id": "runtime-one" }"#),
    ])
    .await;
    assert!(matches!(
        client.get("runtime-one").await,
        Err(ProviderError::Rejected { status: 302, .. })
    ));
    assert_eq!(
        client.get("runtime-one").await,
        Err(ProviderError::Malformed(
            "provider response exceeded the size limit".into()
        ))
    );
    assert_eq!(client.get("runtime-one").await.unwrap().id, "runtime-one");
    for request in observed.await.unwrap() {
        assert!(request.starts_with("GET /v1/sandboxes/runtime-one HTTP/1.1"));
    }
}

#[tokio::test]
async fn provider_endpoint_uses_the_published_proxy_path() {
    let (client, observed) =
        provider(vec![reply(200, r#"{"endpoint":"provider.example/proxy"}"#)]).await;
    let endpoint = client.endpoint("runtime-one", 3001).await.unwrap();
    assert_eq!(endpoint.endpoint, "provider.example/proxy");
    assert!(observed.await.unwrap()[0].starts_with(
        "GET /v1/sandboxes/runtime-one/endpoints/3001?use_server_proxy=true HTTP/1.1"
    ));
}

#[tokio::test]
async fn provider_listing_refuses_an_advertised_page_beyond_the_limit() {
    let more = r#"{"items":[],"pagination":{"pageSize":17,"hasNextPage":true}}"#;
    let (client, observed) = provider(vec![reply(200, more); 50]).await;
    assert_eq!(
        client.list().await,
        Err(ProviderError::Incomplete {
            pages: 50,
            page_size: 17
        })
    );
    for (index, request) in observed.await.unwrap().iter().enumerate() {
        assert!(request.starts_with(&format!(
            "GET /v1/sandboxes?page={}&pageSize=100 HTTP/1.1",
            index + 1
        )));
    }
}

#[tokio::test]
async fn provider_delete_uses_http_status_without_reading_success_bodies() {
    let (client, observed) = provider(vec![
        "HTTP/1.1 404 Not Found\r\nContent-Length: 4194305\r\nConnection: close\r\n\r\n".into(),
        "HTTP/1.1 299 Fixture\r\nContent-Length: 4194305\r\nConnection: close\r\n\r\n".into(),
        reply(403, "denied"),
    ])
    .await;
    let handle = RuntimeHandle("runtime-one".into());
    assert_eq!(client.delete_unfenced(&handle).await, Ok(()));
    assert_eq!(client.delete_unfenced(&handle).await, Ok(()));
    assert_eq!(
        client.delete_unfenced(&handle).await,
        Err(ProviderError::Rejected {
            status: 403,
            detail: "denied".into()
        })
    );
    for request in observed.await.unwrap() {
        assert!(request.starts_with("DELETE /v1/sandboxes/runtime-one HTTP/1.1"));
    }
}

#[tokio::test]
async fn provider_stream_body_keeps_the_exact_size_limit() {
    let head = r#"{"id":"runtime-one","metadata":{"data":""#;
    let tail = r#""}}"#;
    let size = 4 * 1024 * 1024;
    let exact = format!("{head}{}{tail}", "a".repeat(size - head.len() - tail.len()));
    assert_eq!(exact.len(), size);
    let chunked = format!(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{size:x}\r\n{exact}\r\n1\r\n \r\n0\r\n\r\n"
    );
    let (client, observed) = provider(vec![reply(200, &exact), chunked]).await;
    assert_eq!(client.get("runtime-one").await.unwrap().id, "runtime-one");
    assert_eq!(
        client.get("runtime-one").await,
        Err(ProviderError::Malformed(
            "provider response exceeded the size limit".into()
        ))
    );
    assert_eq!(observed.await.unwrap().len(), 2);
}

#[tokio::test]
async fn provider_rejection_preserves_the_first_300_unicode_scalars() {
    let exact = "é".repeat(300);
    let (client, observed) =
        provider(vec![reply(409, &exact), reply(409, &format!("{exact}あ"))]).await;
    assert_eq!(
        client.get("runtime-one").await,
        Err(ProviderError::Rejected {
            status: 409,
            detail: exact.clone()
        })
    );
    assert_eq!(
        client.get("runtime-one").await,
        Err(ProviderError::Rejected {
            status: 409,
            detail: format!("{exact}...")
        })
    );
    assert_eq!(observed.await.unwrap().len(), 2);
}

#[test]
fn cleanup_routes_keep_the_original_values() {
    assert_eq!(cleanup_preflight(Some(23), Some(9)), Some((23, 9)));
    assert_eq!(cleanup_preflight(None, Some(9)), None::<(u32, u32)>);
    assert_eq!(cleanup_preflight(Some(23), None), None::<(u32, u32)>);
    assert!(cleanup_authority_allows(None));
    assert!(cleanup_authority_allows(Some(true)));
    assert!(!cleanup_authority_allows(Some(false)));
    assert!(matches!(
        cleanup_delete_route(Some(17), 23),
        CleanupDeleteRoute::Fenced(17, 23)
    ));
    assert!(matches!(
        cleanup_delete_route(None::<u32>, 23),
        CleanupDeleteRoute::Unfenced(23)
    ));
}
