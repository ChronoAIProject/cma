use cma_sandbox_adapter::{
    watch_timing::SchedulingDelay,
    watch_timing_policy::{
        watch_member_label, watch_pod_label, watch_same_pod, watch_scheduler_label, watch_wait_log,
        watch_waiting_label, WatchMember, WatchPod,
    },
};
use k8s_openapi::api::core::v1::Pod;
use serde_json::json;

#[test]
fn wait_timing_preserves_diagnostic_labels_and_bound() {
    assert!(!watch_wait_log("ready", 4_999_999_999));
    assert!(watch_wait_log("ready", 5_000_000_000));
    assert!(watch_wait_log("caller_cancelled", 0));
    assert_eq!(
        watch_scheduler_label(Some("Unschedulable")),
        "unschedulable"
    );
    assert_eq!(watch_scheduler_label(Some("SchedulingGated")), "gated");
    assert_eq!(
        watch_scheduler_label(Some("SchedulerError")),
        "scheduler_error"
    );
    assert_eq!(watch_scheduler_label(Some("unknown detail")), "other");
    assert_eq!(
        watch_waiting_label(Some("PodInitializing")),
        "PodInitializing"
    );
    assert_eq!(
        watch_waiting_label(Some("ContainerCreating")),
        "ContainerCreating"
    );
    assert_eq!(watch_waiting_label(Some("unknown detail")), "waiting");
    assert!(watch_same_pod(Some("pod"), "pod"));
    assert!(!watch_same_pod(Some("other"), "pod"));
    assert!(!watch_same_pod(None, "pod"));
    for (member, synced, label) in [
        (
            WatchMember::Observed {
                same_uid: false,
                deleting: true,
                ready: true,
            },
            true,
            "replaced",
        ),
        (
            WatchMember::Observed {
                same_uid: true,
                deleting: true,
                ready: true,
            },
            true,
            "deleting",
        ),
        (
            WatchMember::Observed {
                same_uid: true,
                deleting: false,
                ready: true,
            },
            true,
            "ready",
        ),
        (
            WatchMember::Observed {
                same_uid: true,
                deleting: false,
                ready: false,
            },
            true,
            "pending",
        ),
        (WatchMember::Missing, true, "absent"),
        (WatchMember::Missing, false, "unsynced"),
    ] {
        assert_eq!(watch_member_label(member, synced), label);
    }
    for (pod, synced, label) in [
        (
            WatchPod::Owned {
                deleting: true,
                unschedulable: true,
                waiting: Some("waiting"),
                running: true,
            },
            true,
            "deleting",
        ),
        (
            WatchPod::Owned {
                deleting: false,
                unschedulable: true,
                waiting: Some("waiting"),
                running: true,
            },
            true,
            "unschedulable",
        ),
        (
            WatchPod::Owned {
                deleting: false,
                unschedulable: false,
                waiting: Some("waiting"),
                running: true,
            },
            true,
            "waiting",
        ),
        (
            WatchPod::Owned {
                deleting: false,
                unschedulable: false,
                waiting: None,
                running: true,
            },
            true,
            "running",
        ),
        (
            WatchPod::Owned {
                deleting: false,
                unschedulable: false,
                waiting: None,
                running: false,
            },
            true,
            "observed",
        ),
        (WatchPod::Foreign, true, "foreign"),
        (WatchPod::Missing, true, "absent"),
        (WatchPod::Missing, false, "unsynced"),
    ] {
        assert_eq!(watch_pod_label(pod, synced), label);
    }

    let mut pod: Pod = serde_json::from_value(json!({
        "metadata":{"name":"pod","uid":"original"},
        "spec":{"containers":[{"name":"runtime"}]},
        "status":{"phase":"Pending","conditions":[{"type":"PodScheduled","status":"False","reason":"Unschedulable","message":"Insufficient cpu"}]},
    })).unwrap();
    let condition = pod.status.as_ref().unwrap().conditions.as_ref().unwrap()[0].clone();
    assert!(SchedulingDelay::pending(&pod, Some(&condition), |_| true).is_some());
    assert!(SchedulingDelay::pending(&pod, Some(&condition), |_| false).is_none());
    assert!(SchedulingDelay::pending(&pod, None, |_| panic!("no condition")).is_none());
    pod.metadata.uid = None;
    assert!(SchedulingDelay::pending(&pod, Some(&condition), |_| true).is_none());
}
