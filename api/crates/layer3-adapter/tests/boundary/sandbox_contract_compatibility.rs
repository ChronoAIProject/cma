use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use cma_sandbox_contract::sandbox_metrics::MetricsExportError;
use layer3_adapter::{
    sandbox_metrics::{
        decode_export, decode_raw_export, selector, MetricsClient, MetricsTransport, RawSample,
        Sample, Selection, SourceMetric,
    },
    AdapterError,
};
use serde_json::json;

const SELECTOR: &str = concat!(
    r#"container_memory_working_set_bytes{cluster="fixture-cluster","#,
    r#"namespace="fixture-namespace",job="kubelet",metrics_path="/metrics/resource","#,
    r#"pod=~"^(?:fixture\\.pod|second-pod)$",container="runtime"}"#,
);

fn proxy_client(body: Vec<u8>, calls: Arc<AtomicUsize>) -> MetricsClient {
    let server = tower::service_fn(move |request: http::Request<kube::client::Body>| {
        let body = body.clone();
        let calls = calls.clone();
        async move {
            calls.fetch_add(1, Ordering::AcqRel);
            assert_eq!(request.method(), http::Method::GET);
            let path = request.uri().path();
            assert!(path.ends_with("/select/0/prometheus/api/v1/export"));
            let query = request.uri().query().unwrap();
            let pairs: Vec<_> = url::form_urlencoded::parse(query.as_bytes()).collect();
            assert_eq!(pairs.len(), 5);
            let params: BTreeMap<_, _> = pairs.into_iter().collect();
            assert_eq!(params["match[]"], SELECTOR);
            assert_eq!(params["start"], "1");
            assert_eq!(params["end"], "60");
            assert_eq!(params["deny_partial_response"], "1");
            assert_eq!(params["reduce_mem_usage"], "1");
            let response = http::Response::builder()
                .status(http::StatusCode::OK)
                .body(kube::client::Body::from(body))
                .unwrap();
            Ok::<_, Infallible>(response)
        }
    });
    let client = kube::Client::new(server, "monitoring");
    MetricsClient::new(MetricsTransport::KubernetesProxy(client))
}

#[tokio::test]
async fn metrics_errors_keep_the_adapter_variants_and_messages() {
    let refusal = AdapterError::Rejected("invalid bounded monitoring selection".into());
    let unavailable =
        AdapterError::Unavailable("monitoring response is incomplete, ambiguous or invalid".into());

    let from_selection = AdapterError::from(MetricsExportError::InvalidSelection);
    assert_eq!(from_selection, refusal);
    let selection_message = "runtime rejected request: invalid bounded monitoring selection";
    assert_eq!(refusal.to_string(), selection_message);
    let from_response = AdapterError::from(MetricsExportError::InvalidResponse);
    assert_eq!(from_response, unavailable);
    let response_message =
        "runtime unavailable: monitoring response is incomplete, ambiguous or invalid";
    assert_eq!(unavailable.to_string(), response_message);

    let mut selection = Selection {
        cluster: "fixture-cluster".into(),
        namespace: "fixture-namespace".into(),
        names: vec!["fixture.pod".into(), "second-pod".into()],
        metric: SourceMetric::WorkingSet,
        from: 1,
        to: 60,
    };
    assert_eq!(selection.validate(), Ok(()));

    let built_selector = selector(&selection);
    assert_eq!(built_selector, Ok(SELECTOR.to_owned()));

    let valid_row = json!({
        "metric": {
            "__name__": "container_memory_working_set_bytes",
            "cluster": "fixture-cluster",
            "namespace": "fixture-namespace",
            "pod": "fixture.pod",
            "container": "runtime",
            "job": "kubelet",
            "metrics_path": "/metrics/resource",
        },
        "timestamps": [1_500, 30_250],
        "values": [128.0, 256.5],
    });
    let valid_body = serde_json::to_vec(&valid_row).unwrap();
    let decoded = decode_export(&valid_body, &selection).unwrap();
    assert_eq!(decoded.len(), 1);
    assert_eq!(decoded[0].metric, SourceMetric::WorkingSet);
    assert_eq!(decoded[0].name, "fixture.pod");
    assert_eq!(decoded[0].labels["namespace"], "fixture-namespace");
    let expected_samples = [
        Sample {
            at: 1.5,
            value: Some(128.0),
        },
        Sample {
            at: 30.25,
            value: Some(256.5),
        },
    ];
    assert_eq!(decoded[0].samples.as_slice(), expected_samples.as_slice());

    let raw = decode_raw_export(&valid_body, &selection).unwrap();
    assert_eq!(raw.len(), 1);
    assert_eq!(raw[0].metric(), SourceMetric::WorkingSet);
    assert_eq!(raw[0].name(), "fixture.pod");
    assert_eq!(raw[0].label("pod"), Some("fixture.pod"));
    let expected_raw = [
        RawSample {
            timestamp_ms: 1_500,
            value: 128.0,
        },
        RawSample {
            timestamp_ms: 30_250,
            value: 256.5,
        },
    ];
    assert_eq!(raw[0].samples(), expected_raw.as_slice());

    let strict_success_calls = Arc::new(AtomicUsize::new(0));
    let strict = proxy_client(valid_body, strict_success_calls.clone())
        .export(&selection)
        .await;
    assert_eq!(strict, Ok(decoded));
    assert_eq!(strict_success_calls.load(Ordering::Acquire), 1);

    let make_row = |pod: &str, node: &str, timestamp_ms: u64, value: f64| {
        json!({
            "metric": {
                "__name__": "container_memory_working_set_bytes",
                "cluster": "fixture-cluster",
                "namespace": "fixture-namespace",
                "pod": pod,
                "node": node,
                "container": "runtime",
                "job": "kubelet",
                "metrics_path": "/metrics/resource",
            },
            "timestamps": [timestamp_ms],
            "values": [value],
        })
    };
    let ambiguous_a = make_row("fixture.pod", "node-a", 1_500, 128.0);
    let ambiguous_b = make_row("fixture.pod", "node-b", 2_500, 256.0);
    let healthy = make_row("second-pod", "node-a", 3_500, 64.0);
    let reporting_body = format!("{ambiguous_a}\n{ambiguous_b}\n{healthy}\n").into_bytes();

    let calls = Arc::new(AtomicUsize::new(0));
    let reporting = proxy_client(reporting_body.clone(), calls.clone())
        .export_reporting(&selection)
        .await
        .expect("reporting export should isolate ambiguous names");
    assert_eq!(calls.load(Ordering::Acquire), 1);
    let expected_ambiguous = BTreeSet::from([String::from("fixture.pod")]);
    assert_eq!(reporting.ambiguous_names, expected_ambiguous);
    assert_eq!(reporting.series.len(), 1);
    assert_eq!(reporting.series[0].metric, SourceMetric::WorkingSet);
    assert_eq!(reporting.series[0].name, "second-pod");
    assert_eq!(reporting.series[0].labels["node"], "node-a");
    let healthy_sample = [Sample {
        at: 3.5,
        value: Some(64.0),
    }];
    let reporting_samples = reporting.series[0].samples.as_slice();
    assert_eq!(reporting_samples, healthy_sample.as_slice());

    let ambiguous_export = decode_export(&reporting_body, &selection);
    assert_eq!(ambiguous_export, Err(unavailable.clone()));
    let strict_calls = Arc::new(AtomicUsize::new(0));
    let strict = proxy_client(reporting_body.clone(), strict_calls.clone())
        .export(&selection)
        .await;
    assert_eq!(strict, Err(unavailable.clone()));
    assert_eq!(strict_calls.load(Ordering::Acquire), 1);

    let raw_count = decode_raw_export(&reporting_body, &selection)
        .unwrap()
        .len();
    assert_eq!(raw_count, 3);

    let raw_calls = Arc::new(AtomicUsize::new(0));
    let raw = proxy_client(reporting_body, raw_calls.clone())
        .export_raw(&selection)
        .await
        .unwrap();
    assert_eq!(raw_calls.load(Ordering::Acquire), 1);
    assert!(raw.iter().all(|series| series.samples().len() == 1));
    let observed = raw
        .iter()
        .map(|series| (series.name(), series.label("node"), series.samples()[0]))
        .collect::<Vec<_>>();
    assert_eq!(
        observed,
        [
            (
                "fixture.pod",
                Some("node-a"),
                RawSample {
                    timestamp_ms: 1_500,
                    value: 128.0,
                },
            ),
            (
                "second-pod",
                Some("node-a"),
                RawSample {
                    timestamp_ms: 3_500,
                    value: 64.0,
                },
            ),
            (
                "fixture.pod",
                Some("node-b"),
                RawSample {
                    timestamp_ms: 2_500,
                    value: 256.0,
                },
            ),
        ]
    );

    let invalid_export = decode_export(b"invalid export", &selection);
    assert_eq!(invalid_export, Err(unavailable.clone()));
    let invalid_raw = decode_raw_export(b"invalid export", &selection);
    assert_eq!(invalid_raw, Err(unavailable.clone()));

    for (index, timestamp_ms) in [(0_usize, 999), (1, 60_001)] {
        let mut outside_range = valid_row.clone();
        outside_range["timestamps"][index] = json!(timestamp_ms);
        let outside_range = serde_json::to_vec(&outside_range).unwrap();
        assert_eq!(
            decode_export(&outside_range, &selection),
            Err(unavailable.clone())
        );
        assert_eq!(
            decode_raw_export(&outside_range, &selection),
            Err(unavailable.clone())
        );
        let calls = Arc::new(AtomicUsize::new(0));
        let reporting = proxy_client(outside_range, calls.clone())
            .export_reporting(&selection)
            .await;
        assert_eq!(reporting.err(), Some(unavailable.clone()));
        assert_eq!(calls.load(Ordering::Acquire), 1);
    }

    let invalid_calls = Arc::new(AtomicUsize::new(0));
    let invalid_client = proxy_client(b"invalid export".to_vec(), invalid_calls.clone());
    match invalid_client.export_reporting(&selection).await {
        Ok(_) => panic!("invalid reporting export must fail"),
        Err(error) => assert_eq!(error, unavailable),
    }
    assert_eq!(invalid_calls.load(Ordering::Acquire), 1);

    selection.names.clear();
    assert_eq!(selection.validate(), Err(refusal.clone()));
    assert_eq!(selector(&selection), Err(refusal.clone()));
    let rejected_export = decode_export(b"invalid export", &selection);
    assert_eq!(rejected_export, Err(refusal.clone()));
    let rejected_raw = decode_raw_export(b"invalid export", &selection);
    assert_eq!(rejected_raw, Err(refusal.clone()));

    let skipped_calls = Arc::new(AtomicUsize::new(0));
    let skipped_client = proxy_client(b"invalid export".to_vec(), skipped_calls.clone());
    match skipped_client.export_reporting(&selection).await {
        Ok(_) => panic!("invalid selection must fail reporting export"),
        Err(error) => assert_eq!(error, refusal),
    }
    assert_eq!(skipped_calls.load(Ordering::Acquire), 0);
}

#[tokio::test]
async fn monitoring_transport_proxy_preserves_status_and_header_policy() {
    let selection = Selection {
        cluster: "fixture-cluster".into(),
        namespace: "fixture-namespace".into(),
        names: vec!["fixture-pod".into()],
        metric: SourceMetric::WorkingSet,
        from: 1,
        to: 60,
    };
    for (status, expected) in [
        (199_u16, "bounded monitoring source unavailable"),
        (
            200,
            "monitoring response is incomplete, ambiguous or invalid",
        ),
        (
            299,
            "monitoring response is incomplete, ambiguous or invalid",
        ),
        (300, "bounded monitoring source unavailable"),
    ] {
        let server = tower::service_fn(
            move |_request: http::Request<kube::client::Body>| async move {
                Ok::<_, Infallible>(
                    http::Response::builder()
                        .status(status)
                    .header(http::header::CONTENT_LENGTH, "33554433")
                        .body(kube::client::Body::from(b"{".to_vec()))
                        .unwrap(),
                )
            },
        );
        let client = MetricsClient::new(MetricsTransport::KubernetesProxy(kube::Client::new(
            server,
            "monitoring",
        )));
        assert_eq!(
            client.export(&selection).await,
            Err(AdapterError::Unavailable(expected.into()))
        );
    }
}

#[test]
fn monitoring_transport_base_refusals_keep_the_adapter_diagnostics() {
    assert_eq!(
        MetricsClient::internal("http://monitor/select/1/prometheus/").err(),
        Some(AdapterError::Rejected(
            "monitoring URL must identify the fixed tenant 0 Prometheus base".into()
        )),
    );
    assert_eq!(
        MetricsClient::internal("not a URL").err(),
        Some(AdapterError::Unavailable(
            "bounded monitoring source unavailable".into()
        )),
    );
}
