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
    let response = json!({
        "metadata": {"name":"pool","namespace":"fixture","uid":"same-uid","resourceVersion":"101","annotations":annotations},
        "spec": {"replicas":0, "template":"fixture"},
    });
    let collection = format!("{PROVIDER_PATH}fixture/sandboxwarmpools");
    let path = format!("{collection}/pool");
    json!({
        "state":"dispatched",
        "dispatch_audit":{"version":1,"sealed":true,"sequence":1,"scope":scope,"principal":"fixture","pending":null,
            "requests":[{
                "sequence":1,"audit_id":audit_id,"method":"PATCH","path":path,"name":"pool",
                "request_digest":layer3_adapter::provider_request_digest(&request).unwrap(),
                "receiver_uid":"same-uid","receiver_version":"100","marker":{"id":marker,"checkpoint":"100"}
            }]},
        "completions":[{
            "scope":scope,"auditID":audit_id,"stage":"ResponseComplete","user":{"username":"fixture"},
            "verb":"patch","requestURI":path,"requestObject":request,"responseStatus":{"code":200},
            "responseObject":response
        }],
        "watches":[{"scope":scope,"audit_id":audit_id,"path":collection,"name":"pool","checkpoint":"100",
            "continuous":true,"events":[{"type":"MODIFIED","object":response}]}]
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
