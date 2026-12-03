use super::suspension::{retained, runtime};
use super::*;

#[tokio::test]
async fn revived_receiver_requires_absent_predecessor_and_one_owned_successor() {
    let (_, mut member, _) = retained(3, None);
    member["spec"]["operatingMode"] = json!("Running");
    member["status"]["conditions"] =
        json!([{"type":"Ready","status":"True","observedGeneration":1}]);
    let handle = runtime(&member);
    let name = member["metadata"]["name"].as_str().unwrap();
    let captured = PodBinding {
        sandbox_name: name.into(),
        sandbox_uid: "original-crd".into(),
        pod_name: "original-pod".into(),
        pod_uid: "original-pod-uid".into(),
        pod_ip: "192.0.2.1".parse().unwrap(),
        runtime_generation: Some(2),
        runtime_container_id: None,
        runtime_restart_count: None,
    };
    let pod = |uid: &str, owned: bool| {
        let owners = if owned {
            json!([{"apiVersion":"agents.x-k8s.io/v1beta1", "kind":"Sandbox",
                "name":name, "uid":"original-crd", "controller":true}])
        } else {
            json!([])
        };
        json!({"apiVersion":"v1", "kind":"Pod", "metadata":{
            "name":uid, "uid":uid, "namespace":"cma-test", "ownerReferences":owners,
            "labels":{OWNER_LABEL:"cma-test", pods::TRACKING_LABEL:pods::name_hash(name)}},
            "status":{"phase":"Running","podIP":"192.0.2.2",
                "conditions":[{"type":"Ready","status":"True"}]}})
    };
    let page = |items: Vec<Value>, cursor: Option<&str>| {
        json!({"apiVersion":"v1", "kind":"PodList",
            "metadata":{"resourceVersion":"11", "continue":cursor}, "items":items})
    };
    let successor = pod("successor-pod-uid", true);
    for remaining in [
        pod("original-pod-uid", false),
        pod("another-member-pod", true),
    ] {
        let fixture = Fixture::start(vec![
            (200, member.clone()),
            (200, page(vec![successor.clone()], Some("next"))),
            (200, page(vec![remaining], None)),
        ])
        .await;
        assert!(fixture
            .client
            .observe_replacement_receiver(&handle, &captured, "logical-sandbox", 3)
            .await
            .is_err());
        let calls = fixture.calls.lock().unwrap();
        assert_eq!(calls.len(), 3);
        assert!(calls[2].0.contains("continue=next"));
        assert!(calls
            .iter()
            .all(|(line, _)| !line.contains("labelSelector")));
    }

    let fixture = Fixture::start(vec![
        (200, member.clone()),
        (200, page(vec![successor], None)),
        (200, member),
    ])
    .await;
    assert!(fixture
        .client
        .observe_replacement_receiver(&handle, &captured, "logical-sandbox", 2)
        .await
        .is_err());
    assert!(fixture.calls.lock().unwrap().is_empty());
    let observed = fixture
        .client
        .observe_replacement_receiver(&handle, &captured, "logical-sandbox", 3)
        .await
        .unwrap();
    assert_eq!(observed.pod_uid, "successor-pod-uid");
}

#[tokio::test]
async fn paused_receiver_requires_complete_absence_of_captured_and_member_pods() {
    let (_, mut member, _) = retained(2, None);
    member["spec"]["operatingMode"] = json!("Suspended");
    let handle = runtime(&member);
    let binding = PodBinding {
        sandbox_name: member["metadata"]["name"].as_str().unwrap().into(),
        sandbox_uid: "original-crd".into(),
        pod_name: "original-pod".into(),
        pod_uid: "original-pod-uid".into(),
        pod_ip: "192.0.2.1".parse().unwrap(),
        runtime_generation: Some(2),
        runtime_container_id: None,
        runtime_restart_count: None,
    };
    let pods = |items: Vec<Value>, cursor: Option<&str>| {
        json!({"apiVersion":"v1", "kind":"PodList",
            "metadata":{"resourceVersion":"11", "continue":cursor}, "items":items})
    };
    let pod = |uid: &str, references: Vec<Value>| {
        json!({"apiVersion":"v1", "kind":"Pod", "metadata":{
            "name":uid, "uid":uid, "namespace":"cma-test", "ownerReferences":references}})
    };
    let owner = json!({"apiVersion":"agents.x-k8s.io/v1beta1", "kind":"Sandbox",
        "name":binding.sandbox_name, "uid":"original-crd", "controller":true});

    for surviving in [
        pod("original-pod-uid", vec![]),
        pod("replacement-pod-uid", vec![owner]),
    ] {
        let fixture = Fixture::start(vec![
            (200, member.clone()),
            (200, pods(vec![], Some("next"))),
            (200, pods(vec![surviving], None)),
        ])
        .await;
        assert!(fixture
            .client
            .verify_paused_receiver_absent(&handle, &binding, "logical-sandbox", 2)
            .await
            .is_err());
        let calls = fixture.calls.lock().unwrap();
        assert_eq!(calls.len(), 3);
        assert!(calls[2].0.contains("continue=next"));
        assert!(calls
            .iter()
            .all(|(line, _)| !line.contains("labelSelector")));
    }

    let mut incomplete = pods(vec![], None);
    incomplete["metadata"]["resourceVersion"] = json!("12");
    let fixture = Fixture::start(vec![
        (200, member.clone()),
        (200, pods(vec![], Some("next"))),
        (200, incomplete),
    ])
    .await;
    assert!(fixture
        .client
        .verify_paused_receiver_absent(&handle, &binding, "logical-sandbox", 2)
        .await
        .is_err());

    let fixture = Fixture::start(vec![
        (200, member.clone()),
        (200, pods(vec![pod("unrelated-pod", vec![])], None)),
        (200, member),
    ])
    .await;
    assert!(fixture
        .client
        .verify_paused_receiver_absent(&handle, &binding, "logical-sandbox", 3)
        .await
        .is_err());
    assert!(fixture.calls.lock().unwrap().is_empty());
    fixture
        .client
        .verify_paused_receiver_absent(&handle, &binding, "logical-sandbox", 2)
        .await
        .unwrap();
}
