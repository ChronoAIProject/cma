use cma_sandbox_adapter::home_export_observation_policy::*;

#[test]
fn exporter_observed_phase_keeps_original_transition_matrix() {
    use ExportLifecycle::{Exporting, Failed, Pending, Ready};
    let phases = [Pending, Exporting, Ready, Failed];
    let accepts = [
        [true, true, true, true],
        [false, true, true, true],
        [false, false, true, true],
        [false, false, false, true],
    ];
    for (previous, row) in phases.into_iter().zip(accepts) {
        for (current, allowed) in phases.into_iter().zip(row) {
            assert_eq!(export_observation_transition(previous, current), allowed);
        }
    }
}

#[test]
fn exporter_active_phase_requires_a_bound_source() {
    use ExportLifecycle::{Exporting, Failed, Pending, Ready};
    for (phase, unbound) in [
        (Pending, true),
        (Exporting, false),
        (Ready, false),
        (Failed, true),
    ] {
        assert!(export_observation_view_allowed(phase, Some("volume")));
        assert_eq!(export_observation_view_allowed(phase, None), unbound);
    }
}

#[test]
fn exporter_requires_original_receipt_and_view() {
    let expected = ExportObservationReceipt {
        request_digest: "digest",
        reference: "original-reference",
        generation: "original-generation",
    };
    assert!(export_observation_receipt_matches(expected, expected));
    for changed in [
        ExportObservationReceipt {
            request_digest: "another-digest",
            ..expected
        },
        ExportObservationReceipt {
            reference: "other-reference",
            ..expected
        },
        ExportObservationReceipt {
            generation: "other-generation",
            ..expected
        },
    ] {
        assert!(!export_observation_receipt_matches(expected, changed));
    }
}

#[test]
fn exporter_schedule_uses_only_the_original_or_recovered_pod() {
    let observed = String::from("observed-pod");
    assert!(matches!(
        export_creation_route(Some(observed.clone())),
        ExportCreateRoute::Existing(actual) if actual == observed
    ));
    assert!(matches!(
        export_creation_route::<String>(None),
        ExportCreateRoute::Missing
    ));
}

#[tokio::test]
async fn exporter_provider_read_preserves_pod_absence_and_api_failure() {
    use cma_sandbox_adapter::home_snapshot_jobs::read_export_pod;
    use http::{Method, Request, Response};
    use k8s_openapi::api::core::v1::Pod;
    use kube::{client::Body, Api, Client};
    use serde_json::json;
    use std::convert::Infallible;
    use tower::service_fn;

    for status in [200u16, 404, 500] {
        let service = service_fn(move |request: Request<Body>| async move {
            assert_eq!(request.method(), Method::GET);
            assert_eq!(
                request.uri().path(),
                "/api/v1/namespaces/fixture/pods/exporter"
            );
            let reply = if status == 200 {
                json!({"apiVersion":"v1","kind":"Pod","metadata":{"name":"exporter","uid":"exact"}})
            } else {
                json!({"apiVersion":"v1","kind":"Status","status":"Failure",
                    "reason": if status == 404 {"NotFound"} else {"InternalError"},
                    "message":"fixture","code":status})
            };
            Ok::<_, Infallible>(
                Response::builder()
                    .status(status)
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::to_vec(&reply).unwrap()))
                    .unwrap(),
            )
        });
        let pods: Api<Pod> = Api::namespaced(Client::new(service, "fixture"), "fixture");
        let observed = read_export_pod(&pods, "exporter").await;
        match status {
            200 => assert_eq!(
                observed.unwrap().unwrap().metadata.uid.as_deref(),
                Some("exact")
            ),
            404 => assert!(observed.unwrap().is_none()),
            _ => assert!(matches!(observed, Err(kube::Error::Api(error)) if error.code == 500)),
        }
    }
}
