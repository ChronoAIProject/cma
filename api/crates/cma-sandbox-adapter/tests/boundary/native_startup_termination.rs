use std::{cell::Cell, future::ready, time::Duration};

use cma_sandbox_adapter::{
    model_pod_binding::PodBinding,
    startup_termination::{
        exhausted_startup_budget, pre_bind_startup_failure, read_owned_startup_pod, startup_boot,
        startup_history, startup_incarnation, startup_waiting_evidence, termination, ColdStartup,
    },
    startup_termination_policy::startup_cold_member,
};
use cma_sandbox_contract::error::RuntimeStartupFailureClass;
use http::Method;
use k8s_openapi::{api::core::v1::Pod, apimachinery::pkg::apis::meta::v1::Time};
use kube::Api;
use serde_json::{json, Value};

use super::native_home_store::fixture;

const POD: &str = "/api/v1/namespaces/fixture/pods/boot";

fn provider_pod() -> Value {
    json!({
        "apiVersion": "v1", "kind": "Pod",
        "metadata": { "name": "boot", "namespace": "fixture", "uid": "boot-uid",
            "creationTimestamp": "2026-11-17T00:00:00Z" },
        "status": { "phase": "Running", "conditions": [{"type":"Ready","status":"True"}],
            "containerStatuses": [
                { "name": "runtime", "ready": true, "image": "fixture", "imageID": "fixture",
                  "restartCount": 2, "containerID": "containerd://current",
                  "state": { "running": { "startedAt": "2026-11-17T00:00:03Z" } },
                  "lastState": { "terminated": {
                    "containerID": "containerd://previous", "exitCode": 2, "reason": "Error",
                    "startedAt": "2026-11-17T00:00:01Z", "finishedAt": "2026-11-17T00:00:03Z"
                  }}
                }
            ]
        }
    })
}

fn binding() -> PodBinding {
    serde_json::from_value(json!({
        "sandbox_name": "claim", "sandbox_uid": "member-uid",
        "pod_name": "boot", "pod_uid": "boot-uid", "pod_ip": "127.0.0.1",
        "runtime_container_id": "containerd://current", "runtime_restart_count": 2
    }))
    .unwrap()
}

#[tokio::test]
async fn startup_identity_keeps_the_exact_pod_and_cold_name() {
    for (name, uid, owner, expected) in [
        ("boot", "boot-uid", true, true),
        ("replacement", "boot-uid", true, false),
        ("boot", "replacement-uid", true, false),
        ("boot", "boot-uid", false, false),
    ] {
        let mut pod = provider_pod();
        pod["metadata"]["name"] = json!(name);
        pod["metadata"]["uid"] = json!(uid);
        let (client, done) = fixture(vec![(Method::GET, POD, pod)]);
        let pods = Api::<Pod>::namespaced(client, "fixture");
        let checked = Cell::new(false);
        let observed = read_owned_startup_pod(&pods, "boot", "boot-uid", |_| {
            checked.set(true);
            owner
        })
        .await;
        assert_eq!(observed.is_some(), expected);
        assert_eq!(checked.get(), name == "boot" && uid == "boot-uid");
        done();
    }

    assert!(startup_cold_member("claim", "claim"));
    assert!(!startup_cold_member("pool-member", "claim"));

    let (client, done) = fixture(vec![]);
    let pods = Api::<Pod>::namespaced(client, "fixture");
    let foreign = serde_json::from_value(json!({
        "apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
        "metadata":{"name":"pool-member","uid":"member-uid"}
    }))
    .unwrap();
    assert!(pre_bind_startup_failure(
        &pods,
        ColdStartup {
            claim_name: "claim",
            member: &foreign,
            budget: Duration::from_secs(1),
            start_limit: 3
        },
        || panic!("only the cold Claim member may reach owner validation"),
        ready(None),
        |_| panic!("no Pod read for a foreign member"),
        |_, _, _| panic!("no Pod reread for a foreign member"),
    )
    .await
    .is_none());
    done();
}

#[tokio::test]
async fn startup_pre_bind_uses_only_the_original_pod_and_reread() {
    let member = serde_json::from_value(json!({
        "apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
        "metadata":{"name":"boot","uid":"member-uid","creationTimestamp":"2026-11-16T23:59:59Z"}
    }))
    .unwrap();
    let claim_created: Time = serde_json::from_value(json!("2026-11-16T23:59:58Z")).unwrap();
    let mut pod = provider_pod();
    let runtime = &mut pod["status"]["containerStatuses"][0];
    runtime["ready"] = json!(false);
    runtime["state"] = json!({"waiting": {"reason": "CrashLoopBackOff"}});
    for original in [true, false] {
        let mut reread = pod.clone();
        if !original {
            reread["metadata"]["uid"] = json!("replacement-uid");
        }
        let (client, done) = fixture(vec![
            (Method::GET, POD, pod.clone()),
            (Method::GET, POD, reread),
        ]);
        let pods = Api::<Pod>::namespaced(client, "fixture");
        let owned_reread = Cell::new(false);
        let observed = pre_bind_startup_failure(
            &pods,
            ColdStartup {
                claim_name: "boot",
                member: &member,
                budget: Duration::from_secs(1),
                start_limit: 3,
            },
            || true,
            ready(Some(claim_created.clone())),
            |candidate| {
                let candidate = candidate.unwrap();
                assert_eq!(candidate.metadata.uid.as_deref(), Some("boot-uid"));
                Some(candidate)
            },
            |fresh, name, uid| {
                owned_reread.set(true);
                assert_eq!(name, "boot");
                assert_eq!(uid, "member-uid");
                assert_eq!(fresh.metadata.uid.as_deref(), Some("boot-uid"));
                true
            },
        )
        .await;
        assert_eq!(
            observed.map(|failure| (failure.class, failure.consecutive)),
            original.then_some((RuntimeStartupFailureClass::ExitedBeforeServing, 3))
        );
        assert_eq!(owned_reread.get(), original);
        done();
    }
}

#[tokio::test]
async fn startup_boot_exposes_binding_only_for_live_ready_sandbox() {
    for (deleting, ready_value, expected) in [
        (false, true, true),
        (false, false, false),
        (true, true, false),
    ] {
        let mut sandbox = json!({
            "apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
            "metadata":{"name":"boot","uid":"member-uid"}
        });
        if deleting {
            sandbox["metadata"]["deletionTimestamp"] = json!("2026-11-17T00:00:04Z");
        }
        let (client, done) = fixture(vec![(Method::GET, POD, provider_pod())]);
        let pods = Api::<Pod>::namespaced(client, "fixture");
        let read_ready = Cell::new(false);
        let (boot, observed) = startup_boot(
            &pods,
            &serde_json::from_value(sandbox).unwrap(),
            |pod| pod,
            || {
                read_ready.set(true);
                ready_value
            },
            |_| Some(binding()),
        )
        .await
        .unwrap();
        assert_eq!(boot, "boot-uid");
        assert_eq!(observed.is_some(), expected);
        assert_eq!(read_ready.get(), !deleting);
        done();
    }
}

#[tokio::test]
async fn startup_waiting_evidence_retains_boot_and_optional_termination() {
    for (owned, has_history) in [(true, true), (true, false), (false, true)] {
        let mut pod = provider_pod();
        if !has_history {
            pod["status"]["containerStatuses"][0]
                .as_object_mut()
                .unwrap()
                .remove("lastState");
        }
        let (client, done) = fixture(vec![(Method::GET, POD, pod)]);
        let pods = Api::<Pod>::namespaced(client, "fixture");
        let observed = startup_waiting_evidence(&pods, "boot", |pod| {
            pod.filter(|pod| owned && pod.metadata.uid.as_deref() == Some("boot-uid"))
        })
        .await;
        assert_eq!(
            observed.as_ref().map(|(boot, _)| boot.as_str()),
            owned.then_some("boot-uid")
        );
        assert_eq!(
            observed.and_then(
                |(_, evidence)| evidence.map(|evidence| (evidence.process, evidence.class))
            ),
            (owned && has_history).then_some((
                "containerd://previous".into(),
                RuntimeStartupFailureClass::ExitedBeforeServing
            ))
        );
        done();
    }
}

#[test]
fn startup_history_reads_the_complete_ready_condition_list() {
    let expected = binding();
    let good = json!({"type":"Ready", "status":"True"});
    let wrong_status = json!({"type":"Ready", "status":"False"});
    let wrong_kind = json!({"type":"PodScheduled", "status":"True"});
    for (conditions, admitted) in [
        (json!([good, wrong_status]), true),
        (json!([wrong_status, good, wrong_kind]), true),
        (json!([wrong_kind, good]), true),
        (json!([wrong_status, wrong_kind]), false),
        (json!([]), false),
        (Value::Null, false),
    ] {
        let mut pod = provider_pod();
        pod["status"]["conditions"] = conditions;
        let observed = startup_history(&serde_json::from_value(pod).unwrap(), &expected);
        assert_eq!(
            observed.map(|history| history.duration),
            admitted.then_some(Duration::from_secs(2))
        );
    }
}

#[test]
fn startup_history_and_incarnation_require_current_container_evidence() {
    let expected = binding();
    let good = serde_json::from_value(provider_pod()).unwrap();
    let history = startup_history(&good, &expected).unwrap();
    assert_eq!(history.duration, Duration::from_secs(2));
    assert_eq!(
        history.class,
        RuntimeStartupFailureClass::ExitedBeforeServing
    );
    let incarnation = startup_incarnation(&expected).unwrap();
    assert_eq!(incarnation.boot, "boot-uid");
    assert_eq!(incarnation.process, "containerd://current");
    assert_eq!(incarnation.restart, 2);
    assert_eq!(termination(&good).unwrap().process, "containerd://previous");

    let container = "/status/containerStatuses/0";
    for (pointer, changed) in [
        ("/status/phase", json!("Pending")),
        ("/status/conditions/0/type", json!("Other")),
        ("/status/conditions/0/status", json!("False")),
        (&format!("{container}/ready"), json!(false)),
        (&format!("{container}/restartCount"), json!(3)),
        (
            &format!("{container}/containerID"),
            json!("containerd://other"),
        ),
        (
            &format!("{container}/lastState/terminated/containerID"),
            json!(""),
        ),
        (
            &format!("{container}/lastState/terminated/containerID"),
            json!("containerd://current"),
        ),
        (
            &format!("{container}/lastState/terminated/exitCode"),
            json!(0),
        ),
        (
            &format!("{container}/lastState/terminated/finishedAt"),
            json!("2026-11-17T00:00:04Z"),
        ),
        (
            &format!("{container}/lastState/terminated/startedAt"),
            json!("2026-11-17T00:00:04Z"),
        ),
        (
            &format!("{container}/state/running/startedAt"),
            json!("2999-11-17T00:00:03Z"),
        ),
    ] {
        let mut pod = provider_pod();
        *pod.pointer_mut(pointer).unwrap() = changed;
        assert!(
            startup_history(&serde_json::from_value(pod).unwrap(), &expected).is_none(),
            "{pointer}"
        );
    }
    for (id, restarts) in [
        (None, Some(2)),
        (Some(""), Some(2)),
        (Some("container"), Some(-1)),
        (Some("container"), None),
    ] {
        let mut binding = binding();
        binding.runtime_container_id = id.map(str::to_owned);
        binding.runtime_restart_count = restarts;
        assert!(startup_incarnation(&binding).is_none());
    }
}

#[test]
fn startup_budget_counts_only_qualified_failed_attempts() {
    let mut pod = provider_pod();
    let container = &mut pod["status"]["containerStatuses"][0];
    container["ready"] = json!(false);
    container["state"] = json!({"waiting": {"reason": "CrashLoopBackOff"}});
    let adapted = serde_json::from_value(pod.clone()).unwrap();
    let failure = exhausted_startup_budget(&adapted, 3).unwrap();
    assert_eq!(failure.consecutive, 3);
    assert_eq!(
        failure.class,
        RuntimeStartupFailureClass::ExitedBeforeServing
    );
    assert!(exhausted_startup_budget(&adapted, 4).is_none());

    let container = "/status/containerStatuses/0";
    for (pointer, changed) in [
        (
            &format!("{container}/state/waiting/reason"),
            json!("Pending"),
        ),
        (&format!("{container}/restartCount"), json!(-1)),
        (&format!("{container}/ready"), json!(true)),
        (
            &format!("{container}/lastState/terminated/exitCode"),
            json!(0),
        ),
        (
            &format!("{container}/lastState/terminated/containerID"),
            json!(""),
        ),
    ] {
        let mut refused = pod.clone();
        *refused.pointer_mut(pointer).unwrap() = changed;
        assert!(
            exhausted_startup_budget(&serde_json::from_value(refused).unwrap(), 3).is_none(),
            "{pointer}"
        );
    }
    let container = &mut pod["status"]["containerStatuses"][0];
    container["state"]["terminated"] = json!({
        "containerID":"containerd://current", "exitCode":0, "signal":9, "reason":"OOMKilled",
        "finishedAt":"2026-11-17T00:00:03Z"
    });
    let adapted = serde_json::from_value(pod).unwrap();
    let failure = exhausted_startup_budget(&adapted, 3).unwrap();
    assert_eq!(failure.class, RuntimeStartupFailureClass::OutOfMemory);
    assert_eq!(
        termination(&adapted).unwrap().class,
        RuntimeStartupFailureClass::ExitedBeforeServing
    );
}
#[test]
fn startup_time_checks_keep_full_precision() {
    use cma_sandbox_adapter::startup_termination_policy::{
        startup_birth_order, startup_history_can_sample, startup_history_time,
    };

    let timestamp = |text| {
        let time: k8s_openapi::apimachinery::pkg::apis::meta::v1::Time =
            serde_json::from_value(serde_json::json!(text)).unwrap();
        time.0.as_nanosecond()
    };
    let early = timestamp("2026-01-01T00:00:00.123456788Z");
    let late = timestamp("2026-01-01T00:00:00.123456789Z");
    assert_eq!(late - early, 1);
    assert!(startup_birth_order(early, late));
    assert!(startup_birth_order(late, late));
    assert!(!startup_birth_order(late, early));
    assert!(startup_history_can_sample(early, late));
    assert!(!startup_history_can_sample(late, early));
    assert!(startup_history_time(early, early, late, Some(late)));
    assert!(!startup_history_time(late, early, late, Some(late)));
    assert!(!startup_history_time(early, late, early, Some(late)));
    assert!(!startup_history_time(early, early, late, Some(early)));
}
