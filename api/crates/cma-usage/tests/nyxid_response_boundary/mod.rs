use cma_usage::{
    allocated_transport_rules::Cursor,
    nyxid_pagination_rules::{nyxid_continuation, nyxid_page_matches},
    nyxid_response_rules::*,
};

#[test]
fn nyxid_response_requires_the_original_method_route_and_provider_code() {
    use NyxIdResponseBody as Body;
    use NyxIdResponseStart as Start;

    assert!(matches!(nyxid_response_start(404, true), Start::Absent));
    assert!(matches!(nyxid_response_start(404, false), Start::ReadBody));
    assert!(matches!(nyxid_response_start(401, true), Start::Unauthorized));
    assert!(matches!(nyxid_response_start(403, false), Start::Forbidden));
    assert!(matches!(nyxid_response_start(409, false), Start::ReadConflictBody));
    assert!(matches!(nyxid_response_start(429, false), Start::RateLimited));
    assert!(matches!(nyxid_response_start(500, true), Start::Unavailable));

    for (get, path) in [(true, ["usage-receipts", "fixture"]), (false, ["usage-cursors", "fixture"])] {
        assert!(matches!(
            nyxid_response_body(409, get, &path, Some("conflict")),
            Body::Conflict
        ));
    }
    assert!(matches!(
        nyxid_response_body(409, true, &["usage-cursors", "fixture"], Some("conflict")),
        Body::CursorChanged
    ));
    assert!(matches!(
        nyxid_response_body(409, false, &["usage-completeness"], Some("statement_predecessor_missing")),
        Body::Prerequisite
    ));
    assert!(matches!(nyxid_response_body(201, true, &[], None), Body::Invalid));
    assert!(matches!(nyxid_response_body(201, false, &[], None), Body::Accepted));

    for status in ["pending", "validated", "superseded", "rejected"] {
        assert!(nyxid_completeness_status(Some(status)));
    }
    assert!(!nyxid_completeness_status(Some("accepted")));
    assert!(!nyxid_completeness_status(None));
}

#[test]
fn nyxid_response_keeps_the_exact_body_limits_and_retry_precedence() {
    assert!(!nyxid_request_body(0));
    assert!(nyxid_request_body(512 * 1024));
    assert!(!nyxid_request_body(512 * 1024 + 1));
    assert!(nyxid_response_chunk(512 * 1024 - 1, 1));
    assert!(!nyxid_response_chunk(512 * 1024 - 1, 2));
    assert!(!nyxid_response_chunk(usize::MAX, 1));
    assert_eq!(nyxid_retry_after(Some(7), Some(99)), 7);
    assert_eq!(nyxid_retry_after(None, Some(0)), 1);
    assert_eq!(nyxid_retry_after(None, Some(u64::MAX)), 3600);
    assert_eq!(nyxid_retry_after(None, None), 30);
}

#[test]
fn nyxid_pagination_rejects_a_later_repeat_or_a_changed_retained_head() {
    let mut tokens: Vec<_> = (1..=7).map(|number| number.to_string()).collect();
    assert!(!nyxid_continuation(&tokens, "5"));
    assert!(nyxid_continuation(&tokens, "8"));
    tokens.push("8".into());
    assert!(!nyxid_continuation(&tokens, "9"));

    let first = Cursor {
        stream_id: "stream".into(),
        contiguous_sequence: "7".into(),
        validated_sequence: "5".into(),
        highest_sequence: "12".into(),
        head_digest: Some("latest".into()),
        validated_head_digest: Some("verified".into()),
        missing_ranges: Vec::new(),
    };
    let mut next = first.clone();
    assert!(nyxid_page_matches(&first, &next));
    next.validated_head_digest = None;
    assert!(!nyxid_page_matches(&first, &next));
    assert!(nyxid_page_matches(&next, &next));
}

#[cfg(feature = "reporting")]
#[tokio::test]
async fn retry_after_is_bounded_redirects_are_refused_and_response_bytes_are_limited() {
    use cma_usage::{
        allocated_transport::{Receipt, TransportError},
        export_transport::UsageTransport,
        nyxid_http::{NyxIdUsageTransport, UsageTokens},
    };
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    struct Tokens;
    #[async_trait::async_trait]
    impl UsageTokens for Tokens {
        type Token = &'static str;

        async fn token(&self) -> Result<Self::Token, TransportError> {
            Ok("fixture-token")
        }
        async fn rejected(&self, _: &Self::Token) -> Result<Option<Self::Token>, TransportError> {
            Ok(None)
        }
        fn bearer(token: &Self::Token) -> &str {
            token
        }
    }

    async fn fetch(
        status: &str,
        headers: &str,
        body: Vec<u8>,
    ) -> Result<Option<Receipt>, TransportError> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = reqwest::Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let reply = format!(
            "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            drop(listener);
            let mut request = Vec::new();
            while !request.windows(4).any(|end| end == b"\r\n\r\n") {
                assert_ne!(socket.read_buf(&mut request).await.unwrap(), 0);
            }
            assert!(request.starts_with(b"GET /usage-receipts/fixture HTTP/1.1\r\n"));
            socket.write_all(reply.as_bytes()).await.unwrap();
            let _ = socket.write_all(&body).await;
        });
        let transport = NyxIdUsageTransport::with_tokens(url, Tokens).unwrap();
        let result = transport.receipt("fixture").await;
        tokio::time::timeout(std::time::Duration::from_secs(5), server)
            .await
            .expect("fixture server should finish after the request")
            .unwrap();
        result
    }

    assert_eq!(
        fetch("429 Too Many Requests", "Retry-After: 86400\r\n", vec![]).await,
        Err(TransportError::RateLimited(3600))
    );
    assert_eq!(
        fetch("302 Found", "Location: /another-route\r\n", vec![]).await,
        Err(TransportError::Invalid)
    );
    assert_eq!(
        fetch("200 OK", "", vec![b'x'; 512 * 1024 + 1]).await,
        Err(TransportError::Invalid)
    );
}
