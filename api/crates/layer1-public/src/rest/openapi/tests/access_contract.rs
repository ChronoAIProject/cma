use std::collections::{BTreeSet, HashSet};

use super::{document, operation};

#[test]
fn every_admin_route_is_documented_and_authenticated() {
    let document = document();
    let mut operation_ids = HashSet::new();
    let admin: Vec<_> = document
        .paths
        .paths
        .iter()
        .filter(|(path, _)| path.starts_with("/api/v1/admin/"))
        .collect();
    assert_eq!(admin.len(), 51);
    for (_, item) in admin {
        for operation in [
            item.get.as_ref(),
            item.put.as_ref(),
            item.post.as_ref(),
            item.patch.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            assert!(operation_ids.insert(operation.operation_id.as_deref().unwrap()));
            assert_eq!(operation.security.as_ref().map(Vec::len), Some(2));
        }
    }
    assert_eq!(operation_ids.len(), 54);
    assert!(document.paths.paths["/api/v1/admin/admission/ceilings"]
        .put
        .is_some());
    assert!(
        document.paths.paths["/api/v1/admin/sandboxes/{id}/runtime-migration"]
            .post
            .is_some()
    );
    assert!(
        document.paths.paths["/api/v1/admin/sandboxes/{id}/runtime-update/activity"]
            .get
            .is_some()
    );
    let view = document.paths.paths["/api/v1/admin/usage/metrics/view"]
        .get
        .as_ref()
        .expect("retained admin usage view is documented");
    assert_eq!(
        serde_json::to_value(&view.security).unwrap(),
        serde_json::json!([{"bearerAuth": []}, {"sessionCookie": []}])
    );
    assert!(document.paths.paths["/api/v1/admin/admission"]
        .get
        .is_some());
    for path in [
        "/api/v1/admin/admission/stop",
        "/api/v1/admin/admission/resume",
        "/api/v1/admin/admission/pending-homes/reconcile",
    ] {
        assert!(document.paths.paths[path].post.is_some());
    }
    assert!(document
        .paths
        .paths
        .contains_key("/api/v1/admin/profiles/{kind}/{id}/retire"));
    assert!(document
        .paths
        .paths
        .contains_key("/api/v1/admin/runtime-inventory"));
    let pools = &document.paths.paths["/api/v1/admin/warm-pools"];
    assert!(pools.get.is_some() && pools.post.is_some());
    assert!(document.paths.paths["/api/v1/admin/warm-pools/{id}"]
        .put
        .is_some());
    assert!(
        document.paths.paths["/api/v1/admin/warm-pools/{id}/reconcile"]
            .post
            .is_some()
    );
}

#[test]
fn only_public_discovery_previews_and_bounded_diagnostics_are_anonymous() {
    let document = serde_json::to_value(document()).expect("OpenAPI serializes");
    let authenticated = serde_json::json!([
        {"bearerAuth": []},
        {"sessionCookie": []},
    ]);
    let mut anonymous = BTreeSet::new();

    for (path, item) in document["paths"].as_object().expect("paths object") {
        for method in ["get", "put", "post", "delete", "patch"] {
            let Some(operation) = item.get(method) else {
                continue;
            };
            let security = &operation["security"];
            if security.as_array().is_some_and(Vec::is_empty) {
                anonymous.insert(format!("{method} {path}"));
            } else if path == crate::rest::worker_credentials::WORKER_CLASSIFIER_PATH {
                assert_eq!(method, "post");
                assert_eq!(security, &serde_json::json!([{ "bearerAuth": [] }]));
            } else {
                assert_eq!(security, &authenticated, "security for {method} {path}");
            }
        }
    }

    assert_eq!(
        anonymous,
        BTreeSet::from([
            "get /api/v1/agui/capabilities".to_owned(),
            "get /api/v1/conformance".to_owned(),
            "get /api/v1/triggers/public/{public_id}".to_owned(),
            "get /api/v1/triggers/public/{public_id}/badge.svg".to_owned(),
            "get /api/v1/triggers/public/{public_id}/open/{placement_id}".to_owned(),
            "post /api/v1/triggers/public/{public_id}/entry-intent".to_owned(),
            "get /auth/signup-options".to_owned(),
            "post /api/v1/telemetry/browser".to_owned(),
        ])
    );
    assert_eq!(
        operation(
            &document,
            "post",
            "/api/v1/triggers/public/{public_id}/launches",
        )["security"],
        authenticated
    );
}
