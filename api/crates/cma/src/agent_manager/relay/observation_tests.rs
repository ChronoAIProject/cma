use super::*;

impl Relay {
    pub(crate) fn observation_fixture_post_headers(
        &self,
        owner: &OwnershipToken,
        uri: &axum::http::Uri,
        headers: HeaderMap,
        body: &[u8],
    ) -> HeaderMap {
        self.authentication
            .signed_headers(
                &self.coordinator.instance_id,
                owner,
                &Method::POST,
                uri,
                headers,
                body,
            )
            .unwrap()
    }
}

#[test]
fn response_reads_and_concrete_submissions_use_only_the_documented_paths() {
    for path in [
        "/api/v2/responses/resp_one",
        "/api/v2/responses/resp_one/events",
        "/api/v2/responses/resp_one/output",
    ] {
        assert!(eligible(&Request::get(path).body(Body::empty()).unwrap()));
    }
    for path in [
        "/api/v2/responses/resp_one/events/extra",
        "/api/v2/responses/resp_one/cancel",
    ] {
        assert!(!eligible(&Request::get(path).body(Body::empty()).unwrap()));
    }
    let direct = Request::post("/api/v2/responses")
        .body(Body::empty())
        .unwrap();
    assert!(eligible(&direct));
    for body in [
        br#"{"conversation":"agt_one"}"#.as_slice(),
        br#"{"conversation":{"id":"agt_one"}}"#,
    ] {
        assert_eq!(agent(&direct, body).unwrap(), AgentId("agt_one".into()));
    }
    for body in [
        b"{}".as_slice(),
        b"malformed",
        br#"{"conversation":"invalid/id"}"#,
    ] {
        assert!(agent(&direct, body).is_err());
    }
    let alias = Request::post("/api/v2/agents/agt_one/responses")
        .body(Body::empty())
        .unwrap();
    assert!(eligible(&alias));
    assert_eq!(agent(&alias, b"{}").unwrap(), AgentId("agt_one".into()));
}
#[test]
fn observation_routes_bind_exact_agent_and_refuse_ambiguous_or_malformed_input() {
    for path in [
        "/api/v1/agui/events?thread_id=agt_one",
        "/api/v2/agents/agt_one/events",
    ] {
        let request = Request::get(path).body(Body::empty()).unwrap();
        assert!(eligible(&request));
        assert_eq!(agent(&request, &[]).unwrap(), AgentId("agt_one".into()));
    }
    for path in [
        "/api/v1/agui/events?thread_id=agt_one&thread_id=agt_two",
        "/api/v1/agui/events",
        "/api/v2/agents/invalid%2Fid/events",
    ] {
        let request = Request::get(path).body(Body::empty()).unwrap();
        assert!(agent(&request, &[]).is_err());
    }
    let post = Request::post("/api/v1/agui/run")
        .body(Body::empty())
        .unwrap();
    assert!(eligible(&post));
    assert_eq!(
        agent(&post, br#"{"threadId":"agt_one"}"#).unwrap(),
        AgentId("agt_one".into())
    );
    for body in [br#"{}"#.as_slice(), br#"{"threadId":9}"#, b"malformed"] {
        assert!(agent(&post, body).is_err());
    }
    assert!(!eligible(
        &Request::get("/api/v2/agents/agt_one/events/snapshot")
            .body(Body::empty())
            .unwrap()
    ));
    assert!(!eligible(
        &Request::post("/api/v2/agents/agt_one/events")
            .body(Body::empty())
            .unwrap()
    ));
}

#[test]
fn admission_port_preserves_public_stream_contract_labels() {
    use layer1_public::stream_telemetry::ContractKind;
    assert_eq!(
        stream_contract(admission::ContractKind::Agui)
            .kind()
            .label(),
        ContractKind::Agui.label()
    );
    assert_eq!(
        stream_contract(admission::ContractKind::ResponsesV2)
            .kind()
            .label(),
        ContractKind::ResponsesV2.label()
    );
}

#[tokio::test]
async fn admission_captures_the_outer_drain_before_polling_the_service() {
    use axum::body::{Body, Bytes};
    use futures_util::StreamExt as _;
    use tokio::sync::{watch, Semaphore};
    let (signal, receiver) = watch::channel(false);
    let permit = Arc::new(Semaphore::new(1)).acquire_owned().await.unwrap();
    let envelope =
        layer1_public::request_custody::scope_with_drain(Arc::new(permit), receiver, async {
            admission::acknowledge(layer1_public::request_custody::drain(), async {
                Response::builder()
                    .header("content-type", "text/event-stream")
                    .body(Body::from_stream(futures_util::stream::pending::<
                        std::io::Result<Bytes>,
                    >()))
                    .unwrap()
            })
        })
        .await;
    let mut stream = envelope.into_body().into_data_stream();
    assert!(!stream.next().await.unwrap().unwrap().is_empty());
    assert!(futures_util::poll!(stream.next()).is_pending());
    signal.send_replace(true);
    assert!(
        tokio::time::timeout(std::time::Duration::from_secs(1), stream.next())
            .await
            .unwrap()
            .is_none()
    );
}
