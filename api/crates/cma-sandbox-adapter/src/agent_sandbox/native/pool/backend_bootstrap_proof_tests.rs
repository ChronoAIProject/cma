use super::*;
use crate::agent_sandbox::native::pool::runtime_tests::ready_for_assignment;
use crate::agent_sandbox::native::pool::{
    fixture::prefix,
    read_fixture::{failure, Gate, Reads},
};
use std::{collections::BTreeMap, time::Duration};

fn set_pool_pod_image(fixture: &Fixture, image: &str) {
    let mut state = fixture.state.lock().unwrap();
    let pod = state.rows.get_mut(POD).unwrap();
    pod["spec"] = json!({"containers":[{"name":"runtime","image":image}]});
    pod["status"]["containerStatuses"][0]["imageID"] = json!(format!("docker-pullable://{image}"));
}

#[tokio::test]
async fn pool_image_provisions_from_admission_and_owned_pod_before_transport_binds() {
    for fail_delivery in [false, true] {
        let fresh = unadmitted(HomeVolumeMode::NativeVctEmptyV1).await;
        set_pool_pod_image(&fresh.fixture, &fresh.claim.request.pool.spec.image.uri);
        fresh.fixture.state.lock().unwrap().fail_exec = fail_delivery;
        start_unadmitted(&fresh.fixture);
        let backend =
            AgentSandboxBackend::new(client(&fresh.fixture, false), fresh.transport.clone());
        let result = backend
            .provision_with_home(fresh.request, &fresh.home)
            .await;
        assert_eq!(result.is_ok(), !fail_delivery, "{result:?}");
        let state = fresh.fixture.state.lock().unwrap();
        let calls: Vec<_> = state.calls.iter().map(|(call, _)| call.as_str()).collect();
        let patch = calls
            .iter()
            .position(|call| *call == format!("PATCH {MEMBER}"))
            .unwrap();
        let claim = format!("GET {}/sandboxclaims/{}", prefix(), fresh.claim.name);
        for admission in [claim, format!("GET {MEMBER}"), format!("GET {VOLUME}")] {
            assert!(calls[..patch].contains(&admission.as_str()), "{calls:?}");
        }
        let after = &calls[patch + 1..];
        assert_eq!(after.len(), 2, "{after:?}");
        for ready in [MEMBER, POD] {
            assert!(
                after.contains(&format!("GET {ready}").as_str()),
                "{after:?}"
            );
        }
        assert_eq!(state.assignments.len(), 1);
        assert_eq!(state.assignments[0].pod_uid, "original-pod");
        assert_eq!(
            fresh.transport.binds.lock().unwrap().len(),
            usize::from(!fail_delivery)
        );
    }
}

#[tokio::test]
async fn matching_pool_image_still_requires_the_admitted_member_and_live_policy() {
    for changed_member in [true, false] {
        let bound = bound(true).await;
        set_pool_pod_image(&bound.fixture, &bound.claim.request.pool.spec.image.uri);
        if changed_member {
            let mut state = bound.fixture.state.lock().unwrap();
            state.rows.get_mut(MEMBER).unwrap()["metadata"]["annotations"]
                ["cma/runtime-generation"] = json!("42");
        } else {
            bound.fixture.edit(
                "sandboxtemplates",
                &bound.claim.request.pool.template_name,
                |template| {
                    template["spec"]["networkPolicy"]["egress"] = json!([{}]);
                },
            );
        }
        let client = client(&bound.fixture, false);
        let ready = ready_for_assignment(&client, &bound.runtime).await;
        bound.fixture.state.lock().unwrap().calls.clear();
        assert!(client
            .assign_pool_runtime(&bound.runtime, &ready, &bound.request)
            .await
            .is_err());
        let state = bound.fixture.state.lock().unwrap();
        assert_eq!(state.assignments.len(), 1);
        assert_eq!(state.calls.len(), 2);
        assert!(state
            .calls
            .iter()
            .all(|(call, _)| call.contains("/sandboxtemplates/")
                || call.contains("/sandboxwarmpools/")));
    }
}

#[tokio::test]
async fn native_bootstrap_policy_and_graph_overlap_without_dispatch_on_either_failure() {
    let bound = bound(true).await;
    let ready = ready_for_assignment(&client(&bound.fixture, false), &bound.runtime).await;
    let template = format!(
        "{}/sandboxtemplates/{}",
        prefix(),
        bound.claim.request.pool.template_name
    );
    let pool = format!(
        "{}/sandboxwarmpools/{}",
        prefix(),
        bound.claim.request.pool.name
    );
    let claim = format!("{}/sandboxclaims/{}", prefix(), bound.claim.name);
    let pods = POD;
    let paths = [
        template.clone(),
        pool,
        claim.clone(),
        VOLUME.into(),
        pods.into(),
    ];
    // Both completion orders and either failed branch must retain policy-first
    // errors. A valid graph cannot dispatch while policy remains pending.
    for (policy_first, policy_fails, graph_fails) in [
        (false, true, false),
        (true, false, true),
        (false, true, true),
        (true, true, true),
    ] {
        let gates: BTreeMap<_, _> = paths.iter().map(|p| (p.clone(), Gate::new())).collect();
        let mut overrides = BTreeMap::new();
        if policy_fails {
            overrides.insert(template.clone(), failure(429));
        }
        if graph_fails {
            overrides.insert(claim.clone(), failure(403));
        }
        let reads = Reads::new(&bound.fixture, overrides, gates.clone());
        let client = crate::agent_sandbox::native::AgentSandboxClient::new(
            reads.client.clone(),
            bound.fixture.client.config.clone(),
            "fixture",
        )
        .unwrap();
        let runtime = bound.runtime.clone();
        let ready = ready.clone();
        let request = bound.request.clone();
        let mut task =
            tokio::spawn(
                async move { client.assign_pool_runtime(&runtime, &ready, &request).await },
            );
        for gate in gates.values() {
            gate.wait().await;
        }
        for (i, path) in paths.iter().enumerate() {
            if (i < 2) == policy_first {
                gates[path].respond();
            }
        }
        assert!(tokio::time::timeout(Duration::from_millis(25), &mut task)
            .await
            .is_err());
        assert_eq!(bound.fixture.state.lock().unwrap().assignments.len(), 1);
        for (i, path) in paths.iter().enumerate() {
            if (i < 2) != policy_first {
                gates[path].respond();
            }
        }
        let error = tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err();
        assert_eq!(
            matches!(error, AdapterError::AtCapacity(_)),
            policy_fails,
            "{error:?}"
        );
        assert_eq!(
            reads.calls.lock().unwrap().len(),
            6,
            "two policy and four graph reads, no assignment-entry read or bootstrap"
        );
        assert_eq!(bound.fixture.state.lock().unwrap().assignments.len(), 1);
    }
}

#[tokio::test]
async fn native_bootstrap_without_an_observed_pool_image_proves_before_and_after_dispatch() {
    for mode in [
        HomeVolumeMode::NativeVctEmptyV1,
        HomeVolumeMode::NativeVctFullHomeV2,
    ] {
        for explicit in [false, true] {
            let bound = bound_with_mode(explicit, mode).await;
            let client = client(&bound.fixture, false);
            let ready = ready_for_assignment(&client, &bound.runtime).await;
            for _ in 0..2 {
                bound.fixture.state.lock().unwrap().calls.clear();
                client
                    .assign_pool_runtime(&bound.runtime, &ready, &bound.request)
                    .await
                    .unwrap()
                    .unwrap();
                let state = bound.fixture.state.lock().unwrap();
                assert!(state
                    .calls
                    .iter()
                    .all(|(method, _)| method.starts_with("GET ")));
                // Explicit policy separately verifies both Pool and Template.
                assert_eq!(state.calls.len(), 8 + 2 * usize::from(explicit));
                for resource in ["/sandboxclaims/", "/persistentvolumeclaims/", "/pods"] {
                    assert_eq!(
                        state
                            .calls
                            .iter()
                            .filter(|(call, _)| call.contains(resource))
                            .count(),
                        2,
                        "{resource}"
                    );
                }
                assert_eq!(
                    state
                        .calls
                        .iter()
                        .filter(|(call, _)| call.contains("/sandboxes/"))
                        .count(),
                    2
                );
            }
            assert_eq!(bound.fixture.state.lock().unwrap().assignments.len(), 3);
        }
    }
}

const CHANGES: [&str; 9] = [
    "claim_uid",
    "claim_origin",
    "member_uid",
    "member_spec",
    "member_annotation",
    "pvc_uid",
    "pvc_layout",
    "pod_uid",
    "container",
];

fn mutation(bound: &Bound, change: &str) -> (String, String, serde_json::Value) {
    let (path, pointer, value) = match change {
        "claim_uid" => (
            format!(
                "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxclaims/{}",
                bound.claim.name
            ),
            "/metadata/uid",
            json!("replacement"),
        ),
        "claim_origin" => (
            format!(
                "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/cma-test/sandboxclaims/{}",
                bound.claim.name
            ),
            "/metadata/annotations/cma~1native-home-origin",
            json!("{}"),
        ),
        "member_uid" => (MEMBER.into(), "/metadata/uid", json!("replacement")),
        "member_spec" => (
            MEMBER.into(),
            "/spec/podTemplate/spec/containers/0/image",
            json!("replacement"),
        ),
        "member_annotation" => (
            MEMBER.into(),
            "/metadata/annotations/cma~1runtime-generation",
            json!("42"),
        ),
        "pvc_uid" => (VOLUME.into(), "/metadata/uid", json!("replacement")),
        "pvc_layout" => (
            VOLUME.into(),
            "/metadata/annotations/cma~1home-layout",
            json!("another-layout"),
        ),
        "pod_uid" => (POD.into(), "/metadata/uid", json!("replacement")),
        "container" => (
            POD.into(),
            "/status/containerStatuses/0/containerID",
            json!("containerd://replacement"),
        ),
        _ => unreachable!(),
    };
    (path, pointer.into(), value)
}

#[tokio::test]
async fn native_bootstrap_refuses_changed_live_authority_before_sending_credentials() {
    for change in CHANGES {
        let bound = bound(false).await;
        let client = client(&bound.fixture, false);
        let ready = ready_for_assignment(&client, &bound.runtime).await;
        let (path, pointer, value) = mutation(&bound, change);
        *bound
            .fixture
            .state
            .lock()
            .unwrap()
            .rows
            .get_mut(&path)
            .unwrap()
            .pointer_mut(&pointer)
            .unwrap() = value;
        assert!(
            client
                .assign_pool_runtime(&bound.runtime, &ready, &bound.request)
                .await
                .is_err(),
            "{change}"
        );
        assert_eq!(
            bound.fixture.state.lock().unwrap().assignments.len(),
            1,
            "{change}"
        );
    }
}

#[tokio::test]
async fn native_bootstrap_rechecks_all_authority_after_exec_before_binding_or_caching() {
    for change in CHANGES {
        let bound = bound(false).await;
        let mutation = mutation(&bound, change);
        let (path, pointer, _) = &mutation;
        let old = bound.fixture.state.lock().unwrap().rows[path]
            .pointer(pointer)
            .unwrap()
            .clone();
        bound
            .fixture
            .state
            .lock()
            .unwrap()
            .exec_mutations
            .push(mutation.clone());
        let restarted =
            AgentSandboxBackend::new(client(&bound.fixture, false), bound.transport.clone());
        assert!(
            restarted
                .adopt(&bound.runtime, &bound.request)
                .await
                .is_err(),
            "{change}"
        );
        assert_eq!(
            bound.fixture.state.lock().unwrap().assignments.len(),
            2,
            "{change}"
        );
        assert_eq!(bound.transport.binds.lock().unwrap().len(), 1, "{change}");
        *bound
            .fixture
            .state
            .lock()
            .unwrap()
            .rows
            .get_mut(path)
            .unwrap()
            .pointer_mut(pointer)
            .unwrap() = old;
        restarted
            .adopt(&bound.runtime, &bound.request)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            bound.fixture.state.lock().unwrap().assignments.len(),
            3,
            "{change}"
        );
        assert_eq!(bound.transport.binds.lock().unwrap().len(), 2, "{change}");
    }
}
