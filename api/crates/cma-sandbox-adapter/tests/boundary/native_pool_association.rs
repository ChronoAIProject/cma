use cma_sandbox_adapter::{
    pods::name_hash,
    pool_association::{associated, owners, warm_pool_label_matches, PoolAssociation, POOL_LABEL},
};
use kube::api::DynamicObject;
use serde_json::{json, Value};

#[test]
fn pool_association_uses_original_metadata() {
    let digest = "a".repeat(64);
    let pool = PoolAssociation {
        name: "pool-1",
        uid: "pool-uid",
        template_name: "template-1",
        template_uid: "template-uid",
        config_sha256: &digest,
    };
    let resource = |name: &str, labels: Value, annotations: Value, owner: Option<(&str, &str)>| {
        let owner = owner.map(|(name, uid)| {
            vec![json!({"apiVersion": "v1", "kind": "Pod", "name": name, "uid": uid})]
        });
        serde_json::from_value::<DynamicObject>(json!({"apiVersion":"v1","kind":"Pod",
            "metadata":{"name":name,"labels":labels,"annotations":annotations,"ownerReferences":owner}
        })).unwrap()
    };
    for name in ["pool-1-pod", "home-pool-1-pod", "pool-1-"] {
        assert!(associated(
            &resource(name, json!({}), json!({}), None),
            &pool
        ));
    }
    for name in [
        "pool-1",
        "pool-10-pod",
        "home-pool-10-pod",
        "other-pool-1-pod",
    ] {
        let foreign = resource(name, json!({}), json!({}), None);
        assert!(!associated(&foreign, &pool));
        assert!(!warm_pool_label_matches(
            &foreign,
            pool.name,
            &name_hash(pool.name)
        ));
        assert!(owners(&foreign).is_empty());
    }
    let exact = resource(
        "pod",
        json!({"cma/pool-config": &digest[..52]}),
        json!({}),
        None,
    );
    let longer = resource(
        "pod",
        json!({"cma/pool-config": &digest[..53]}),
        json!({}),
        None,
    );
    assert!(associated(&exact, &pool));
    assert!(!associated(&longer, &pool));
    for value in [name_hash(pool.name), name_hash(pool.template_name)] {
        assert!(associated(
            &resource("pod", json!({"other": value}), json!({}), None),
            &pool
        ));
    }
    for value in [pool.uid, pool.template_name] {
        assert!(associated(
            &resource("pod", json!({}), json!({"other": value}), None),
            &pool
        ));
    }
    for owner in [
        (pool.name, "other"),
        (pool.template_name, "other"),
        ("none", pool.uid),
        ("none", pool.template_uid),
    ] {
        let controlled = resource("pod", json!({}), json!({}), Some(owner));
        assert_eq!(owners(&controlled).len(), 1);
        assert!(associated(&controlled, &pool));
    }
    let foreign = resource(
        "pod",
        json!({}),
        json!({}),
        Some(("pool-10", "pool-uid-other")),
    );
    assert!(!associated(&foreign, &pool));
    let hash = name_hash(pool.name);
    for value in [pool.name, hash.as_str()] {
        let labelled = resource("pod", json!({(POOL_LABEL):value}), json!({}), None);
        assert!(warm_pool_label_matches(&labelled, pool.name, &hash));
    }
}
