use std::{cell::RefCell, collections::BTreeSet};

use cma_sandbox_adapter::native_sandbox_census::{
    sandbox_census, CensusClaim, CensusError, CensusResources,
};
use http::Method;
use kube::{api::DynamicObject, Api, Client, ResourceExt};
use serde_json::{json, Value};

use super::native_cleanup_inventory::{dynamic, fixture};

const CLAIMS: &str =
    "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/fixture/sandboxclaims?&limit=200";
const MEMBERS: &str = "/apis/agents.x-k8s.io/v1beta1/namespaces/fixture/sandboxes?&limit=200";
const PODS: &str = "/api/v1/namespaces/fixture/pods?&limit=200";
const VOLUMES: &str = "/api/v1/namespaces/fixture/persistentvolumeclaims?&limit=200";
const NATIVE_API: &str = "agents.x-k8s.io/v1beta1";
const CLAIM_API: &str = "extensions.agents.x-k8s.io/v1beta1";
const ORIGIN: &str = "cma/native-home-origin";

struct Resources {
    claims: Api<DynamicObject>,
    members: Api<DynamicObject>,
    pods: Api<DynamicObject>,
    volumes: Api<k8s_openapi::api::core::v1::PersistentVolumeClaim>,
}

impl Resources {
    fn new(client: Client) -> Self {
        Self {
            claims: dynamic(
                client.clone(),
                "extensions.agents.x-k8s.io",
                "v1beta1",
                "SandboxClaim",
                "sandboxclaims",
            ),
            members: dynamic(
                client.clone(),
                "agents.x-k8s.io",
                "v1beta1",
                "Sandbox",
                "sandboxes",
            ),
            pods: dynamic(client.clone(), "", "v1", "Pod", "pods"),
            volumes: Api::namespaced(client, "fixture"),
        }
    }

    fn view(&self) -> CensusResources<'_> {
        CensusResources {
            claims: &self.claims,
            members: &self.members,
            pods: &self.pods,
            volumes: &self.volumes,
        }
    }
}

fn object(api: &str, kind: &str, name: &str) -> Value {
    json!({"apiVersion": api, "kind": kind, "metadata": {
        "name": name, "uid": format!("{name}-uid"), "namespace": "fixture"
    }})
}

fn owner(object: &mut Value, api: &str, kind: &str, name: &str) {
    object["metadata"]["ownerReferences"] = json!([{
        "apiVersion": api, "kind": kind, "name": name, "uid": format!("{name}-uid")
    }]);
}

fn page(api: &str, kind: &str, items: Vec<Value>) -> Value {
    json!({"apiVersion": api, "kind": format!("{kind}List"),
           "metadata": {"resourceVersion": "7"}, "items": items})
}

#[tokio::test]
async fn census_requires_complete_lists_and_exact_attribution() {
    let claim = object(CLAIM_API, "SandboxClaim", "claim");
    let mut member = object(NATIVE_API, "Sandbox", "member");
    // UID membership attributes the member even when the owner kind is not projected.
    owner(&mut member, "other/v2", "Other", "claim");
    member["metadata"]["ownerReferences"]
        .as_array_mut()
        .unwrap()
        .insert(
            0,
            json!({"apiVersion":"other/v2","kind":"Other","name":"foreign","uid":"foreign-uid"}),
        );
    member["metadata"]["annotations"][ORIGIN] = json!("not read");
    let foreign = object(NATIVE_API, "Sandbox", "foreign");
    let mut pod = object("v1", "Pod", "member-pod");
    owner(&mut pod, NATIVE_API, "Sandbox", "member");
    pod["metadata"]["ownerReferences"]
        .as_array_mut()
        .unwrap()
        .insert(
            0,
            json!({"apiVersion":"other/v2","kind":"Other","name":"foreign","uid":"foreign-uid"}),
        );
    pod["metadata"]["annotations"][ORIGIN] = json!("not read");
    let mut live_foreign = object("v1", "Pod", "foreign-pod");
    owner(&mut live_foreign, NATIVE_API, "Sandbox", "foreign");
    let mut other_owner = object("v1", "Pod", "other-pod");
    owner(&mut other_owner, "other/v2", "Sandbox", "gone");
    let mut other_kind = object("v1", "Pod", "other-kind");
    owner(&mut other_kind, NATIVE_API, "Other", "gone");
    let mut volume = object("v1", "PersistentVolumeClaim", "home-member");
    volume["metadata"]["annotations"][ORIGIN] = json!("not read");
    let scope = BTreeSet::from(["sbx_scope".to_owned()]);
    for orphan in [false, true] {
        let mut pods = vec![
            pod.clone(),
            live_foreign.clone(),
            other_owner.clone(),
            other_kind.clone(),
        ];
        if orphan {
            let mut unowned = object("v1", "Pod", "orphan-pod");
            owner(&mut unowned, NATIVE_API, "Sandbox", "gone");
            unowned["metadata"]["ownerReferences"].as_array_mut().unwrap().insert(0,
                json!({"apiVersion":"other/v2","kind":"Other","name":"foreign","uid":"foreign-uid"}));
            pods.push(unowned);
        }
        let mut script = vec![
            (
                Method::GET,
                CLAIMS,
                page(CLAIM_API, "SandboxClaim", vec![claim.clone()]),
            ),
            (
                Method::GET,
                MEMBERS,
                page(NATIVE_API, "Sandbox", vec![member.clone(), foreign.clone()]),
            ),
            (Method::GET, PODS, page("v1", "Pod", pods)),
        ];
        if !orphan {
            script.push((
                Method::GET,
                VOLUMES,
                page("v1", "PersistentVolumeClaim", vec![volume.clone()]),
            ));
        }
        let (client, done) = fixture(script);
        let resources = Resources::new(client);
        let result = sandbox_census(
            resources.view(),
            &scope,
            |raw| {
                Ok::<_, &'static str>(Some(CensusClaim {
                    name: raw.name_any(),
                    uid: raw.uid().unwrap(),
                    sandbox_id: "sbx_scope".into(),
                }))
            },
            |_| panic!("already attributed"),
        )
        .await;
        if orphan {
            assert!(matches!(result, Err(CensusError::Inventory(
                cma_sandbox_adapter::native_cleanup_inventory::CleanupInventoryError::Unavailable(
                    "a native Pod outlived its Sandbox and cannot be attributed"
                )
            ))));
        } else {
            assert_eq!(
                result.ok().unwrap(),
                [
                    "claim:claim",
                    "sandbox:member",
                    "pod:member-pod",
                    "pvc:home-member"
                ]
            );
        }
        done();
    }
}

#[tokio::test]
async fn census_uses_origin_only_when_direct_evidence_is_insufficient() {
    let scope = BTreeSet::from([String::new(), "sbx_scope".to_owned()]);
    for (direct, origin, expected, origin_calls) in [
        (Some("sbx_scope"), Some("bad"), Ok(true), 0),
        (Some(""), Some("scoped"), Ok(true), 1),
        (Some("sbx_foreign"), Some("scoped"), Ok(true), 1),
        (Some("sbx_foreign"), Some("foreign"), Ok(false), 1),
        (Some(""), Some("foreign"), Err("malformed"), 1),
        (Some(""), Some("bad"), Err("bad origin"), 1),
        (None, Some("foreign"), Ok(false), 1),
        (None, None, Ok(false), 0),
    ] {
        let mut member = object(NATIVE_API, "Sandbox", "member");
        if let Some(direct) = direct {
            member["metadata"]["annotations"]["cma/sandbox"] = json!(direct);
        }
        if let Some(origin) = origin {
            member["metadata"]["annotations"][ORIGIN] = json!(origin);
        }
        let mut script = vec![
            (Method::GET, CLAIMS, page(CLAIM_API, "SandboxClaim", vec![])),
            (
                Method::GET,
                MEMBERS,
                page(NATIVE_API, "Sandbox", vec![member]),
            ),
        ];
        if expected.is_ok() {
            script.extend([
                (Method::GET, PODS, page("v1", "Pod", vec![])),
                (
                    Method::GET,
                    VOLUMES,
                    page("v1", "PersistentVolumeClaim", vec![]),
                ),
            ]);
        }
        let (client, done) = fixture(script);
        let resources = Resources::new(client);
        let seen = RefCell::new(Vec::new());
        let result = sandbox_census(
            resources.view(),
            &scope,
            |_| panic!("no Claims"),
            |encoded| {
                seen.borrow_mut().push(encoded.to_owned());
                match encoded {
                    "scoped" => Ok("sbx_scope".into()),
                    "foreign" => Ok("sbx_foreign".into()),
                    _ => Err("bad origin"),
                }
            },
        )
        .await;
        match (expected, result) {
            (Ok(true), Ok(rows)) => assert_eq!(rows, ["sandbox:member"]),
            (Ok(false), Ok(rows)) => assert!(rows.is_empty()),
            (Err("bad origin"), Err(CensusError::Authority("bad origin"))) => {}
            (Err("malformed"), Err(CensusError::Inventory(
                cma_sandbox_adapter::native_cleanup_inventory::CleanupInventoryError::Unavailable(
                    "native Sandbox ID is invalid and cannot be attributed"
                )
            ))) => {}
            _ => panic!("unexpected census result for {direct:?} and {origin:?}"),
        }
        assert_eq!(
            seen.into_inner(),
            origin.into_iter().take(origin_calls).collect::<Vec<_>>()
        );
        done();
    }
}
