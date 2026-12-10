use super::*;
use serde_json::json;

const PRINCIPAL: &str = "fixture-collector";
const NAMESPACE: &str = "fixture";

fn binding() -> NativePoolBinding {
    let config = super::super::super::tests::config();
    NativePoolBinding {
        spec: super::super::tests::spec(),
        pod_policy: (&config).into(),
        name: "pool-original".into(),
        uid: "pool-uid".into(),
        template_name: "template-original".into(),
        template_uid: "template-uid".into(),
        config_sha256: "a".repeat(64),
    }
}

fn event(id: &str, verb: &str, uri: &str, second: u8, code: u16, response: Value) -> Value {
    json!({
        "auditID": id, "stage": "ResponseComplete", "verb": verb, "requestURI":uri,
        "user":{"username":PRINCIPAL}, "requestReceivedTimestamp":format!("2025-01-01T00:00:{second:02}Z"),
        "stageTimestamp":format!("2025-01-01T00:00:{second:02}.010Z"),
        "responseStatus":{"code":code}, "responseObject":response,
    })
}

fn attempt(binding: &NativePoolBinding, operation: ColdPoolOperation) -> ColdPoolMutation {
    let (name, uid) = operation.name_uid(binding);
    ColdPoolMutation {
        audit_id: uuid::Uuid::new_v4().to_string(),
        operation,
        namespace: NAMESPACE.to_owned(),
        path: format!(
            "/apis/{API_VERSION}/namespaces/{NAMESPACE}/{}/{name}",
            operation.resource()
        ),
        resource_version: "10".to_owned(),
        body: match operation {
            ColdPoolOperation::MarkerPatch => json!({"metadata":{
                "uid":uid,"resourceVersion":"10","annotations":{RETIRING:"true"}
            }}),
            _ => {
                json!({"propagationPolicy":"Foreground","preconditions":{"uid":uid,"resourceVersion":"10"}})
            }
        },
    }
}

fn scope() -> HomeVolumeScope {
    HomeVolumeScope::from_authority("fixture", &["audit"]).unwrap()
}

fn verify(
    evidence: &Value,
    binding: &NativePoolBinding,
    request: &ColdPoolMutation,
) -> Option<ColdPoolAuditProof> {
    serde_json::from_value::<ColdPoolAuditEvidence>(evidence.clone())
        .unwrap()
        .verify_attempt(&scope(), "fixture", PRINCIPAL, binding, request)
}

#[test]
fn marker_needs_exact_unmarked_predecessor_and_unique_original_completion() {
    let binding = binding();
    let request = attempt(&binding, ColdPoolOperation::MarkerPatch);
    let predecessor = uuid::Uuid::new_v4().to_string();
    let old = json!({"apiVersion":API_VERSION,"kind":"SandboxWarmPool","metadata":{
        "name":binding.name,"namespace":NAMESPACE,"uid":binding.uid,"resourceVersion":"10"
    }});
    let mut marked = old.clone();
    marked["metadata"]["resourceVersion"] = json!("11");
    marked["metadata"]["annotations"] = json!({RETIRING:"true"});
    let read = event(&predecessor, "get", &request.path, 1, 200, old);
    let mut patch = event(&request.audit_id, "patch", &request.path, 2, 200, marked);
    patch["requestObject"] = request.body.clone();
    let evidence = json!({"scope":scope(),"shared_observation_domain":true,"completions":[read,patch],
                        "attempts":[{"audit_id":request.audit_id,"predecessor":predecessor}]});
    assert!(verify(&evidence, &binding, &request).unwrap().applied);

    for (path, value) in [
        (
            "/completions/0/responseObject/metadata/resourceVersion",
            json!("9"),
        ),
        (
            "/completions/0/responseObject/metadata",
            json!({
                "name":binding.name,"namespace":NAMESPACE,"uid":binding.uid,"resourceVersion":"10",
                "annotations":{RETIRING:"true"}
            }),
        ),
        ("/completions/1/user/username", json!("different-collector")),
        (
            "/completions/1/requestObject/metadata/resourceVersion",
            json!("12"),
        ),
        (
            "/completions/1/responseObject/metadata/uid",
            json!("replacement"),
        ),
    ] {
        let mut altered = evidence.clone();
        *altered.pointer_mut(path).unwrap() = value;
        assert!(verify(&altered, &binding, &request).is_none(), "{path}");
    }
    let mut duplicate = evidence.clone();
    duplicate["completions"].as_array_mut().unwrap().push(patch);
    assert!(verify(&duplicate, &binding, &request).is_none());
}

#[test]
fn foreground_completion_holds_without_exact_absence_and_unfiltered_coherent_inventory() {
    let binding = binding();
    let request = attempt(&binding, ColdPoolOperation::PoolDelete);
    let mut deletion = event(
        &request.audit_id,
        "delete",
        &request.path,
        1,
        200,
        json!({
            "apiVersion":API_VERSION,"kind":"SandboxWarmPool","metadata":{
                "name":binding.name,"namespace":NAMESPACE,"uid":binding.uid,
                "resourceVersion":"11","deletionTimestamp":"2025-01-01T00:00:01Z"
            }
        }),
    );
    deletion["requestObject"] = request.body.clone();
    deletion["requestObject"]["kind"] = json!("DeleteOptions");
    deletion["requestObject"]["apiVersion"] = json!("meta.k8s.io/__internal");
    let absence_id = uuid::Uuid::new_v4().to_string();
    let absence = event(
        &absence_id,
        "get",
        &request.path,
        2,
        404,
        json!({
            "apiVersion":"v1","kind":"Status","status":"Failure","reason":"NotFound","code":404,
            "details":{"group":API_GROUP,"kind":request.operation.resource(),"name":binding.name}
        }),
    );
    let mut completions = vec![deletion, absence];
    let mut ids = vec![];
    for (index, (version, resource, kind)) in super::super::cold_audit_inventory::COLLECTIONS
        .into_iter()
        .enumerate()
    {
        let id = uuid::Uuid::new_v4().to_string();
        let root = if version == "v1" { "api" } else { "apis" };
        let query = if index == 0 {
            ""
        } else {
            "?resourceVersion=12&resourceVersionMatch=Exact"
        };
        completions.push(event(
            &id,"list",&format!("/{root}/{version}/namespaces/{NAMESPACE}/{resource}{query}"),
            (index+3).try_into().unwrap(),200,
            json!({"apiVersion":version,"kind":format!("{kind}List"),"metadata":{"resourceVersion":"12","continue":""},"items":[]})
        ));
        ids.push(id);
    }
    let evidence = json!({"scope":scope(),"shared_observation_domain":true,"completions":completions,
        "attempts":[{"audit_id":request.audit_id,"named_absence":absence_id,"inventory":ids}]});
    let proof = verify(&evidence, &binding, &request).unwrap();
    let response = &evidence["completions"][0]["responseObject"];
    let mut acknowledgement = classify_response(&binding, &request, 200, true, response).unwrap();
    assert!(proof.agrees_with_acknowledgement(&acknowledgement, request.operation));
    acknowledgement.body_sha256 = crate::provider_request_digest(response).unwrap();
    assert!(proof.agrees_with_acknowledgement(&acknowledgement, request.operation));
    acknowledgement.status = 202;
    assert!(!proof.agrees_with_acknowledgement(&acknowledgement, request.operation));
    acknowledgement.status = 200;
    acknowledgement.body_sha256 = "0".repeat(64);
    assert!(!proof.agrees_with_acknowledgement(&acknowledgement, request.operation));
    for (path, value) in [
        (
            "/completions/0/requestObject/propagationPolicy",
            json!("Background"),
        ),
        ("/completions/1/responseObject/details", Value::Null),
        (
            "/completions/2/responseObject/metadata/continue",
            json!("another-page"),
        ),
        (
            "/completions/3/responseObject/metadata/resourceVersion",
            json!("13"),
        ),
        (
            "/completions/5/responseObject/items",
            json!([{"metadata":{
                "name":"original-member","uid":"member-uid","namespace":NAMESPACE,
                "ownerReferences":[{"uid":binding.uid,"name":binding.name,"kind":"SandboxWarmPool","apiVersion":API_VERSION}]
            }}]),
        ),
        (
            "/completions/2/responseObject/items",
            json!([{"metadata":{
                "name":binding.name,"uid":"replacement-uid","namespace":NAMESPACE
            }}]),
        ),
    ] {
        let mut altered = evidence.clone();
        *altered.pointer_mut(path).unwrap() = value;
        assert!(verify(&altered, &binding, &request).is_none(), "{path}");
    }
}
