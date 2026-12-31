verus! {

pub open spec fn valid_export_roster(status: ExportRoster, name: &str) -> bool {
    match status.first {
        None => status.count == 0,
        Some(entry) => status.count == 1 && entry.name@ == name@ && entry.restart_count == 0,
    }
}

pub open spec fn home_export_phase_rule(
    deleting: bool, observed: Option<ExportPodStatus>, result: ExportPhase,
) -> bool {
    if deleting {
        result is RemovalPending
    } else if observed is None {
        result is Pending
    } else {
        let pod = observed->Some_0;
        let terminal = pod.phase is Some && (pod.phase->Some_0@ == "Failed"@
            || pod.phase->Some_0@ == "Succeeded"@ || pod.phase->Some_0@ == "Unknown"@);
        let roster_valid = valid_export_roster(pod.initial, "export")
            && valid_export_roster(pod.transfer, "transfer");
        let started = pod.initial.first is Some
            && (pod.initial.first->Some_0.running || pod.initial.first->Some_0.exit_code is Some);
        let init_failed = pod.initial.first is Some && pod.initial.first->Some_0.exit_code is Some
            && pod.initial.first->Some_0.exit_code != Some(0);
        let transfer_stopped = pod.transfer.first is Some && pod.transfer.first->Some_0.exit_code is Some;
        let ready = pod.initial.first is Some && pod.initial.first->Some_0.exit_code == Some(0)
            && pod.transfer.first is Some && pod.transfer.first->Some_0.ready && pod.transfer.first->Some_0.running;
        if terminal {
            result is Failed
        } else if !roster_valid {
            result is Invalid
        } else if init_failed || transfer_stopped {
            result is Failed
        } else if ready {
            result is Ready
        } else if started {
            result is Exporting
        } else {
            result is Pending
        }
    }
}

}
