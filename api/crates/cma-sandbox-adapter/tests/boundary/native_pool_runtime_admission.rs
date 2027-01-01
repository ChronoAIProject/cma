use cma_sandbox_adapter::{
    native_home_adoption_policy::runtime_home_precedence, native_pool_runtime_admission_policy::*,
};

#[test]
fn native_publication_preserves_original_member_authority() {
    assert!(retirement_origin_matches(
        "uid",
        Some("member"),
        "uid",
        "member"
    ));
    assert!(!retirement_origin_matches(
        "replacement",
        Some("member"),
        "uid",
        "member"
    ));
    assert!(!retirement_origin_matches(
        "uid",
        Some("foreign"),
        "uid",
        "member"
    ));
    assert!(!retirement_origin_matches("uid", None, "uid", "member"));
    assert!(runtime_admission_owner_allowed(None, "ours"));
    assert!(runtime_admission_owner_allowed(Some("ours"), "ours"));
    assert!(!runtime_admission_owner_allowed(Some("other"), "ours"));
    assert!(runtime_admission_annotation_allowed(
        false, "other", "request", None
    ));
    for key in ["cma/sandbox", "cma/runtime-generation"] {
        assert!(runtime_admission_annotation_allowed(
            true,
            key,
            "request",
            Some("request")
        ));
        assert!(!runtime_admission_annotation_allowed(
            true,
            key,
            "request",
            Some("foreign")
        ));
        assert!(!runtime_admission_annotation_allowed(
            false,
            key,
            "request",
            Some("request")
        ));
    }
    assert!(!runtime_admission_annotation_allowed(
        true,
        "other",
        "request",
        Some("request")
    ));
    assert!(runtime_admission_mode_allowed(false, None));
    assert!(runtime_admission_mode_allowed(false, Some("Running")));
    assert!(!runtime_admission_mode_allowed(false, Some("Suspended")));
    assert!(!runtime_admission_mode_allowed(true, Some("Running")));
    assert!(runtime_admission_claim_matches(
        ("claim", "uid", None),
        ("claim", "uid", Some("member"))
    ));
    assert!(runtime_admission_claim_matches(
        ("claim", "uid", Some("member")),
        ("claim", "uid", Some("member"))
    ));
    assert!(!runtime_admission_claim_matches(
        ("claim", "uid", Some("member")),
        ("claim", "uid", None)
    ));
    assert!(!runtime_admission_claim_matches(
        ("claim", "uid", Some("member")),
        ("claim", "uid", Some("foreign"))
    ));
    assert!(!runtime_admission_claim_matches(
        ("claim", "uid", None),
        ("claim", "replacement", None)
    ));
    assert!(runtime_admission_generation(Some("1"), "1"));
    assert!(!runtime_admission_generation(Some("01"), "1"));
    assert!(!runtime_admission_generation(None, "1"));
    assert!(runtime_admission_pool_image(false, true));
    assert!(!runtime_admission_pool_image(true, true));
    assert!(!runtime_admission_pool_image(false, false));
    assert_eq!(
        runtime_home_precedence(Some(&"policy"), Some(&"home"), true),
        Some(&"home")
    );
    assert_eq!(
        runtime_home_precedence(Some(&"policy"), Some(&"home"), false),
        Some(&"policy")
    );
    assert_eq!(
        runtime_home_precedence(Some(&"policy"), None, true),
        Some(&"policy")
    );
    assert_eq!(runtime_home_precedence(None, Some(&"home"), false), None);
}

#[test]
fn native_publication_checks_every_requested_annotation() {
    let allowed = ("cma/sandbox", "requested", Some("requested"));
    let refused = ("not-allowed", "requested", Some("requested"));
    assert!(runtime_admission_annotations_allowed(&[allowed], true));
    assert!(!runtime_admission_annotations_allowed(
        &[allowed, refused],
        true
    ));
    assert!(!runtime_admission_annotations_allowed(
        &[refused, allowed],
        true
    ));
    assert!(!runtime_admission_annotations_allowed(&[allowed], false));
}

#[tokio::test]
async fn recorded_home_checks_only_the_original_first_volume() {
    use cma_sandbox_adapter::{
        lifecycle::LifecycleError,
        native_pool_runtime_admission::provision_recorded_home,
        provider_volumes::{ProviderPersistentVolumeClaim, ProviderVolume},
        provision_timing::ProvisionTiming,
    };
    use http::{Method, Request, Response};
    use kube::{client::Body, Api, Client};
    use std::{cell::Cell, convert::Infallible};
    use tower::service_fn;

    let service = service_fn(|request: Request<Body>| async move {
        assert_eq!(request.method(), Method::GET);
        assert_eq!(
            request.uri().path(),
            "/api/v1/namespaces/fixture/persistentvolumeclaims/first"
        );
        let claim = br#"{"apiVersion":"v1","kind":"PersistentVolumeClaim","metadata":{"name":"first","uid":"pvc-uid"}}"#;
        Ok::<_, Infallible>(Response::new(Body::from(claim.to_vec())))
    });
    let api = Api::namespaced(Client::new(service, "fixture"), "fixture");
    let volumes = ["first", "other"].map(|name| ProviderVolume {
        name: name.to_owned(),
        pvc: ProviderPersistentVolumeClaim {
            claim_name: name.to_owned(),
            create_if_not_exists: false,
            delete_on_sandbox_termination: false,
        },
        mount_path: format!("/{name}"),
        read_only: false,
        sub_path: None,
    });
    for (count, known, expected) in [
        (0, false, None),
        (2, false, None),
        (2, true, Some("runtime")),
    ] {
        let observed = Cell::new(false);
        let admitted = Cell::new(false);
        let mut timing = ProvisionTiming::new();
        let result = provision_recorded_home(
            &api,
            &volumes[..count],
            |volume| {
                assert_eq!(volume.metadata.name.as_deref(), Some("first"));
                assert_eq!(volume.metadata.uid.as_deref(), Some("pvc-uid"));
                observed.set(true);
                std::future::ready(Ok(known.then_some(("origin", "home"))))
            },
            |origin, home| {
                assert_eq!((origin, home), ("origin", "home"));
                admitted.set(true);
                std::future::ready(Ok::<_, LifecycleError>("runtime"))
            },
            &mut timing,
        )
        .await
        .unwrap();
        assert_eq!(result, expected);
        assert_eq!(observed.get(), count > 0);
        assert_eq!(admitted.get(), known);
    }
}
