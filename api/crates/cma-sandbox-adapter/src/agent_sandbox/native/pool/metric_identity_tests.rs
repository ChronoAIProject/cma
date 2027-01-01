use super::*;
use crate::agent_sandbox::native::pool::runtime_tests::{client, request};
use crate::{HomeVolumeAttachment, RuntimeHandle};
const POD: &str = "/api/v1/namespaces/cma-test/pods/warm-member";
async fn setup() -> (Fixture, HomeVolumeAttachment, RuntimeHandle) {
    let fixture = Fixture::new().await;
    let claim = assigned_spec(&fixture, &spec()).await;
    let home = adopted(&fixture, &claim).await;
    let handle = client(&fixture, false)
        .admit_pool_runtime(&claim, &home, &request(&home, 1))
        .await
        .unwrap();
    {
        let mut state = fixture.state.lock().unwrap();
        let mut pod_spec = state.rows[MEMBER]["spec"]["podTemplate"]["spec"].clone();
        pod_spec["volumes"] =
            json!([{"name":"home","persistentVolumeClaim":{"claimName":"home-warm-member"}}]);
        state.rows.insert(POD.into(), json!({"apiVersion":"v1","kind":"Pod",
            "metadata":{"name":"warm-member","namespace":"cma-test","uid":"pod-uid",
                "labels":{"cma/control-plane":"cma-test","agents.x-k8s.io/sandbox-name-hash":crate::agent_sandbox::pods::name_hash("warm-member")},
                "ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox","name":"warm-member","uid":"member-uid","controller":true}]},
            "spec":pod_spec,
            "status":{"phase":"Running","podIP":"10.0.0.2","conditions":[{"type":"Ready","status":"True"}],
                "containerStatuses":[{"name":"runtime","image":"runtime","imageID":"sha256:fixture","ready":true,"restartCount":0,"containerID":"containerd://first","state":{"running":{}}}]}}));
        state.calls.clear();
    }
    (fixture, home, handle)
}
fn readonly(fixture: &Fixture) {
    assert!(fixture
        .state
        .lock()
        .unwrap()
        .calls
        .iter()
        .all(|(call, _)| call.starts_with("GET ")));
}
#[tokio::test]
async fn metrics_identity_accepts_cold_names_and_counts_multi_mount_home_once() {
    let (fixture, home, handle) = setup().await;
    let identity = client(&fixture, false)
        .metric_identity(&home, Some((&handle, 1)))
        .await
        .unwrap();
    assert_eq!(identity.pvc_uid, "pvc-uid");
    let runtime = identity.runtime.unwrap();
    assert_eq!(runtime.pod.pod_name, "warm-member");
    assert_eq!(
        runtime.pod.runtime_container_id.as_deref(),
        Some("containerd://first")
    );
    assert_eq!(runtime.cpu_limit_cores, Some(0.75));
    readonly(&fixture);
}
#[tokio::test]
async fn metrics_identity_keeps_verified_home_when_runtime_is_absent_or_replaced() {
    for change in ["deleted", "owner", "container", "generation"] {
        let (fixture, home, handle) = setup().await;
        {
            let mut state = fixture.state.lock().unwrap();
            match change {
                "deleted" => {
                    state.rows.remove(POD);
                }
                "owner" => {
                    state.rows.get_mut(POD).unwrap()["metadata"]["ownerReferences"][0]["uid"] =
                        json!("another")
                }
                "container" => {
                    state.rows.get_mut(POD).unwrap()["status"]["containerStatuses"][0]
                        ["containerID"] = json!("")
                }
                "generation" => {
                    state.rows.get_mut(MEMBER).unwrap()["metadata"]["annotations"]
                        ["cma/runtime-generation"] = json!("2")
                }
                _ => unreachable!(),
            }
        }
        let identity = client(&fixture, false)
            .metric_identity(&home, Some((&handle, 1)))
            .await
            .unwrap();
        assert_eq!(identity.pvc_uid, "pvc-uid");
        assert!(identity.runtime.is_none(), "{change}");
        readonly(&fixture);
    }
}
#[tokio::test]
async fn metrics_identity_refuses_reused_pvc_and_stale_persisted_receipts() {
    for change in ["pvc", "receipt", "owner", "deployment"] {
        let (fixture, mut home, handle) = setup().await;
        match change {
            "pvc" => {
                fixture.state.lock().unwrap().rows.get_mut(VOLUME).unwrap()["metadata"]["uid"] =
                    json!("replacement")
            }
            "receipt" => home.receipt.native_authority.as_mut().unwrap().pvc_uid = "stale".into(),
            "owner" => {
                fixture.state.lock().unwrap().rows.get_mut(MEMBER).unwrap()["metadata"]
                    ["ownerReferences"][0]["uid"] = json!("unassigned-pool")
            }
            "deployment" => {
                home.receipt
                    .native_authority
                    .as_mut()
                    .unwrap()
                    .claim
                    .request
                    .pool
                    .config_sha256 = "0".repeat(64)
            }
            _ => unreachable!(),
        }
        assert!(
            client(&fixture, false)
                .metric_identity(&home, Some((&handle, 1)))
                .await
                .is_err(),
            "{change}"
        );
        readonly(&fixture);
    }
}
#[tokio::test]
async fn metrics_identity_exposes_new_pod_and_container_incarnation_and_paused_home() {
    let (fixture, home, handle) = setup().await;
    let first = client(&fixture, false)
        .metric_identity(&home, Some((&handle, 1)))
        .await
        .unwrap();
    {
        let mut state = fixture.state.lock().unwrap();
        let pod = state.rows.get_mut(POD).unwrap();
        pod["metadata"]["uid"] = json!("new-pod-uid");
        pod["status"]["containerStatuses"][0]["containerID"] = json!("containerd://second");
        pod["status"]["containerStatuses"][0]["restartCount"] = json!(1);
    }
    let second = client(&fixture, false)
        .metric_identity(&home, Some((&handle, 1)))
        .await
        .unwrap();
    assert_ne!(first.runtime.unwrap().pod, second.runtime.unwrap().pod);
    let paused = client(&fixture, false)
        .metric_identity(&home, None)
        .await
        .unwrap();
    assert_eq!(paused.pvc_uid, first.pvc_uid);
    assert!(paused.runtime.is_none());
    readonly(&fixture);
}

#[tokio::test]
async fn metrics_candidates_prove_native_pool_or_claim_without_inventing_owner() {
    let (fixture, _, _) = setup().await;
    let page = client(&fixture, false)
        .metric_candidates(None)
        .await
        .unwrap();
    assert_eq!(page.items.len(), 1);
    assert!(!page.items[0].unassigned_pool);
    assert_eq!(page.items[0].pod.pod_name, "warm-member");
    assert_eq!(page.items[0].pvc_uid, "pvc-uid");
    let pool_path;
    {
        let mut state = fixture.state.lock().unwrap();
        pool_path = state
            .rows
            .keys()
            .find(|k| k.contains("/sandboxwarmpools/"))
            .unwrap()
            .clone();
        let pool = state.rows[&pool_path].clone();
        let member = state.rows.get_mut(MEMBER).unwrap();
        member["metadata"]["ownerReferences"] = json!([{"apiVersion":API_VERSION,"kind":"SandboxWarmPool","name":pool["metadata"]["name"],"uid":pool["metadata"]["uid"],"controller":true}]);
        let annotations = member["metadata"]["annotations"].as_object_mut().unwrap();
        annotations.remove("cma/sandbox");
        annotations.remove("cma/native-home-origin");
    }
    let page = client(&fixture, false)
        .metric_candidates(None)
        .await
        .unwrap();
    assert_eq!(page.items.len(), 1);
    assert!(page.items[0].unassigned_pool);
    {
        fixture
            .state
            .lock()
            .unwrap()
            .rows
            .get_mut(&pool_path)
            .unwrap()["metadata"]["uid"] = json!("replacement");
    }
    let page = client(&fixture, false)
        .metric_candidates(None)
        .await
        .unwrap();
    assert!(page.items.is_empty());
    assert_eq!(page.unproven, 1);
    readonly(&fixture);
}
#[tokio::test]
async fn metrics_candidates_reject_pvc_controller_reuse_and_unknown_container() {
    for change in ["volume", "container"] {
        let (fixture, _, _) = setup().await;
        {
            let mut state = fixture.state.lock().unwrap();
            if change == "volume" {
                state.rows.get_mut(VOLUME).unwrap()["metadata"]["ownerReferences"][0]["uid"] =
                    json!("replacement");
            } else {
                state.rows.get_mut(POD).unwrap()["spec"]["containers"][0]["name"] = json!("pause");
            }
        }
        let page = client(&fixture, false)
            .metric_candidates(None)
            .await
            .unwrap();
        assert!(page.items.is_empty());
        assert_eq!(page.unproven, 1);
        readonly(&fixture);
    }
}

#[tokio::test]
async fn wpv2_zero_list_mode_disables_pod_list_candidates_while_keeping_named_get_identity() {
    let (fixture, home, handle) = setup().await;
    fixture.reject_forbidden_lists();
    let zero_list = client(&fixture, false).with_zero_list_mode(true);
    assert!(matches!(
        zero_list.metric_candidates(None).await,
        Err(crate::AdapterError::Unavailable(_))
    ));
    assert!(
        fixture.state.lock().unwrap().calls.is_empty(),
        "zero-LIST metric_candidates must issue 0 Pod LIST calls"
    );
    let identity = zero_list
        .metric_identity(&home, Some((&handle, 1)))
        .await
        .unwrap();
    assert_eq!(identity.pvc_uid, "pvc-uid");
    assert_eq!(identity.runtime.unwrap().pod.pod_name, "warm-member");
    readonly(&fixture);
}
