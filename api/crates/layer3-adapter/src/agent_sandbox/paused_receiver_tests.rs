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
        pod_name: name.into(),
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
            "name":name, "uid":uid, "namespace":"cma-test", "ownerReferences":owners,
            "labels":{OWNER_LABEL:"cma-test", pods::TRACKING_LABEL:pods::name_hash(name)}},
            "status":{"phase":"Running","podIP":"192.0.2.2",
                "conditions":[{"type":"Ready","status":"True"}]}})
    };
    let successor = pod("successor-pod-uid", true);
    let mut foreign = pod("original-pod-uid", true);
    foreign["metadata"]["namespace"] = json!("foreign");
    for (remaining, expected) in [
        (
            (200, foreign),
            AdapterError::Rejected("native Pod is outside its namespace".into()),
        ),
        (
            (200, pod("original-pod-uid", false)),
            AdapterError::Unavailable("Revive predecessor Pod remains present".into()),
        ),
        (
            (200, pod("unowned-pod-uid", false)),
            AdapterError::Unavailable("Revive successor Pod is absent".into()),
        ),
        (
            (404, missing()),
            AdapterError::Unavailable("Revive successor Pod is absent".into()),
        ),
    ] {
        let fixture = Fixture::start(vec![(200, member.clone()), remaining]).await;
        assert_eq!(
            fixture
                .client
                .observe_replacement_receiver(&handle, &captured, "logical-sandbox", 3)
                .await
                .err(),
            Some(expected),
        );
        let calls = fixture.calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert!(calls[1].0.contains(&format!("/pods/{name}")));
        assert!(calls
            .iter()
            .all(|(line, _)| !line.contains("labelSelector")));
    }

    let mut first_boot = captured.clone();
    first_boot.runtime_generation = Some(1);
    // Both successful ImageUpdate and Revive use this physical successor check.
    let fixture = Fixture::start(vec![
        (200, member.clone()),
        (200, pod(&first_boot.pod_uid, true)),
        (200, member.clone()),
    ])
    .await;
    assert!(fixture
        .client
        .observe_replacement_receiver(&handle, &first_boot, "logical-sandbox", 3)
        .await
        .is_err());
    first_boot.pod_name = "first-boot-pod".into();
    let mut captured_pod = pod(&first_boot.pod_uid, true);
    captured_pod["metadata"]["name"] = json!(first_boot.pod_name);
    let fixture = Fixture::start(vec![
        (200, member.clone()),
        (200, successor.clone()),
        (200, captured_pod),
        (200, member.clone()),
    ])
    .await;
    assert!(fixture
        .client
        .observe_replacement_receiver(&handle, &first_boot, "logical-sandbox", 3)
        .await
        .is_err());
    assert!(fixture
        .calls
        .lock()
        .unwrap()
        .iter()
        .any(|(path, _)| path.contains("/pods/first-boot-pod")));

    let fixture =
        Fixture::start(vec![(200, member.clone()), (200, successor), (200, member)]).await;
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
async fn direct_pod_absence_preserves_identity_and_version() {
    const NAME: &str = "member-pod";
    const MEMBER: &str = "member-uid";
    const CAPTURED: &str = "original-pod-uid";
    let foreign_owner = json!({
        "apiVersion": "agents.x-k8s.io/v1beta1", "kind": "Sandbox",
        "name": "foreign", "uid": "foreign-uid", "controller": true
    });
    let member_owner = json!({
        "apiVersion": "v1", "kind": "ConfigMap",
        "name": "observed-owner", "uid": MEMBER, "controller": false
    });
    let pod = |namespace: &str, uid: Option<&str>, version: Option<&str>, owners: Vec<Value>| {
        json!({"apiVersion": "v1", "kind": "Pod", "metadata": {
            "name": NAME, "namespace": namespace, "uid": uid,
            "resourceVersion": version, "ownerReferences": owners
        }})
    };
    for (version, expected) in [
        (None, "absent-get"),
        (Some(""), "absent-get"),
        (Some("0"), "absent-get"),
        (Some("00"), "00"),
        (Some("report-7"), "report-7"),
    ] {
        let fixture = Fixture::start(vec![(200, pod("cma-test", None, version, vec![]))]).await;
        assert_eq!(
            fixture
                .client
                .pools
                .pod_absence_version(NAME, MEMBER, None)
                .await
                .unwrap()
                .as_deref(),
            Some(expected),
        );
        let calls = fixture.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert!(calls[0]
            .0
            .starts_with("GET /api/v1/namespaces/cma-test/pods/member-pod "));
    }
    for response in [
        pod(
            "cma-test",
            Some(CAPTURED),
            Some("42"),
            vec![foreign_owner.clone()],
        ),
        pod(
            "cma-test",
            Some("replacement"),
            Some("42"),
            vec![foreign_owner, member_owner.clone()],
        ),
    ] {
        let fixture = Fixture::start(vec![(200, response)]).await;
        assert_eq!(
            fixture
                .client
                .pools
                .pod_absence_version(NAME, MEMBER, Some(CAPTURED))
                .await
                .unwrap(),
            None,
        );
    }
    let foreign = pod("foreign", Some(CAPTURED), Some("42"), vec![member_owner]);
    let fixture = Fixture::start(vec![(200, foreign)]).await;
    assert_eq!(
        fixture
            .client
            .pools
            .pod_absence_version(NAME, MEMBER, Some(CAPTURED))
            .await
            .unwrap_err(),
        AdapterError::Rejected("native Pod is outside its namespace".into()),
    );
    let fixture = Fixture::start(vec![(404, missing())]).await;
    assert_eq!(
        fixture
            .client
            .pools
            .pod_absence_version(NAME, MEMBER, Some(CAPTURED))
            .await
            .unwrap()
            .as_deref(),
        Some("absent-get"),
    );
}

#[tokio::test]
async fn paused_receiver_requires_complete_absence_of_captured_and_member_pods() {
    let (_, mut member, _) = retained(2, None);
    member["spec"]["operatingMode"] = json!("Suspended");
    let handle = runtime(&member);
    let name = member["metadata"]["name"].as_str().unwrap().to_owned();
    let binding = PodBinding {
        sandbox_name: name.clone(),
        sandbox_uid: "original-crd".into(),
        pod_name: name.clone(),
        pod_uid: "original-pod-uid".into(),
        pod_ip: "192.0.2.1".parse().unwrap(),
        runtime_generation: Some(2),
        runtime_container_id: None,
        runtime_restart_count: None,
    };
    let pod = |uid: &str, references: Vec<Value>| {
        json!({"apiVersion":"v1", "kind":"Pod", "metadata":{
            "name":name, "uid":uid, "namespace":"cma-test", "ownerReferences":references}})
    };
    let owner = json!({"apiVersion":"agents.x-k8s.io/v1beta1", "kind":"Sandbox",
        "name":binding.sandbox_name, "uid":"original-crd", "controller":true});

    for surviving in [
        pod("original-pod-uid", vec![]),
        pod("replacement-pod-uid", vec![owner]),
    ] {
        let fixture = Fixture::start(vec![(200, member.clone()), (200, surviving)]).await;
        assert!(fixture
            .client
            .verify_paused_receiver_absent(&handle, &binding, "logical-sandbox", 2)
            .await
            .is_err());
        let calls = fixture.calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert!(calls[1].0.contains(&format!("/pods/{name}")));
        assert!(calls
            .iter()
            .all(|(line, _)| !line.contains("labelSelector")));
    }

    let failed = json!({"apiVersion":"v1","kind":"Status","status":"Failure",
        "reason":"InternalError","code":500,"message":"synthetic pod read failure"});
    let fixture = Fixture::start(vec![(200, member.clone()), (500, failed)]).await;
    assert!(fixture
        .client
        .verify_paused_receiver_absent(&handle, &binding, "logical-sandbox", 2)
        .await
        .is_err());

    let fixture = Fixture::start(vec![
        (200, member.clone()),
        (200, pod("unrelated-pod", vec![])),
        (200, member),
    ])
    .await;
    assert!(fixture
        .client
        .verify_paused_receiver_absent(&handle, &binding, "logical-sandbox", 1)
        .await
        .is_err());
    assert!(fixture.calls.lock().unwrap().is_empty());
    fixture
        .client
        .verify_paused_receiver_absent(&handle, &binding, "logical-sandbox", 2)
        .await
        .unwrap();
}

#[tokio::test]
async fn committed_pause_proves_an_older_boot_only_after_both_pod_names_are_absent() {
    let (_, mut member, _) = retained(2, None);
    member["spec"]["operatingMode"] = json!("Suspended");
    let handle = runtime(&member);
    let name = member["metadata"]["name"].as_str().unwrap();
    let first_boot = PodBinding {
        sandbox_name: name.into(),
        sandbox_uid: "original-crd".into(),
        pod_name: "first-boot-pod".into(),
        pod_uid: "first-boot-uid".into(),
        pod_ip: "192.0.2.1".parse().unwrap(),
        runtime_generation: Some(1),
        runtime_container_id: None,
        runtime_restart_count: None,
    };
    let surviving = json!({
        "apiVersion":"v1", "kind":"Pod",
        "metadata":{"name":first_boot.pod_name,"namespace":"cma-test","uid":first_boot.pod_uid}
    });
    for response in [
        (200, surviving),
        (
            403,
            json!({
                "apiVersion":"v1","kind":"Status","status":"Failure","reason":"Forbidden","code":403
            }),
        ),
    ] {
        let fixture = Fixture::start(vec![(200, member.clone()), (404, missing()), response]).await;
        assert!(fixture
            .client
            .verify_paused_receiver_absent(&handle, &first_boot, "logical-sandbox", 2)
            .await
            .is_err());
    }
    let mut wrong_member = first_boot.clone();
    wrong_member.sandbox_uid = "other-immutable-member".into();
    let fixture = Fixture::start(vec![]).await;
    assert!(fixture
        .client
        .verify_paused_receiver_absent(&handle, &wrong_member, "logical-sandbox", 2)
        .await
        .is_err());
    assert!(fixture.calls.lock().unwrap().is_empty());

    let fixture = Fixture::start(vec![
        (200, member.clone()),
        (404, missing()),
        (404, missing()),
        (200, member),
    ])
    .await;
    fixture
        .client
        .verify_paused_receiver_absent(&handle, &first_boot, "logical-sandbox", 2)
        .await
        .expect("committed second Pause must settle its absent first-boot receiver");
    let calls = fixture.calls.lock().unwrap();
    assert_eq!(calls.len(), 4);
    assert!(calls[2].0.contains("/pods/first-boot-pod"));
}
