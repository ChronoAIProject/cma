use super::super::NATIVE_HOME_ANNOTATION;
use super::super::{
    fixture::Fixture,
    home_tests::{adopted, assigned_spec, MEMBER, VOLUME},
    tests::spec,
};
use cma_sandbox_contract::error::AdapterError;
use cma_runtime_wire::home_volume::HomeVolumeMode;
use serde_json::{json, Value};
use std::collections::BTreeSet;

const PODS: &str = "/api/v1/namespaces/cma-test/pods";
const VOLUMES: &str = "/api/v1/namespaces/cma-test/persistentvolumeclaims";
const SANDBOXES: &str = "/apis/agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxes";

fn owned_by(kind: &str, name: &str, uid: &str, owner: &str, owner_uid: &str) -> Value {
    json!({"apiVersion": "v1", "kind": kind, "metadata": {
        "name": name, "namespace": "cma-test", "uid": uid, "resourceVersion": "300",
        "ownerReferences": [{"apiVersion": "agents.x-k8s.io/v1beta1", "kind": "Sandbox",
            "name": owner, "uid": owner_uid, "controller": true}]}})
}

/// A claimed, adopted native Sandbox whose member carries its CMA Sandbox.
async fn assigned() -> (Fixture, super::super::NativePoolClaim, BTreeSet<String>) {
    let fixture = Fixture::new().await;
    let mut spec = spec();
    spec.home.mode = HomeVolumeMode::NativeVctEmptyV1;
    spec.home.template_name.clear();
    spec.home.template_generation.clear();
    let claim = assigned_spec(&fixture, &spec).await;
    adopted(&fixture, &claim).await;
    let sandbox_id = claim.request.home.sandbox_id.clone();
    // Member Sandboxes live in the core agents API group, not the extensions
    // group `Fixture::edit` addresses.
    fixture
        .state
        .lock()
        .unwrap()
        .rows
        .get_mut(MEMBER)
        .expect("the adopted member")["metadata"]["annotations"]["cma/sandbox"] = json!(sandbox_id);
    (fixture, claim, BTreeSet::from([sandbox_id]))
}

#[tokio::test]
async fn the_census_attributes_every_kind_to_its_sandbox_and_survives_a_lost_claim() {
    let (fixture, claim, scope) = assigned().await;
    let present = fixture.client.sandbox_census(&scope).await.unwrap();
    for resource in [
        format!("claim:{}", claim.name),
        "sandbox:warm-member".to_owned(),
        "pvc:home-warm-member".to_owned(),
    ] {
        assert!(present.contains(&resource), "{resource} in {present:?}");
    }
    // Another Sandbox has none of them.
    let foreign = BTreeSet::from(["sbx_foreign".to_owned()]);
    assert!(fixture
        .client
        .sandbox_census(&foreign)
        .await
        .unwrap()
        .is_empty());
    // With the Claim gone, the orphaned member and its PVC are still found.
    fixture
        .state
        .lock()
        .unwrap()
        .rows
        .retain(|path, _| !path.contains("/sandboxclaims/"));
    let orphaned = fixture.client.sandbox_census(&scope).await.unwrap();
    assert!(!orphaned
        .iter()
        .any(|resource| resource.starts_with("claim:")));
    for resource in ["sandbox:warm-member", "pvc:home-warm-member"] {
        assert!(
            orphaned.contains(&resource.to_owned()),
            "{resource} in {orphaned:?}"
        );
    }
}

/// The scoped member's UID, after removing its Claim, member and exact Home so
/// that nothing but an owner reference could link a child to the scope. A
/// live foreign member keeps its own Pod throughout.
fn without_parents(fixture: &Fixture) -> String {
    let mut state = fixture.state.lock().unwrap();
    let member_uid = state.rows[MEMBER]["metadata"]["uid"]
        .as_str()
        .unwrap()
        .to_owned();
    state
        .rows
        .retain(|path, _| path != MEMBER && path != VOLUME && !path.contains("/sandboxclaims/"));
    state.rows.insert(
        format!("{SANDBOXES}/foreign"),
        json!({"apiVersion": "agents.x-k8s.io/v1beta1", "kind": "Sandbox", "metadata": {
            "name": "foreign", "namespace": "cma-test", "uid": "foreign-member",
            "resourceVersion": "300"}}),
    );
    state.rows.insert(
        format!("{PODS}/foreign"),
        owned_by("Pod", "foreign", "foreign-pod", "foreign", "foreign-member"),
    );
    member_uid
}

#[tokio::test]
async fn an_owner_reference_only_pod_without_its_sandbox_holds_the_census_alone() {
    let (fixture, _claim, scope) = assigned().await;
    let member_uid = without_parents(&fixture);
    assert!(fixture
        .client
        .sandbox_census(&scope)
        .await
        .unwrap()
        .is_empty());
    let pod = format!("{PODS}/warm-member-0");
    fixture.state.lock().unwrap().rows.insert(
        pod.clone(),
        owned_by(
            "Pod",
            "warm-member-0",
            "pod-uid",
            "warm-member",
            &member_uid,
        ),
    );
    assert!(fixture.client.sandbox_census(&scope).await.is_err());
    fixture.state.lock().unwrap().rows.remove(&pod);
    // A fresh complete census permits progress; the foreign Pod is untouched.
    assert!(fixture
        .client
        .sandbox_census(&scope)
        .await
        .unwrap()
        .is_empty());
    assert!(fixture
        .state
        .lock()
        .unwrap()
        .rows
        .contains_key(&format!("{PODS}/foreign")));
}

#[tokio::test]
async fn an_owner_reference_only_pvc_without_its_sandbox_holds_the_census_alone() {
    let (fixture, _claim, scope) = assigned().await;
    let member_uid = without_parents(&fixture);
    let volume = format!("{VOLUMES}/scratch-warm-member");
    fixture.state.lock().unwrap().rows.insert(
        volume.clone(),
        owned_by(
            "PersistentVolumeClaim",
            "scratch-warm-member",
            "pvc-uid",
            "warm-member",
            &member_uid,
        ),
    );
    assert!(fixture.client.sandbox_census(&scope).await.is_err());
    fixture.state.lock().unwrap().rows.remove(&volume);
    assert!(fixture
        .client
        .sandbox_census(&scope)
        .await
        .unwrap()
        .is_empty());
    assert!(fixture
        .state
        .lock()
        .unwrap()
        .rows
        .contains_key(&format!("{PODS}/foreign")));
}

#[tokio::test]
async fn a_failed_first_list_or_later_page_is_never_a_smaller_census() {
    let (fixture, claim, scope) = assigned().await;
    let failure = json!({"apiVersion": "v1", "kind": "Status", "status": "Failure",
        "message": "synthetic listing failure", "code": 500});
    // The first listing of the census fails.
    fixture
        .state
        .lock()
        .unwrap()
        .list_replies
        .push_back((500, failure.clone()));
    assert!(fixture.client.sandbox_census(&scope).await.is_err());
    // A later page of a later kind fails after earlier pages succeeded.
    {
        let mut state = fixture.state.lock().unwrap();
        state.list_replies.push_back((
            200,
            json!({"apiVersion": "extensions.agents.x-k8s.io/v1beta1", "kind": "SandboxClaimList",
                "metadata": {"resourceVersion": "400"}, "items": []}),
        ));
        state.list_replies.push_back((
            200,
            json!({"apiVersion": "v1", "kind": "PersistentVolumeClaimList",
                "metadata": {"resourceVersion": "400", "continue": "next-page"}, "items": []}),
        ));
        state.list_replies.push_back((500, failure));
    }
    assert!(fixture.client.sandbox_census(&scope).await.is_err());
    assert!(fixture.state.lock().unwrap().list_replies.is_empty());
    // With every listing complete again, the census reports the scope.
    let present = fixture.client.sandbox_census(&scope).await.unwrap();
    assert!(
        present.contains(&format!("claim:{}", claim.name)),
        "{present:?}"
    );
}

#[tokio::test]
async fn unreadable_or_invalid_home_origin_blocks_each_kind_until_attributed() {
    let (fixture, _, scope) = assigned().await;
    let encoded_origin = fixture.state.lock().unwrap().rows[MEMBER]["metadata"]["annotations"]
        [NATIVE_HOME_ANNOTATION]
        .as_str()
        .unwrap()
        .to_owned();
    let mut invalid = serde_json::from_str::<super::NativePoolHomeOrigin>(&encoded_origin).unwrap();
    invalid.claim.request.home.sandbox_id.clear();
    let invalid_origin = serde_json::to_string(&invalid).unwrap();
    let unrelated = BTreeSet::from(["sbx_foreign".to_owned()]);
    without_parents(&fixture);
    for (endpoint, api, kind, key) in [
        (SANDBOXES, "agents.x-k8s.io/v1beta1", "Sandbox", "sandbox"),
        (PODS, "v1", "Pod", "pod"),
        (VOLUMES, "v1", "PersistentVolumeClaim", "pvc"),
    ] {
        let path = format!("{endpoint}/unlinked");
        let mut object = json!({"apiVersion": api, "kind": kind, "metadata": {
            "name": "unlinked", "namespace": "cma-test", "uid": "unlinked-uid",
            "resourceVersion": "301"}});
        fixture
            .state
            .lock()
            .unwrap()
            .rows
            .insert(path.clone(), object.clone());
        assert!(fixture
            .client
            .sandbox_census(&scope)
            .await
            .unwrap()
            .is_empty());

        object["metadata"]["annotations"] = json!({NATIVE_HOME_ANNOTATION: &encoded_origin});
        fixture
            .state
            .lock()
            .unwrap()
            .rows
            .insert(path.clone(), object.clone());
        assert!(fixture
            .client
            .sandbox_census(&unrelated)
            .await
            .unwrap()
            .is_empty());
        assert_eq!(
            fixture.client.sandbox_census(&scope).await.unwrap(),
            vec![format!("{key}:unlinked")]
        );

        for invalid in ["{", &invalid_origin] {
            object["metadata"]["annotations"] = json!({NATIVE_HOME_ANNOTATION: invalid});
            fixture
                .state
                .lock()
                .unwrap()
                .rows
                .insert(path.clone(), object.clone());
            assert!(
                matches!(
                    fixture.client.sandbox_census(&scope).await,
                    Err(AdapterError::Unavailable(message)) if message.contains("cannot be attributed")
                ),
                "{kind}"
            );

            object["metadata"]["annotations"]["cma/sandbox"] = json!(scope.first().unwrap());
            fixture
                .state
                .lock()
                .unwrap()
                .rows
                .insert(path.clone(), object.clone());
            assert_eq!(
                fixture.client.sandbox_census(&scope).await.unwrap(),
                vec![format!("{key}:unlinked")]
            );
        }
        fixture.state.lock().unwrap().rows.remove(&path);
    }
}

#[tokio::test]
async fn a_malformed_direct_sandbox_annotation_blocks_absence_for_each_kind() {
    let (fixture, _, scope) = assigned().await;
    let origin = fixture.state.lock().unwrap().rows[MEMBER]["metadata"]["annotations"]
        [NATIVE_HOME_ANNOTATION]
        .clone();
    assert!(origin.is_string());
    without_parents(&fixture);
    for (endpoint, api, kind, key) in [
        (SANDBOXES, "agents.x-k8s.io/v1beta1", "Sandbox", "sandbox"),
        (PODS, "v1", "Pod", "pod"),
        (VOLUMES, "v1", "PersistentVolumeClaim", "pvc"),
    ] {
        let path = format!("{endpoint}/unlinked");
        let mut row = json!({"apiVersion": api, "kind": kind, "metadata": {
            "name": "unlinked", "namespace": "cma-test", "uid": "unlinked-uid",
            "resourceVersion": "301", "annotations": {}
        }});
        for malformed in ["", " "] {
            row["metadata"]["annotations"]["cma/sandbox"] = json!(malformed);
            fixture
                .state
                .lock()
                .unwrap()
                .rows
                .insert(path.clone(), row.clone());
            assert!(matches!(
                fixture.client.sandbox_census(&scope).await,
                Err(AdapterError::Unavailable(message)) if message.contains("native Sandbox ID is invalid")
            ));
        }

        row["metadata"]["annotations"]["cma/sandbox"] = json!("sbx_foreign");
        fixture
            .state
            .lock()
            .unwrap()
            .rows
            .insert(path.clone(), row.clone());
        assert!(fixture
            .client
            .sandbox_census(&scope)
            .await
            .unwrap()
            .is_empty());

        row["metadata"]["annotations"]["cma/sandbox"] = json!("");
        row["metadata"]["annotations"][NATIVE_HOME_ANNOTATION] = origin.clone();
        fixture.state.lock().unwrap().rows.insert(path.clone(), row);
        assert_eq!(
            fixture.client.sandbox_census(&scope).await.unwrap(),
            vec![format!("{key}:unlinked")]
        );
        fixture.state.lock().unwrap().rows.remove(&path);
    }
}

#[tokio::test]
async fn exact_scoped_home_name_attributes_a_pvc_with_a_malformed_origin() {
    let (fixture, _, scope) = assigned().await;
    {
        let mut state = fixture.state.lock().unwrap();
        let volume = state.rows.get_mut(VOLUME).unwrap();
        volume["metadata"]
            .as_object_mut()
            .unwrap()
            .remove("ownerReferences");
        volume["metadata"]["annotations"] = json!({NATIVE_HOME_ANNOTATION: "{"});
    }
    assert!(fixture
        .client
        .sandbox_census(&scope)
        .await
        .unwrap()
        .contains(&"pvc:home-warm-member".to_owned()));
}

#[tokio::test]
async fn zero_list_mode_keeps_sandbox_census_working_while_blocking_claim_inventory() {
    let (fixture, claim, scope) = assigned().await;
    let zero_list = fixture.client.clone().with_zero_list_mode(true);
    assert!(matches!(
        zero_list.inventory_claims().await,
        Err(AdapterError::Unavailable(_))
    ));
    let present = zero_list.sandbox_census(&scope).await.unwrap();
    for resource in [
        format!("claim:{}", claim.name),
        "sandbox:warm-member".to_owned(),
        "pvc:home-warm-member".to_owned(),
    ] {
        assert!(present.contains(&resource), "{resource} in {present:?}");
    }
    let foreign = BTreeSet::from(["sbx_foreign".to_owned()]);
    assert!(zero_list.sandbox_census(&foreign).await.unwrap().is_empty());
}

#[test]
fn cleanup_error_preserves_all_inventory_error_routes() {
    use super::super::cleanup_inventory::cleanup_error;
    use crate::{
        claim_inventory_policy::InventoryPageError, native_cleanup_inventory::CleanupInventoryError,
    };
    let provider = serde_json::from_value::<kube::core::Status>(json!({
        "apiVersion": "v1", "kind": "Status", "status": "Failure",
        "code": 429, "reason": "TooManyRequests", "message": "fixture"
    }))
    .unwrap();
    for (error, expected) in [
        (
            CleanupInventoryError::Provider(kube::Error::Api(Box::new(provider))),
            AdapterError::AtCapacity("Kubernetes API throttled the request".into()),
        ),
        (
            CleanupInventoryError::Page(InventoryPageError::MissingIdentity),
            AdapterError::Rejected("native cleanup object has no UID".into()),
        ),
        (
            CleanupInventoryError::Rejected("fixture rejected"),
            AdapterError::Rejected("fixture rejected".into()),
        ),
        (
            CleanupInventoryError::Unavailable("fixture unavailable"),
            AdapterError::Unavailable("fixture unavailable".into()),
        ),
    ] {
        let actual = cleanup_error(error);
        assert_eq!(
            std::mem::discriminant(&actual),
            std::mem::discriminant(&expected)
        );
        assert_eq!(actual.to_string(), expected.to_string());
    }
}
