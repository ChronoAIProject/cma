use super::*;
use crate::agent_sandbox::pool::runtime_tests::request;
use crate::agent_sandbox::{pods, resume_placement, AgentSandboxClient, OWNER_LABEL};
use serde_json::Value;

const PAUSE: &str = "cma/native-resume-pause-node";
const PLACEMENT: &str = "cma/native-resume-placement";
const PREFERRED: &str =
    "/spec/podTemplate/spec/affinity/nodeAffinity/preferredDuringSchedulingIgnoredDuringExecution";
const PODS: &str = "/api/v1/namespaces/cma-test/pods";
const PV: &str = "/api/v1/persistentvolumes/retained-pv";

fn legacy_preferences() -> Value {
    json!([
        {"weight": 50, "preference": {"matchExpressions": [
            {"key": "topology.kubernetes.io/zone", "operator": "In", "values": ["preferred-zone"]}
        ]}},
        {"weight": 100, "preference": {"matchFields": [
            {"key": "metadata.name", "operator": "In", "values": ["provider-node"]}
        ]}}
    ])
}

fn install_preferences(fixture: &Fixture, preferred: &Value) {
    fixture.state.lock().unwrap().rows.get_mut(MEMBER).unwrap()["spec"]["podTemplate"]["spec"]
        ["affinity"]["nodeAffinity"]["preferredDuringSchedulingIgnoredDuringExecution"] =
        preferred.clone();
}

fn runtime(fixture: &Fixture, enabled: bool) -> AgentSandboxClient {
    let mut config = fixture.client.config.clone();
    config.native_resume_placement_enabled = enabled;
    AgentSandboxClient::new(fixture.kubernetes.clone(), config, "fixture").unwrap()
}

fn supply_predecessor(fixture: &Fixture, claim: &str) {
    let pod = json!({
        "metadata": {"name":"old-pod", "namespace":"cma-test", "uid":"pod-uid",
            "labels": {OWNER_LABEL: "cma-test", pods::TRACKING_LABEL: pods::name_hash("warm-member")},
            "ownerReferences": [{"apiVersion":"agents.x-k8s.io/v1beta1", "kind":"Sandbox",
                "name":"warm-member", "uid":"member-uid", "controller":true}]},
        "spec": {"containers": [], "nodeName":"prior-node", "volumes":[{
            "name":"home", "persistentVolumeClaim":{"claimName":claim}}]}
    });
    let mut state = fixture.state.lock().unwrap();
    state.read_replies.push_back((
        PODS.into(),
        200,
        json!({"apiVersion":"v1","kind":"PodList","metadata":{},"items":[pod]}),
    ));
    let pvc = state.rows.get_mut(VOLUME).unwrap();
    pvc["spec"]["volumeName"] = json!("retained-pv");
    pvc["status"]["phase"] = json!("Bound");
    state.rows.insert(PV.into(), json!({"apiVersion":"v1","kind":"PersistentVolume", "metadata":{"name":"retained-pv","uid":"pv-uid"},
        "status":{"phase":"Bound"},"spec":{"claimRef":{"namespace":"cma-test","name":claim,"uid":"pvc-uid"},
        "csi":{"driver":"example.csi","volumeHandle":"volume-handle"}}}));
    state.rows.insert(attachment_path(), json!({"apiVersion":"storage.k8s.io/v1","kind":"VolumeAttachment",
        "metadata":{"uid":"attachment-uid"},"spec":{"attacher":"example.csi","nodeName":"prior-node","source":{"persistentVolumeName":"retained-pv"}},
        "status":{"attached":true}}));
}

fn attachment_path() -> String {
    let name = resume_placement::attachment_name("volume-handle", "example.csi", "prior-node");
    format!("/apis/storage.k8s.io/v1/volumeattachments/{name}")
}

#[tokio::test]
async fn flag_off_validates_and_resumes_a_member_with_existing_node_preferences() {
    let fixture = Fixture::new().await;
    let claim = assigned_spec(&fixture, &spec()).await;
    let home = adopted(&fixture, &claim).await;
    let previous = request(&home, 1);
    let next = request(&home, 2);
    let client = runtime(&fixture, false);
    let handle = client
        .admit_pool_runtime(&claim, &home, &previous)
        .await
        .unwrap();
    let preferred = legacy_preferences();
    install_preferences(&fixture, &preferred);
    assert!(client
        .validate_request(&handle, &previous)
        .await
        .unwrap()
        .is_some());
    client.suspend(&handle, &previous).await.unwrap();

    fixture
        .state
        .lock()
        .unwrap()
        .lose
        .push(format!("PATCH {MEMBER}"));
    assert!(client
        .resume_with_home(&handle, &previous, &next, &home)
        .await
        .is_err());
    fixture.state.lock().unwrap().calls.clear();
    client
        .resume_with_home(&handle, &previous, &next, &home)
        .await
        .unwrap();
    assert!(client
        .validate_request(&handle, &next)
        .await
        .unwrap()
        .is_some());
    let state = fixture.state.lock().unwrap();
    assert_eq!(state.rows[MEMBER].pointer(PREFERRED), Some(&preferred));
    assert!(state.calls.iter().all(|(call, _)| call.starts_with("GET ")));
}

#[tokio::test]
async fn matching_provider_term_stays_outside_cma_placement_ownership() {
    let fixture = Fixture::new().await;
    let claim = assigned_spec(&fixture, &spec()).await;
    let home = adopted(&fixture, &claim).await;
    let previous = request(&home, 1);
    let next = request(&home, 2);
    let client = runtime(&fixture, true);
    let handle = client
        .admit_pool_runtime(&claim, &home, &previous)
        .await
        .unwrap();
    let mut preferred = legacy_preferences();
    preferred[1]["preference"]["matchFields"][0]["values"] = json!(["prior-node"]);
    install_preferences(&fixture, &preferred);
    supply_predecessor(&fixture, &home.receipt.storage_reference);
    client.suspend(&handle, &previous).await.unwrap();
    client
        .resume_with_home(&handle, &previous, &next, &home)
        .await
        .unwrap();
    let state = fixture.state.lock().unwrap();
    let member = &state.rows[MEMBER];
    assert_eq!(member.pointer(PREFERRED), Some(&preferred));
    assert!(member["metadata"]["annotations"].get(PLACEMENT).is_none());
}

#[tokio::test]
async fn hinted_then_unhinted_resume_recovers_lost_ack_without_inheriting_placement() {
    let fixture = Fixture::new().await;
    let claim = assigned_spec(&fixture, &spec()).await;
    let home = adopted(&fixture, &claim).await;
    let first = request(&home, 1);
    let hinted = request(&home, 2);
    let unhinted = request(&home, 3);
    let client = runtime(&fixture, true);
    let handle = client
        .admit_pool_runtime(&claim, &home, &first)
        .await
        .unwrap();
    let legacy_terms = legacy_preferences();
    install_preferences(&fixture, &legacy_terms);
    supply_predecessor(&fixture, &home.receipt.storage_reference);
    client.suspend(&handle, &first).await.unwrap();
    assert!(
        fixture.state.lock().unwrap().rows[MEMBER]["metadata"]["annotations"][PAUSE].is_string()
    );
    fixture
        .state
        .lock()
        .unwrap()
        .lose
        .push(format!("PATCH {MEMBER}"));
    assert!(client
        .resume_with_home(&handle, &first, &hinted, &home)
        .await
        .is_err());
    let hinted_row = fixture.state.lock().unwrap().rows[MEMBER].clone();
    let old_annotation = hinted_row["metadata"]["annotations"][PLACEMENT].clone();
    let old_terms = hinted_row.pointer(PREFERRED).unwrap().clone();
    let original = legacy_terms.as_array().unwrap();
    assert_eq!(&old_terms.as_array().unwrap()[..original.len()], original);
    assert!(old_annotation.is_string());
    assert_eq!(
        old_terms[original.len()]["preference"]["matchFields"][0]["values"],
        json!(["prior-node"])
    );
    {
        let mut state = fixture.state.lock().unwrap();
        state.rows.remove(&attachment_path());
        state.calls.clear();
    }
    client
        .resume_with_home(&handle, &first, &hinted, &home)
        .await
        .unwrap();
    {
        let state = fixture.state.lock().unwrap();
        assert!(state
            .calls
            .iter()
            .all(|(call, _)| call.starts_with("GET ") && !call.contains("volumeattachments")));
    }

    // Capture another exact predecessor. Its old attachment vanishes before admission.
    supply_predecessor(&fixture, &home.receipt.storage_reference);
    client.suspend(&handle, &hinted).await.unwrap();
    {
        let mut state = fixture.state.lock().unwrap();
        state.rows.remove(&attachment_path());
        state.lose.push(format!("PATCH {MEMBER}"));
        state.calls.clear();
    }
    assert!(client
        .resume_with_home(&handle, &hinted, &unhinted, &home)
        .await
        .is_err());
    let clean = fixture.state.lock().unwrap().rows[MEMBER].clone();
    assert_eq!(
        clean["metadata"]["annotations"]["cma/runtime-generation"],
        "3"
    );
    assert!(clean["metadata"]["annotations"].get(PLACEMENT).is_none());
    assert!(clean["metadata"]["annotations"].get(PAUSE).is_none());
    assert_eq!(clean.pointer(PREFERRED), Some(&legacy_terms));
    {
        let state = fixture.state.lock().unwrap();
        let (_, patch) = state
            .calls
            .iter()
            .find(|(call, _)| call.starts_with("PATCH "))
            .unwrap();
        assert_eq!(
            patch["metadata"]["annotations"].get(PLACEMENT),
            Some(&Value::Null)
        );
        assert_eq!(patch.pointer(PREFERRED), Some(&legacy_terms));
    }
    fixture.state.lock().unwrap().calls.clear();
    runtime(&fixture, false)
        .resume_with_home(&handle, &hinted, &unhinted, &home)
        .await
        .unwrap();
    assert!(fixture
        .state
        .lock()
        .unwrap()
        .calls
        .iter()
        .all(|(call, _)| call.starts_with("GET ")));

    for (annotation, affinity) in [(Some(old_annotation), None), (None, Some(old_terms))] {
        let mut stale = clean.clone();
        if let Some(annotation) = annotation {
            stale["metadata"]["annotations"][PLACEMENT] = annotation;
        }
        if let Some(affinity) = affinity {
            stale["spec"]["podTemplate"]["spec"]["affinity"]["nodeAffinity"]
                ["preferredDuringSchedulingIgnoredDuringExecution"] = affinity;
        }
        {
            let mut state = fixture.state.lock().unwrap();
            state.rows.insert(MEMBER.into(), stale);
            state.calls.clear();
        }
        assert!(client
            .resume_with_home(&handle, &hinted, &unhinted, &home)
            .await
            .is_err());
        assert!(fixture
            .state
            .lock()
            .unwrap()
            .calls
            .iter()
            .all(|(call, _)| call.starts_with("GET ")));
    }
}
