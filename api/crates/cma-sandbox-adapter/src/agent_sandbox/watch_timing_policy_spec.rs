verus! {

pub open spec fn watch_wait_log_rule(outcome: &str, elapsed_nanos: u128, result: bool) -> bool {
    !result <==> outcome@ == "ready"@ && elapsed_nanos < 5_000_000_000
}

pub open spec fn watch_scheduler_label_rule(reason: Option<&str>, result: &str) -> bool {
    result@ == match reason {
        Some(text) if text@ == "Unschedulable"@ => "unschedulable"@,
        Some(text) if text@ == "SchedulingGated"@ => "gated"@,
        Some(text) if text@ == "SchedulerError"@ => "scheduler_error"@,
        _ => "other"@,
    }
}

pub open spec fn watch_same_pod_rule(observed: Option<&str>, retained: &str, result: bool) -> bool {
    result <==> observed.is_some() && observed.unwrap()@ == retained@
}

pub open spec fn watch_member_label_rule(member: WatchMember, synced: bool, result: &str) -> bool {
    result@ == match member {
        WatchMember::Missing => if synced { "absent"@ } else { "unsynced"@ },
        WatchMember::Observed { same_uid, deleting, ready } => {
            if !same_uid { "replaced"@ }
            else if deleting { "deleting"@ }
            else if ready { "ready"@ }
            else { "pending"@ }
        },
    }
}

pub open spec fn watch_pod_label_rule(pod: WatchPod<'_>, synced: bool, result: &str) -> bool {
    result@ == match pod {
        WatchPod::Missing => if synced { "absent"@ } else { "unsynced"@ },
        WatchPod::Foreign => "foreign"@,
        WatchPod::Owned { deleting, unschedulable, waiting, running } => {
            if deleting { "deleting"@ }
            else if unschedulable { "unschedulable"@ }
            else if waiting.is_some() { waiting.unwrap()@ }
            else if running { "running"@ }
            else { "observed"@ }
        },
    }
}

pub open spec fn watch_waiting_label_rule(reason: Option<&str>, result: &str) -> bool {
    result@ == match reason {
        Some(text) if text@ == "ContainerCreating"@ || text@ == "PodInitializing"@ => text@,
        _ => "waiting"@,
    }
}

}
