use std::convert::Infallible;

use http::{Method, Request, Uri};
use metrics_exporter_prometheus::PrometheusBuilder;
use tower::{service_fn, Layer, ServiceExt};

use super::{classify, initialize, KubeRequestLayer};

fn class(method: Method, uri: &str) -> (&'static str, String, &'static str) {
    classify(&method, &uri.parse::<Uri>().unwrap())
}

#[test]
fn requests_classify_by_logical_verb_canonical_resource_and_scope() {
    let pools = "/apis/agents.x-k8s.io/v1alpha1/namespaces/cma/sandboxwarmpools";
    for (method, uri, expected) in [
        (Method::GET, pools, ("list", "sandboxwarmpools", "namespace")),
        (
            Method::GET,
            "/apis/agents.x-k8s.io/v1alpha1/namespaces/cma/sandboxwarmpools?labelSelector=a%3Db&watch=true&resourceVersion=7",
            ("watch", "sandboxwarmpools", "namespace"),
        ),
        (
            Method::GET,
            "/apis/agents.x-k8s.io/v1alpha1/namespaces/cma/sandboxwarmpools/pool-a",
            ("get", "sandboxwarmpools", "namespace"),
        ),
        (
            Method::DELETE,
            "/apis/agents.x-k8s.io/v1alpha1/namespaces/cma/sandboxtemplates/tpl-a",
            ("delete", "sandboxtemplates", "namespace"),
        ),
        (
            Method::DELETE,
            "/api/v1/namespaces/cma/pods",
            ("deletecollection", "pods", "namespace"),
        ),
        (
            Method::GET,
            "/apis/agents.x-k8s.io/v1alpha1/sandboxes?limit=100",
            ("list", "sandboxes", "cluster"),
        ),
        (
            Method::GET,
            "/api/v1/namespaces/cma/pods/pod-a/log?container=x",
            ("get", "pods/log", "namespace"),
        ),
        (
            Method::PATCH,
            "/apis/agents.x-k8s.io/v1alpha1/namespaces/cma/sandboxes/sb/status",
            ("patch", "sandboxes/status", "namespace"),
        ),
        (
            Method::POST,
            "/apis/extensions.agents.x-k8s.io/v1alpha1/namespaces/cma/sandboxclaims",
            ("create", "sandboxclaims", "namespace"),
        ),
        (Method::GET, "/api/v1/namespaces", ("list", "namespaces", "cluster")),
        (Method::GET, "/api/v1/namespaces/cma", ("get", "namespaces", "cluster")),
        (
            Method::GET,
            "https://203.0.113.9/k8s/clusters/c-1/api/v1/namespaces/cma/persistentvolumeclaims/home-a",
            ("get", "persistentvolumeclaims", "namespace"),
        ),
        (Method::GET, "/apis", ("get", "discovery", "cluster")),
        (Method::GET, "/version", ("get", "discovery", "cluster")),
        (Method::GET, "/api/v1/namespaces/cma/Pods", ("list", "other", "namespace")),
    ] {
        let (verb, resource, scope) = class(method.clone(), uri);
        assert_eq!(
            (verb, resource.as_str(), scope),
            expected,
            "{method} {uri}"
        );
    }
}

#[tokio::test]
async fn every_dispatched_attempt_counts_once_even_when_it_fails() {
    let recorder = PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    {
        let _local = metrics::set_default_local_recorder(&recorder);
        initialize();
        let failing = KubeRequestLayer.layer(service_fn(|_: Request<()>| async {
            Err::<(), _>("connection refused")
        }));
        assert!(failing
            .oneshot(
                Request::get("/apis/agents.x-k8s.io/v1alpha1/sandboxes")
                    .body(())
                    .unwrap(),
            )
            .await
            .is_err());
        let ok = KubeRequestLayer.layer(service_fn(|_: Request<()>| async {
            Ok::<_, Infallible>(())
        }));
        ok.oneshot(
            Request::delete("/apis/agents.x-k8s.io/v1alpha1/namespaces/cma/sandboxwarmpools/p")
                .body(())
                .unwrap(),
        )
        .await
        .unwrap();
    }
    let scrape = handle.render();
    for row in [
        "cma_kube_requests_total{verb=\"list\",resource=\"sandboxes\",scope=\"cluster\"} 1",
        "cma_kube_requests_total{verb=\"delete\",resource=\"sandboxwarmpools\",scope=\"namespace\"} 1",
        "cma_kube_requests_total{verb=\"get\",resource=\"sandboxtemplates\",scope=\"namespace\"} 0",
        "cma_kube_requests_total{verb=\"watch\",resource=\"networkpolicies\",scope=\"namespace\"} 0",
    ] {
        assert!(scrape.contains(row), "{row}\n{scrape}");
    }
}
