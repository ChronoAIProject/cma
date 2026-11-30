use super::*;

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
            item.head.as_ref(),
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
    assert_eq!(operation_ids.len(), 55);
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
}
