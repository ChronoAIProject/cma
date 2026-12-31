use http::{Method, Request};

#[tokio::test]
async fn kube_census_keeps_raw_resource_and_verb_rules() {
    use cma_sandbox_adapter::kube_requests::{initialize, KubeRequestLayer};
    use metrics_exporter_prometheus::PrometheusBuilder;
    use std::convert::Infallible;
    use tower::{service_fn, Layer, ServiceExt};

    let recorder = PrometheusBuilder::new().build_recorder();
    let _local = metrics::set_default_local_recorder(&recorder);
    initialize();
    for (method, path) in [
        (
            Method::GET,
            "/proxy/apis/group/v1/namespaces/test/pods/name/log?watch=false",
        ),
        (
            Method::DELETE,
            "/prefix/api/v1/namespaces/test/pods?watch=true",
        ),
        (Method::GET, "/api/v1/po.ds"),
        (Method::GET, "/api/v1/PoDs"),
        (
            Method::GET,
            "/prefix/apis/group/api/v1/namespaces/test/pods",
        ),
        (Method::HEAD, "/api/v1/pods?watch=1"),
    ] {
        let transport = KubeRequestLayer.layer(service_fn(|_: Request<()>| async {
            Ok::<(), Infallible>(())
        }));
        transport
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .body(())
                    .unwrap(),
            )
            .await
            .unwrap();
    }
    let scrape = recorder.handle().render();
    for row in [
        "cma_kube_requests_total{verb=\"get\",resource=\"pods/log\",scope=\"namespace\"} 1",
        "cma_kube_requests_total{verb=\"deletecollection\",resource=\"pods\",scope=\"namespace\"} 1",
        "cma_kube_requests_total{verb=\"list\",resource=\"po.ds\",scope=\"cluster\"} 1",
        "cma_kube_requests_total{verb=\"list\",resource=\"other\",scope=\"cluster\"} 1",
        "cma_kube_requests_total{verb=\"get\",resource=\"v1/test\",scope=\"cluster\"} 1",
        "cma_kube_requests_total{verb=\"watch\",resource=\"pods\",scope=\"cluster\"} 1",
        "cma_kube_requests_total{verb=\"watch\",resource=\"networkpolicies\",scope=\"namespace\"} 0",
    ] {
        assert!(scrape.contains(row), "{row}\n{scrape}");
    }
}

#[test]
fn startup_series_preserve_resource_verb_scope_order() {
    use cma_sandbox_adapter::kube_request_fields::{kube_census_series, KUBE_CENSUS_SERIES};

    let mut index = 0;
    for resource in [
        "sandboxes",
        "sandboxclaims",
        "sandboxwarmpools",
        "sandboxtemplates",
        "networkpolicies",
        "pods",
        "persistentvolumeclaims",
    ] {
        for verb in ["list", "watch", "get", "delete"] {
            for scope in ["namespace", "cluster"] {
                assert_eq!(kube_census_series(index), Some((resource, verb, scope)));
                index += 1;
            }
        }
    }
    assert_eq!(index, KUBE_CENSUS_SERIES);
    assert_eq!(kube_census_series(index), None);
    assert_eq!(kube_census_series(usize::MAX), None);
}
