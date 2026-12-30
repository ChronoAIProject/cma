use cma_platform::model_catalogue::http::{fetch, CatalogueFetchError, MAX_BYTES};
use std::time::Duration;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    task::JoinHandle,
};

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap()
}

async fn peer(response: Vec<u8>) -> (reqwest::Url, JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut stream = BufReader::new(stream);
        let mut request = String::new();
        loop {
            let mut line = String::new();
            assert_ne!(stream.read_line(&mut line).await.unwrap(), 0);
            request.push_str(&line);
            if line == "\r\n" {
                break;
            }
        }
        stream.get_mut().write_all(&response).await.unwrap();
        request
    });
    (
        reqwest::Url::parse(&format!("http://{address}/tenant")).unwrap(),
        server,
    )
}

#[tokio::test]
async fn catalogue_fetch_preserves_request_path_and_headers() {
    let (origin, server) =
        peer(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n[]".to_vec()).await;
    assert_eq!(
        fetch(&client(), &origin, "fixture/catalogue", "fixture-bearer").await,
        Ok(Vec::from(b"[]"))
    );
    let request = server.await.unwrap();
    let mut lines = request.lines();
    assert_eq!(
        lines.next(),
        Some("GET /tenant/api/v1/proxy/s/fixture%2Fcatalogue/models HTTP/1.1")
    );
    let headers: Vec<_> = lines.filter_map(|line| line.split_once(": ")).collect();
    assert!(headers.iter().any(|(name, value)| {
        name.eq_ignore_ascii_case("authorization") && *value == "Bearer fixture-bearer"
    }));
    assert!(headers
        .iter()
        .any(|(name, value)| name.eq_ignore_ascii_case("accept") && *value == "application/json"));
}

#[tokio::test]
async fn catalogue_fetch_preserves_exact_http_status() {
    for (status, reason) in [(201, "Created"), (302, "Found"), (429, "Too Many Requests")] {
        let response = format!(
            "HTTP/1.1 {status} {reason}\r\nLocation: /elsewhere\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        let (origin, server) = peer(response.into_bytes()).await;
        assert_eq!(
            fetch(&client(), &origin, "fixture", "fixture-bearer").await,
            Err(CatalogueFetchError::Status(status))
        );
        server.await.unwrap();
    }
    let invalid_origin = reqwest::Url::parse("mailto:fixture@example.invalid").unwrap();
    assert_eq!(
        fetch(&client(), &invalid_origin, "fixture", "fixture-bearer").await,
        Err(CatalogueFetchError::InvalidOrigin)
    );
}

#[tokio::test]
async fn catalogue_fetch_enforces_advertised_and_streamed_bounds() {
    let header = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        MAX_BYTES + 1
    );
    let (origin, server) = peer(header.into_bytes()).await;
    assert_eq!(
        fetch(&client(), &origin, "fixture", "fixture-bearer").await,
        Err(CatalogueFetchError::ResponseTooLarge)
    );
    server.await.unwrap();

    let mut last_allowed = format!(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{MAX_BYTES:x}\r\n"
    )
    .into_bytes();
    last_allowed.extend(std::iter::repeat_n(b'x', MAX_BYTES));
    let mut first_refused = last_allowed.clone();
    first_refused.extend_from_slice(b"\r\n1\r\nx\r\n0\r\n\r\n");
    last_allowed.extend_from_slice(b"\r\n0\r\n\r\n");

    let (origin, server) = peer(last_allowed).await;
    let body = fetch(&client(), &origin, "fixture", "fixture-bearer")
        .await
        .unwrap();
    assert_eq!(body, vec![b'x'; MAX_BYTES]);
    server.await.unwrap();

    let (origin, server) = peer(first_refused).await;
    assert_eq!(
        fetch(&client(), &origin, "fixture", "fixture-bearer").await,
        Err(CatalogueFetchError::ResponseTooLarge)
    );
    server.await.unwrap();
}

#[tokio::test]
async fn catalogue_fetch_reports_a_truncated_body() {
    let (origin, server) =
        peer(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nabc".to_vec())
            .await;
    assert_eq!(
        fetch(&client(), &origin, "fixture", "fixture-bearer").await,
        Err(CatalogueFetchError::ResponseBody)
    );
    server.await.unwrap();
}
