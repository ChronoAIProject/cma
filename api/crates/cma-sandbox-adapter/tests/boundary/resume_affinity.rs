use cma_sandbox_adapter::resume_affinity::{
    can_admit, generation_patch, prior_node_term, verify_affinity, CLEARED, PLACEMENT,
};
use kube::api::DynamicObject;
use serde_json::{json, Value};

const PREFERRED: &str = "preferredDuringSchedulingIgnoredDuringExecution";

fn member(terms: Value) -> DynamicObject {
    serde_json::from_value(json!({
        "apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
        "metadata":{"name":"sandbox","uid":"original-uid","annotations":{
            PLACEMENT:"recorded",
        }},
        "spec":{"podTemplate":{"spec":{"affinity":{"nodeAffinity":{PREFERRED:terms}}}}},
    }))
    .unwrap()
}

#[test]
fn native_resume_affinity_preserves_order_and_operator_terms() {
    use cma_sandbox_adapter::NATIVE_HOME_ANNOTATION;
    let owned = prior_node_term("owned");
    let operator_a = prior_node_term("operator-a");
    let operator_b = prior_node_term("operator-b");
    let mut desired = member(json!([operator_a.clone(), owned.clone()]));
    desired
        .metadata
        .annotations
        .as_mut()
        .unwrap()
        .insert(NATIVE_HOME_ANNOTATION.into(), "fixture".into());
    let base = json!([operator_a.clone(), operator_b.clone(), owned.clone()]);
    let actual = |terms| {
        let mut object = member(terms);
        object.metadata.annotations = desired.metadata.annotations.clone();
        object
    };
    let verify = |actual_terms| {
        let mut spec = desired.data["spec"].clone();
        verify_affinity(
            &actual(actual_terms),
            &desired,
            &mut spec,
            || Ok(Some("owned".into())),
            || Ok(None::<String>),
            Ok,
            str::to_owned,
        )
        .map(|()| spec)
    };
    let spec = verify(base.clone()).unwrap();
    assert!(spec["podTemplate"]["spec"]["affinity"]["nodeAffinity"]
        .get(PREFERRED)
        .is_none());
    assert_eq!(
        verify(json!([owned.clone(), operator_a.clone()])),
        Err("native preferred node affinity differs from admission".to_owned())
    );
    assert_eq!(
        verify(json!([operator_a.clone(), owned.clone(), owned.clone()])),
        Err("native resume preference differs from admission".to_owned())
    );
    assert_eq!(
        verify(json!({})),
        Err("invalid native preferred node affinity".to_owned())
    );
    assert!(!can_admit(&actual(base.clone()), &owned, None, str::to_owned).unwrap());
    assert!(can_admit(
        &actual(base.clone()),
        &owned,
        Some(owned.clone()),
        str::to_owned
    )
    .unwrap());

    let mut stopped = actual(base);
    stopped
        .metadata
        .annotations
        .as_mut()
        .unwrap()
        .remove(PLACEMENT);
    let conflicting = verify_affinity(
        &actual(json!([])),
        &desired,
        &mut desired.data["spec"].clone(),
        || Ok(Some("owned".into())),
        || Ok(Some("cleared")),
        |_| panic!("a recorded placement must refuse before checking the cleared successor"),
        str::to_owned,
    );
    assert_eq!(
        conflicting,
        Err("cleared native resume placement differs from successor authority".to_owned())
    );
    let patch = generation_patch(
        &actual(json!([
            operator_a.clone(),
            operator_b.clone(),
            prior_node_term("owned")
        ])),
        &mut stopped,
        "version",
        |member| {
            Ok(member
                .metadata
                .annotations
                .as_ref()
                .unwrap()
                .contains_key(PLACEMENT)
                .then(|| "owned".to_owned()))
        },
        |node, _| Ok(format!("retained-{node}")),
        str::to_owned,
    )
    .unwrap();
    assert_eq!(patch["metadata"]["resourceVersion"], "version");
    assert_eq!(patch["metadata"]["annotations"][CLEARED], "retained-owned");
    assert!(patch["metadata"]["annotations"][PLACEMENT].is_null());
    assert_eq!(
        patch["spec"]["podTemplate"]["spec"]["affinity"]["nodeAffinity"][PREFERRED],
        json!([operator_a, operator_b])
    );
}
