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
    assert_eq!(admin.len(), 61);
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
    assert_eq!(operation_ids.len(), 65);
    for path in [
        "/api/v1/admin/notifications/preview",
        "/api/v1/admin/notifications",
        "/api/v1/admin/notifications/{id}/withdraw",
    ] {
        assert!(document.paths.paths[path].post.is_some(), "{path}");
    }
    assert!(document.paths.paths["/api/v1/admin/sandboxes/overview"]
        .get
        .is_some());
    assert!(
        document.paths.paths["/api/v1/admin/settings/sandbox-quotas/lookup"]
            .post
            .is_some()
    );
    assert!(
        document.paths.paths["/api/v1/admin/settings/sandbox-quotas"]
            .put
            .is_some()
    );
    let runtime_switches = &document.paths.paths["/api/v1/admin/settings/runtime-switches"];
    assert!(runtime_switches.get.is_some() && runtime_switches.patch.is_some());
    for path in [
        "/api/v1/admin/settings/runtime-switches/changes",
        "/api/v1/admin/settings/runtime-switches/changes/{operation_id}",
    ] {
        assert!(document.paths.paths[path].get.is_some(), "{path}");
    }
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
    let service_bearer = serde_json::json!([{ "bearerAuth": [] }]);
    let service_routes = [
        ("post", "/api/v1/cmaeg/worker-credentials/classify"),
        ("get", "/api/v1/cmaeg/platform-runtime-switches"),
    ];
    for (method, path) in service_routes {
        assert_eq!(
            operation(&document, method, path)["security"],
            service_bearer,
            "security for {method} {path}"
        );
    }
    let mut anonymous = BTreeSet::new();

    for (path, item) in document["paths"].as_object().expect("paths object") {
        for method in ["get", "put", "post", "delete", "patch"] {
            let Some(operation) = item.get(method) else {
                continue;
            };
            let security = &operation["security"];
            if security.as_array().is_some_and(Vec::is_empty) {
                anonymous.insert(format!("{method} {path}"));
            } else if !service_routes.contains(&(method, path.as_str())) {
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
            "get /api/v1/triggers/public/{public_id}/button/{placement_id}".to_owned(),
            "get /api/v1/triggers/public/{public_id}/open/{placement_id}".to_owned(),
            "post /api/v1/triggers/public/{public_id}/open/{placement_id}".to_owned(),
            "post /api/v1/triggers/public/{public_id}/entry-intent".to_owned(),
            "get /auth/signup-options".to_owned(),
            "post /api/v1/telemetry/browser".to_owned(),
            "post /api/v1/identity-events".to_owned(),
            "post /api/v1/guild/events".to_owned(),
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
