use super::*;
use serde_json::json;

fn patch_evidence() -> Value {
    let scope = HomeVolumeScope::from_authority("fixture", &["loopback"]).unwrap();
    let audit_id = uuid::Uuid::new_v4().to_string();
    let marker = uuid::Uuid::new_v4().to_string();
    let annotations =
        json!({(DISPATCH_MARKER_ANNOTATION): marker, "cma/native-target-v1": "exact"});
    let mut request = json!({
        "metadata": {"uid":"same-uid","resourceVersion":"100","annotations":annotations},
        "spec":{"replicas":0},
    });
    request.sort_all_objects();
    let expected_metadata = json!({
        "name":"pool", "namespace":"fixture", "labels":{"cma/control-plane":"fixture"},
        "annotations":{"cma/pool-config":"fixture","cma/pool-template-uid":"expected-template-uid"},
    });
    let mut response_metadata = expected_metadata.clone();
    response_metadata["uid"] = json!("same-uid");
    response_metadata["resourceVersion"] = json!("101");
    response_metadata["annotations"]
        .as_object_mut()
        .unwrap()
        .extend(annotations.as_object().unwrap().clone());
    let expected_spec = json!({
        "replicas":0, "sandboxTemplateRef":{"name":"fixture-template"},
        "updateStrategy":{"type":"OnReplenish"},
    });
    let response = json!({
        "apiVersion":"extensions.agents.x-k8s.io/v1beta1", "kind":"SandboxWarmPool",
        "metadata":response_metadata,
        "spec":expected_spec,
    });
    let collection = format!("{PROVIDER_PATH}fixture/sandboxwarmpools");
    let path = format!("{collection}/pool");
    json!({
        "state":"dispatched",
        "dispatch_audit":{"version":1,"sealed":true,"sequence":1,"scope":scope,"principal":"fixture","pending":null,
            "requests":[{
                "sequence":1,"audit_id":audit_id,"method":"PATCH","path":path,"name":"pool",
                "request_digest":layer3_adapter::provider_request_digest(&request).unwrap(),
                "receiver_uid":"same-uid","receiver_version":"100","marker":{"id":marker,"checkpoint":"100","patch_identity":expected_metadata,"patch_spec":expected_spec}
            }]},
        "completions":[{
            "scope":scope,"auditID":audit_id,"stage":"ResponseComplete","user":{"username":"fixture"},
            "verb":"patch","requestURI":path,"requestObject":request,"responseStatus":{"code":200},
            "responseObject":response
        }],
        "watches":[{"scope":scope,"audit_id":audit_id,"path":collection,"name":"pool","checkpoint":"100",
            "continuous":true,"events":[{"type":"MODIFIED","object":response}]}],
        "template_snapshots":[{
            "audit_id":audit_id, "scope":scope, "path":format!("{PROVIDER_PATH}fixture/sandboxtemplates"),
            "name":"fixture-template", "requested_version":"101", "resource_version_match":"Exact",
            "shared_resource_version_domain":true,
            "list":{
                "apiVersion":"extensions.agents.x-k8s.io/v1beta1", "kind":"SandboxTemplateList",
                "metadata":{"resourceVersion":"101"},
                "items":[{
                    "apiVersion":"extensions.agents.x-k8s.io/v1beta1", "kind":"SandboxTemplate",
                    "metadata":{"name":"fixture-template","namespace":"fixture",
                        "uid":"expected-template-uid","resourceVersion":"80"}
                }]
            }
        }]
    })
}

fn read(evidence: &Value) -> Result<usize, &'static str> {
    verify(&serde_json::to_vec(evidence).unwrap())
}

#[test]
fn verifies_only_exact_dispatch_completion_and_watch_transition() {
    let evidence = patch_evidence();
    assert_eq!(read(&evidence), Ok(1));
    for (pointer, divergent) in [
        ("/completions/0/user/username", json!("other")),
        (
            "/completions/0/responseObject/metadata/resourceVersion",
            json!("102"),
        ),
        ("/completions/0/requestObject/spec/replicas", json!(1)),
        ("/completions/0/stage", json!("ResponseStarted")),
        ("/completions/0/responseStatus/code", json!(409)),
        ("/watches/0/checkpoint", json!("99")),
        (
            "/watches/0/events/0/object/metadata/uid",
            json!("replacement"),
        ),
        ("/watches/0/events/0/object/spec/replicas", json!(1)),
        ("/watches/0/continuous", json!(false)),
        ("/watches/0/events", json!([])),
        ("/dispatch_audit/sealed", json!(false)),
        ("/dispatch_audit/pending", json!({"sequence":1})),
    ] {
        let mut changed = evidence.clone();
        *changed.pointer_mut(pointer).unwrap() = divergent;
        assert!(read(&changed).is_err(), "{pointer}");
    }
}

#[test]
fn refuses_predecessor_change_and_duplicate_markers() {
    let evidence = patch_evidence();
    let mut changed = evidence.clone();
    let mut neighbor = changed["watches"][0]["events"][0].clone();
    neighbor["object"]["metadata"]["resourceVersion"] = json!("100-extra");
    neighbor["object"]["metadata"]["annotations"][DISPATCH_MARKER_ANNOTATION] = json!("other");
    changed["watches"][0]["events"]
        .as_array_mut()
        .unwrap()
        .insert(0, neighbor);
    assert!(read(&changed).is_err());

    let mut changed = evidence.clone();
    let mut duplicate = changed["watches"][0]["events"][0].clone();
    duplicate["type"] = json!("ADDED");
    duplicate["object"]["metadata"]["resourceVersion"] = json!("102");
    changed["watches"][0]["events"]
        .as_array_mut()
        .unwrap()
        .push(duplicate);
    assert!(read(&changed).is_err());

    let mut changed = evidence.clone();
    changed["dispatch_audit"]["sequence"] = json!(2);
    let request = changed["dispatch_audit"]["requests"][0].clone();
    changed["dispatch_audit"]["requests"]
        .as_array_mut()
        .unwrap()
        .push(request);
    assert!(read(&changed).is_err());
}

fn create_evidence() -> Value {
    let mut evidence = patch_evidence();
    evidence
        .as_object_mut()
        .unwrap()
        .remove("template_snapshots");
    let entry = &mut evidence["dispatch_audit"]["requests"][0];
    let collection = format!("{PROVIDER_PATH}fixture/sandboxclaims");
    let mut request = json!({
        "apiVersion":"extensions.agents.x-k8s.io/v1beta1","kind":"SandboxClaim",
        "metadata":{"name":"claim","namespace":"fixture",
            "labels":{"cma/control-plane":"fixture"},
            "annotations":{(DISPATCH_MARKER_ANNOTATION):entry["marker"]["id"]}},
        "spec":{"warmPoolRef":{"name":"pool"}},
    });
    request.sort_all_objects();
    let mut response = request.clone();
    response["metadata"]["uid"] = json!("new-claim");
    response["metadata"]["resourceVersion"] = json!("101");
    entry["name"] = json!("claim");
    entry["method"] = json!("POST");
    entry["path"] = json!(collection);
    entry["receiver_uid"] = Value::Null;
    entry["receiver_version"] = Value::Null;
    entry["request_digest"] = json!(layer3_adapter::provider_request_digest(&request).unwrap());
    entry["marker"]
        .as_object_mut()
        .unwrap()
        .remove("patch_identity");
    entry["marker"]
        .as_object_mut()
        .unwrap()
        .remove("patch_spec");
    let audit = &mut evidence["completions"][0];
    audit["verb"] = json!("create");
    audit["requestURI"] = json!(collection);
    audit["requestObject"] = request;
    audit["responseStatus"]["code"] = json!(201);
    audit["responseObject"] = response.clone();
    let watch = &mut evidence["watches"][0];
    watch["path"] = json!(collection);
    watch["name"] = json!("claim");
    watch["events"] = json!([{"type":"ADDED","object":response}]);
    evidence
}

#[test]
fn refuses_observed_resources_the_live_adapter_would_not_own() {
    for evidence in [create_evidence(), patch_evidence()] {
        assert_eq!(read(&evidence), Ok(1));
        for observation in [
            "/completions/0/responseObject",
            "/watches/0/events/0/object",
        ] {
            let mut missing_labels = evidence.clone();
            missing_labels.pointer_mut(observation).unwrap()["metadata"]
                .as_object_mut()
                .unwrap()
                .remove("labels");
            assert!(
                read(&missing_labels).is_err(),
                "{observation} missing ownership"
            );

            for (field, invalid) in [
                ("labels", json!({"cma/control-plane":"another-deployment"})),
                (
                    "ownerReferences",
                    json!([{"apiVersion":"v1","kind":"ConfigMap",
                    "name":"unexpected","uid":"owner"}]),
                ),
                ("deletionTimestamp", json!("2026-01-01T00:00:00Z")),
            ] {
                let mut changed = evidence.clone();
                changed.pointer_mut(observation).unwrap()["metadata"][field] = invalid;
                assert!(read(&changed).is_err(), "{observation} {field}");
            }
        }
    }
}

#[test]
fn holds_legacy_marked_patch_without_pre_dispatch_identity() {
    let mut evidence = patch_evidence();
    evidence["dispatch_audit"]["requests"][0]["marker"]
        .as_object_mut()
        .unwrap()
        .remove("patch_identity");
    assert!(read(&evidence).is_err());
}

#[test]
fn resize_requires_the_recorded_template_and_update_strategy() {
    let evidence = patch_evidence();
    assert_eq!(read(&evidence), Ok(1));
    for (field, changed_value) in [
        ("sandboxTemplateRef", json!({"name":"replacement-template"})),
        ("updateStrategy", json!({"type":"RollingUpdate"})),
    ] {
        let mut changed = evidence.clone();
        changed["completions"][0]["responseObject"]["spec"][field] = changed_value.clone();
        changed["watches"][0]["events"][0]["object"]["spec"][field] = changed_value;
        assert!(read(&changed).is_err(), "{field}");
    }

    let mut legacy = evidence.clone();
    legacy["dispatch_audit"]["requests"][0]["marker"]
        .as_object_mut()
        .unwrap()
        .remove("patch_spec");
    assert!(read(&legacy).is_err());

    let mut incomplete = evidence;
    incomplete["dispatch_audit"]["requests"][0]["marker"]["patch_spec"]
        .as_object_mut()
        .unwrap()
        .remove("sandboxTemplateRef");
    assert!(read(&incomplete).is_err());
}

#[test]
fn resize_requires_the_expected_template_uid_at_the_committed_version() {
    let evidence = patch_evidence();
    assert_eq!(read(&evidence), Ok(1));
    for (pointer, changed) in [
        ("/template_snapshots", json!([])),
        ("/template_snapshots/0/list/items", json!([])),
        (
            "/template_snapshots/0/list/items/0/metadata/uid",
            json!("replacement-uid"),
        ),
        (
            "/template_snapshots/0/list/items/0/metadata/namespace",
            json!("another-namespace"),
        ),
        (
            "/template_snapshots/0/list/metadata/resourceVersion",
            json!("102"),
        ),
        ("/template_snapshots/0/requested_version", json!("100")),
        (
            "/template_snapshots/0/resource_version_match",
            json!("NotOlderThan"),
        ),
        (
            "/template_snapshots/0/shared_resource_version_domain",
            json!(false),
        ),
        (
            "/template_snapshots/0/scope",
            json!("different-provider-scope"),
        ),
    ] {
        let mut invalid = evidence.clone();
        *invalid.pointer_mut(pointer).unwrap() = changed;
        assert!(read(&invalid).is_err(), "{pointer}");
    }

    let mut legacy = evidence.clone();
    legacy.as_object_mut().unwrap().remove("template_snapshots");
    assert!(read(&legacy).is_err());

    let mut unbound = evidence.clone();
    unbound["dispatch_audit"]["requests"][0]["marker"]["patch_identity"]["annotations"]
        .as_object_mut()
        .unwrap()
        .remove("cma/pool-template-uid");
    assert!(read(&unbound).is_err());

    let mut partial = evidence.clone();
    partial["template_snapshots"][0]["list"]["metadata"]["continue"] = json!("next-page");
    assert!(read(&partial).is_err());

    let mut duplicate = evidence;
    let snapshots = duplicate["template_snapshots"].as_array_mut().unwrap();
    snapshots.push(snapshots[0].clone());
    assert!(read(&duplicate).is_err());
}
