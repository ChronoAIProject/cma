use cma_sandbox_adapter::monitoring_transport::{MetricsClient, MetricsTransportError};
use cma_sandbox_adapter::monitoring_transport_policy::{
    monitoring_chunk_fits, monitoring_response_allowed,
};

#[test]
fn monitoring_url_preserves_exact_parsed_components() {
    for base in [
        "http://monitor/select/0/prometheus/",
        "https://monitor:8481/select/0/prometheus/",
    ] {
        MetricsClient::internal(base).unwrap();
    }
    for base in [
        "ftp://monitor/select/0/prometheus/",
        "http://agent@monitor/select/0/prometheus/",
        "https://:secret@monitor/select/0/prometheus/",
        "https://monitor/select/1/prometheus/",
        "https://monitor/select/0/prometheus",
        "https://monitor/select/0/prometheus/?",
        "https://monitor/select/0/prometheus/#",
        "file:///select/0/prometheus/",
    ] {
        assert!(matches!(
            MetricsClient::internal(base),
            Err(MetricsTransportError::Rejected(
                "monitoring URL must identify the fixed tenant 0 Prometheus base"
            ))
        ));
    }
    assert!(matches!(
        MetricsClient::internal("not a URL"),
        Err(MetricsTransportError::Unavailable(
            "bounded monitoring source unavailable"
        ))
    ));
}

#[test]
fn monitoring_response_and_retained_body_keep_the_ceiling() {
    let max = 32 * 1024 * 1024;
    assert!(!monitoring_response_allowed(199, None));
    assert!(monitoring_response_allowed(200, Some(max)));
    assert!(monitoring_response_allowed(299, None));
    assert!(!monitoring_response_allowed(300, None));
    assert!(!monitoring_response_allowed(200, Some(max + 1)));
    assert!(monitoring_chunk_fits(max as usize - 1, 1));
    assert!(monitoring_chunk_fits(max as usize, 0));
    assert!(!monitoring_chunk_fits(max as usize, 1));
    assert!(!monitoring_chunk_fits(usize::MAX, 1));
}

#[tokio::test]
async fn monitoring_exports_share_the_wire_status_and_decoder_boundary() {
    use cma_sandbox_adapter::monitoring_transport::MetricsTransport;
    use cma_sandbox_contract::sandbox_metrics::{MetricsExportError, Selection, SourceMetric};
    use std::convert::Infallible;

    let selection = Selection {
        cluster: "fixture-cluster",
        namespace: "fixture-namespace",
        names: &["fixture-pod".into()],
        metric: SourceMetric::WorkingSet,
        from: 1,
        to: 60,
    };
    let unavailable = MetricsTransportError::Unavailable("bounded monitoring source unavailable");
    let malformed = MetricsTransportError::Decode(MetricsExportError::InvalidResponse);
    for (status, expected) in [
        (199_u16, unavailable),
        (200, malformed),
        (299, malformed),
        (300, unavailable),
    ] {
        let server = tower::service_fn(
            move |request: http::Request<kube::client::Body>| async move {
                assert_eq!(request.method(), http::Method::GET);
                assert!(request.uri().path().ends_with("/prometheus/api/v1/export"));
                Ok::<_, Infallible>(
                    http::Response::builder()
                        .status(status)
                        .header(http::header::CONTENT_LENGTH, "33554433")
                        .body(kube::client::Body::from(b"{".to_vec()))
                        .unwrap(),
                )
            },
        );
        let transport = MetricsTransport::KubernetesProxy(kube::Client::new(server, "monitoring"));
        let client = MetricsClient::new(transport);
        assert_eq!(client.export(&selection).await.map(|_| ()), Err(expected));
        assert_eq!(
            client.export_reporting(&selection).await.map(|_| ()),
            Err(expected)
        );
        assert_eq!(
            client.export_raw(&selection).await.map(|_| ()),
            Err(expected)
        );
    }
}
