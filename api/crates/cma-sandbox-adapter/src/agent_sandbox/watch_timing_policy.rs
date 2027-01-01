//! Bounded diagnostics for the most recent native readiness observation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("watch_timing_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures watch_wait_log_rule(outcome, elapsed_nanos, result)))]
pub fn watch_wait_log(outcome: &str, elapsed_nanos: u128) -> bool {
    outcome != "ready" || elapsed_nanos >= 5_000_000_000
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures watch_scheduler_label_rule(reason, result)))]
pub fn watch_scheduler_label(reason: Option<&str>) -> &'static str {
    if matches!(reason, Some(reason) if reason == "Unschedulable") {
        "unschedulable"
    } else if matches!(reason, Some(reason) if reason == "SchedulingGated") {
        "gated"
    } else if matches!(reason, Some(reason) if reason == "SchedulerError") {
        "scheduler_error"
    } else {
        "other"
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures watch_same_pod_rule(observed, retained, result)))]
pub fn watch_same_pod(observed: Option<&str>, retained: &str) -> bool {
    matches!(observed, Some(observed) if observed == retained)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WatchMember {
    Missing,
    Observed {
        same_uid: bool,
        deleting: bool,
        ready: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures watch_member_label_rule(member, synced, result)))]
pub fn watch_member_label(member: WatchMember, synced: bool) -> &'static str {
    match member {
        WatchMember::Missing if synced => "absent",
        WatchMember::Missing => "unsynced",
        WatchMember::Observed {
            same_uid: false, ..
        } => "replaced",
        WatchMember::Observed { deleting: true, .. } => "deleting",
        WatchMember::Observed { ready: true, .. } => "ready",
        WatchMember::Observed { .. } => "pending",
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures watch_waiting_label_rule(reason, result)))]
pub fn watch_waiting_label(reason: Option<&str>) -> &'static str {
    if matches!(reason, Some(reason) if reason == "ContainerCreating") {
        "ContainerCreating"
    } else if matches!(reason, Some(reason) if reason == "PodInitializing") {
        "PodInitializing"
    } else {
        "waiting"
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WatchPod<'a> {
    Missing,
    Foreign,
    Owned {
        deleting: bool,
        unschedulable: bool,
        waiting: Option<&'a str>,
        running: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures watch_pod_label_rule(pod, synced, result)))]
pub fn watch_pod_label<'a>(pod: WatchPod<'a>, synced: bool) -> &'a str {
    match pod {
        WatchPod::Missing if synced => "absent",
        WatchPod::Missing => "unsynced",
        WatchPod::Foreign => "foreign",
        WatchPod::Owned { deleting: true, .. } => "deleting",
        WatchPod::Owned {
            unschedulable: true,
            ..
        } => "unschedulable",
        WatchPod::Owned {
            waiting: Some(waiting),
            ..
        } => waiting,
        WatchPod::Owned { running: true, .. } => "running",
        WatchPod::Owned { .. } => "observed",
    }
}
