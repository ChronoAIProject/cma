use cma_sandbox_adapter::home_export_phase::*;
use vstd::prelude::*;

verus! {

pub fn check_home_export_phase(deleting: bool, status: Option<ExportPodStatus<'_>>) {
    let actual = home_export_phase(deleting, status);
    let ghost present = status is Some;
    let ghost pod = status->Some_0;
    let ghost terminal = present && pod.phase is Some
        && (pod.phase->Some_0@ == "Unknown"@ || pod.phase->Some_0@ == "Failed"@
            || pod.phase->Some_0@ == "Succeeded"@);
    let ghost init_bad = if pod.initial.first is Some {
        pod.initial.count != 1 || pod.initial.first->Some_0.restart_count != 0
            || pod.initial.first->Some_0.name@ != "export"@
    } else {
        pod.initial.count != 0
    };
    let ghost transfer_bad = if pod.transfer.first is Some {
        pod.transfer.count != 1 || pod.transfer.first->Some_0.restart_count != 0
            || pod.transfer.first->Some_0.name@ != "transfer"@
    } else {
        pod.transfer.count != 0
    };
    let ghost active = !deleting && present && !terminal && !init_bad && !transfer_bad;
    let ghost init = pod.initial.first->Some_0;
    let ghost transfer = pod.transfer.first->Some_0;
    let ghost failed = (pod.initial.first is Some && init.exit_code is Some && init.exit_code != Some(0))
        || (pod.transfer.first is Some && transfer.exit_code is Some);
    let ghost ready = pod.initial.first is Some && init.exit_code == Some(0)
        && pod.transfer.first is Some && transfer.ready && transfer.running;
    let ghost started = pod.initial.first is Some && (init.running || init.exit_code is Some);
    assert((actual is RemovalPending) == deleting // checks home_export_phase_rule with home_export_phase::check_home_export_phase in home_export_job_identity::snapshot_export_phase_uses_complete_provider_observations
        && ((actual is Invalid) == (!deleting && present && !terminal && (init_bad || transfer_bad)))
        && ((actual is Failed) == (!deleting && (terminal || active && failed)))
        && ((actual is Ready) == (active && !failed && ready))
        && ((actual is Exporting) == (active && !failed && !ready && started)));
    proof { reveal_strlit("export"); reveal_strlit("transfer"); reveal_strlit("Failed"); }
    let empty = ExportRoster { count: 0, first: None };
    let init = ExportContainerStatus { name: "export", restart_count: 0, ready: false,
        running: false, exit_code: Some(0) };
    let copy = ExportContainerStatus { name: "transfer", restart_count: 0, ready: true,
        running: true, exit_code: None };
    let good = ExportPodStatus { phase: None,
        initial: ExportRoster { count: 1, first: Some(init) },
        transfer: ExportRoster { count: 1, first: Some(copy) } };
    let ready = home_export_phase(false, Some(good));
    let removed = home_export_phase(true, Some(good));
    let too_many = home_export_phase(false, Some(ExportPodStatus {
        initial: ExportRoster { count: 2, first: Some(init) }, ..good
    }));
    let terminal = home_export_phase(false, Some(ExportPodStatus {
        phase: Some("Failed"), initial: empty, transfer: empty
    }));
    let exporting = home_export_phase(false, Some(ExportPodStatus { transfer: empty, ..good }));
    assert(ready is Ready && removed is RemovalPending && too_many is Invalid
        && terminal is Failed && exporting is Exporting);
}

}
