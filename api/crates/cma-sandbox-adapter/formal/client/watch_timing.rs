use cma_sandbox_adapter::watch_timing_policy::*;
use vstd::prelude::*;

verus! {

pub fn quiet_success_ends_at_exactly_five_seconds() {
    proof { reveal_strlit("ready"); reveal_strlit("caller_cancelled"); }
    let quiet = watch_wait_log("ready", 4_999_999_999);
    let boundary = watch_wait_log("ready", 5_000_000_000);
    let failed = watch_wait_log("caller_cancelled", 0);
    assert(!quiet && boundary && failed); // checks watch_wait_log_rule with watch_timing::quiet_success_ends_at_exactly_five_seconds in watch_timing::wait_timing_preserves_diagnostic_labels_and_bound
}

pub fn scheduler_labels_do_not_repeat_unknown_text() {
    proof {
        reveal_strlit("Unschedulable"); reveal_strlit("SchedulingGated"); reveal_strlit("SchedulerError"); reveal_strlit("private"); reveal_strlit("");
        reveal_strlit("unschedulable"); reveal_strlit("gated"); reveal_strlit("scheduler_error"); reveal_strlit("other");
    }
    let pending = watch_scheduler_label(Some("Unschedulable"));
    let blocked = watch_scheduler_label(Some("SchedulingGated"));
    let error = watch_scheduler_label(Some("SchedulerError"));
    let foreign = watch_scheduler_label(Some("private"));
    let absent = watch_scheduler_label(None);
    assert(pending@ == "unschedulable"@ && blocked@ == "gated"@ && error@ == "scheduler_error"@ && foreign@ == "other"@ && absent@ == "other"@); // checks watch_scheduler_label_rule with watch_timing::scheduler_labels_do_not_repeat_unknown_text in watch_timing::wait_timing_preserves_diagnostic_labels_and_bound
}

pub fn delay_requires_the_exact_previous_pod() {
    proof { reveal_strlit("pod"); reveal_strlit("other"); }
    let equal = watch_same_pod(Some("pod"), "pod");
    let different = watch_same_pod(Some("other"), "pod");
    let missing = watch_same_pod(None, "pod");
    assert(equal && !different && !missing); // checks watch_same_pod_rule with watch_timing::delay_requires_the_exact_previous_pod in watch_timing::wait_timing_preserves_diagnostic_labels_and_bound
}

pub fn replacement_precedes_deletion_and_readiness() {
    let replaced = watch_member_label(WatchMember::Observed { same_uid: false, deleting: true, ready: true }, true);
    let deleting = watch_member_label(WatchMember::Observed { same_uid: true, deleting: true, ready: true }, true);
    let ready = watch_member_label(WatchMember::Observed { same_uid: true, deleting: false, ready: true }, true);
    let pending = watch_member_label(WatchMember::Observed { same_uid: true, deleting: false, ready: false }, false);
    let absent = watch_member_label(WatchMember::Missing, true);
    let unsynced = watch_member_label(WatchMember::Missing, false);
    assert(replaced@ == "replaced"@ && deleting@ == "deleting"@ && ready@ == "ready"@ && pending@ == "pending"@ && absent@ == "absent"@ && unsynced@ == "unsynced"@); // checks watch_member_label_rule with watch_timing::replacement_precedes_deletion_and_readiness in watch_timing::wait_timing_preserves_diagnostic_labels_and_bound
}

pub fn waiting_label_is_bounded_to_known_statuses() {
    proof { reveal_strlit("ContainerCreating"); reveal_strlit("PodInitializing"); reveal_strlit("Other"); reveal_strlit(""); }
    let creating = watch_waiting_label(Some("ContainerCreating"));
    let initializing = watch_waiting_label(Some("PodInitializing"));
    let other = watch_waiting_label(Some("Other"));
    let none = watch_waiting_label(None);
    assert(creating@ == "ContainerCreating"@ && initializing@ == "PodInitializing"@ && other@ == "waiting"@ && none@ == "waiting"@); // checks watch_waiting_label_rule with watch_timing::waiting_label_is_bounded_to_known_statuses in watch_timing::wait_timing_preserves_diagnostic_labels_and_bound
}

pub fn pod_labels_follow_the_original_evidence_order() {
    let deleting = watch_pod_label(WatchPod::Owned { deleting: true, unschedulable: true, waiting: Some("waiting"), running: true }, true);
    let unschedulable = watch_pod_label(WatchPod::Owned { deleting: false, unschedulable: true, waiting: Some("waiting"), running: true }, true);
    let waiting = watch_pod_label(WatchPod::Owned { deleting: false, unschedulable: false, waiting: Some("waiting"), running: true }, true);
    let running = watch_pod_label(WatchPod::Owned { deleting: false, unschedulable: false, waiting: None, running: true }, true);
    let observed = watch_pod_label(WatchPod::Owned { deleting: false, unschedulable: false, waiting: None, running: false }, true);
    let absent = watch_pod_label(WatchPod::Missing, true);
    let unsynced = watch_pod_label(WatchPod::Missing, false);
    let foreign = watch_pod_label(WatchPod::Foreign, true);
    assert(deleting@ == "deleting"@ && unschedulable@ == "unschedulable"@ && waiting@ == "waiting"@ && running@ == "running"@ && observed@ == "observed"@ && absent@ == "absent"@ && unsynced@ == "unsynced"@ && foreign@ == "foreign"@); // checks watch_pod_label_rule with watch_timing::pod_labels_follow_the_original_evidence_order in watch_timing::wait_timing_preserves_diagnostic_labels_and_bound
}

}
