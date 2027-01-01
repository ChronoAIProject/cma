use cma_sandbox_adapter::{
    reflector_watch::{apply_definition_delta, observe_cached_pools, WatchDelta},
    reflector_watch_policy::{
        reflector_accept_watch_version, reflector_backoff, reflector_resource_version_expired,
    },
};
use kube::{api::DynamicObject, ResourceExt};
use serde_json::json;
use std::collections::BTreeMap;

fn object(name: &str, uid: &str, namespace: &str, deployment: &str) -> DynamicObject {
    serde_json::from_value(json!({
        "apiVersion":"extensions.agents.x-k8s.io/v1beta1", "kind":"SandboxWarmPool",
        "metadata":{"name":name,"uid":uid,"namespace":namespace,"labels":{"cma/control-plane":deployment}},
        "spec":{"sandboxTemplateRef":{"name":"template"}},
    })).unwrap()
}

#[test]
fn reflector_keeps_only_exact_witnessed_removals() {
    let mut objects = BTreeMap::new();
    let mut removed = BTreeMap::new();
    let mut synced = false;
    apply_definition_delta(
        &mut objects,
        &mut removed,
        &mut synced,
        WatchDelta::Delete("unseen".into()),
    );
    assert!(removed.is_empty());
    for index in 0..257 {
        let name = format!("pool-{index:03}");
        apply_definition_delta(
            &mut objects,
            &mut removed,
            &mut synced,
            WatchDelta::Upsert(object(&name, "original", "fixture", "deployment")),
        );
        apply_definition_delta(
            &mut objects,
            &mut removed,
            &mut synced,
            WatchDelta::Delete(name),
        );
    }
    assert!(!synced);
    assert_eq!(removed.len(), 256);
    assert!(!removed.contains_key("pool-000"));
    assert_eq!(removed["pool-001"], "original");
    apply_definition_delta(
        &mut objects,
        &mut removed,
        &mut synced,
        WatchDelta::Upsert(object("pool-001", "new", "fixture", "deployment")),
    );
    assert!(!removed.contains_key("pool-001"));
    apply_definition_delta(
        &mut objects,
        &mut removed,
        &mut synced,
        WatchDelta::Reset(vec![]),
    );
    assert!(synced);
    assert_eq!(removed["pool-001"], "new");
    apply_definition_delta(
        &mut objects,
        &mut removed,
        &mut synced,
        WatchDelta::Delete("pool-001".into()),
    );
    assert_eq!(removed["pool-001"], "new");

    let mut no_uid = object("missing-uid", "unused", "fixture", "deployment");
    no_uid.metadata.uid = None;
    apply_definition_delta(
        &mut objects,
        &mut removed,
        &mut synced,
        WatchDelta::Upsert(no_uid),
    );
    apply_definition_delta(
        &mut objects,
        &mut removed,
        &mut synced,
        WatchDelta::Delete("missing-uid".into()),
    );
    assert_eq!(removed.get("missing-uid").map(String::as_str), Some(""));
    apply_definition_delta(
        &mut objects,
        &mut removed,
        &mut synced,
        WatchDelta::Reset(vec![object("missing-uid", "new-uid", "fixture", "deployment")]),
    );
    assert!(!removed.contains_key("missing-uid"));
}

#[test]
fn reflector_restart_rules_keep_exact_boundaries() {
    assert_eq!(reflector_backoff(250), 500);
    assert_eq!(reflector_backoff(4_999), 9_998);
    assert_eq!(reflector_backoff(5_000), 10_000);
    assert_eq!(reflector_backoff(10_000), 10_000);
    assert!(reflector_resource_version_expired(410));
    assert!(!reflector_resource_version_expired(409));
    assert!(!reflector_resource_version_expired(429));
    assert_eq!(
        reflector_accept_watch_version(Some("opaque")),
        Some("opaque")
    );
    assert_eq!(reflector_accept_watch_version(Some("")), None);
    assert_eq!(reflector_accept_watch_version(None), None);
}

#[test]
fn reflector_pool_scope_keeps_the_original_template() {
    let namespace = "fixture";
    let deployment = "deployment";
    let pools = BTreeMap::from([
        (
            "valid".to_owned(),
            object("valid", "valid", namespace, deployment),
        ),
        (
            "invalid".to_owned(),
            object("invalid", "invalid", namespace, deployment),
        ),
        (
            "wrong_namespace".to_owned(),
            object("wrong_namespace", "foreign", "foreign", deployment),
        ),
        (
            "wrong_deployment".to_owned(),
            object("wrong_deployment", "foreign", namespace, "foreign"),
        ),
    ]);
    let templates = BTreeMap::from([(
        "template".to_owned(),
        object("template", "original", namespace, deployment),
    )]);
    let mut verified = Vec::new();
    let mut accepted = Vec::new();
    observe_cached_pools(
        &pools,
        &templates,
        namespace,
        deployment,
        |pool, template| {
            assert!(std::ptr::eq(template.unwrap(), &templates["template"]));
            let name = pool.name_any();
            verified.push(name.clone());
            if name == "invalid" {
                Err("invalid original definition")
            } else {
                Ok(7)
            }
        },
        |record| {
            assert_eq!(record.status, 7);
            assert!(std::ptr::eq(
                record.template.unwrap(),
                &templates["template"]
            ));
            assert!(std::ptr::eq(record.pool, &pools["valid"]));
            accepted.push(record.pool.name_any());
        },
    );
    assert_eq!(verified, ["invalid", "valid"]);
    assert_eq!(accepted, ["valid"]);
}

#[test]
fn retained_pool_definition_routes_keep_original_evidence() {
    use cma_sandbox_adapter::discovery_policy::{
        bound_definition_route, cached_template, discovery_template_uid, BoundDefinitionRoute,
    };
    for require_pool in [false, true] {
        assert!(matches!(
            bound_definition_route(Some(7), Some(9), require_pool),
            BoundDefinitionRoute::Pair(7, 9)
        ));
        assert!(matches!(
            bound_definition_route(None::<u8>, Some(9), require_pool),
            BoundDefinitionRoute::Absent { pool: false, template: true }
        ));
        assert!(matches!(
            bound_definition_route(None::<u8>, None::<u8>, require_pool),
            BoundDefinitionRoute::Absent { pool: true, template: true }
        ));
    }
    assert!(matches!(
        bound_definition_route(Some(7), None::<u8>, false),
        BoundDefinitionRoute::TemplateOnly(7)
    ));
    assert!(matches!(
        bound_definition_route(Some(7), None::<u8>, true),
        BoundDefinitionRoute::Absent { pool: true, template: false }
    ));
    assert_eq!(discovery_template_uid(Some("uid")), Some("uid"));
    assert_eq!(discovery_template_uid(Some("")), None);
    assert_eq!(discovery_template_uid(None), None);
    assert_eq!(cached_template(Some(7)), Ok(7));
    assert_eq!(cached_template(None::<u8>), Err(()));
}
