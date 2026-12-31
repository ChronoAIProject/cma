use cma_agent_manager::{
    coherent_peak_commit, cohort_reason_active, proc_count, proc_kib_bytes, proc_status_field,
    waiting_worker_status, ProcStatusField,
};
use vstd::prelude::*;

verus! {

pub fn check_waiting(observed: bool) {
    let status = waiting_worker_status(observed);
    let starting = waiting_worker_status(false);
    let running = waiting_worker_status(true);
    assert((status@ == "running"@) == observed && (status@ == "starting"@) == !observed); // checks waiting_worker_rule as waiting_worker_rule with observation_client::check_waiting in observation_boundary::waiting_status_tracks_the_first_turn
    assert(starting@ == "starting"@ && running@ == "running"@);
}

pub fn check_proc_field(key: &str) {
    let field = proc_status_field(key);
    let rss = proc_status_field("VmRSS");
    let unsupported = proc_status_field("vmrss");
    proof { reveal_strlit("VmRSS"); reveal_strlit("vmrss"); }
    assert((field == Some(ProcStatusField::Resident)) == (key@ == "VmRSS"@)); // checks proc_status_field_rule as proc_status_field_rule with observation_client::check_proc_field in observation_boundary::process_snapshot_reports_coherent_commit
    assert((field == Some(ProcStatusField::Anonymous)) == (key@ == "RssAnon"@));
    assert((field == Some(ProcStatusField::File)) == (key@ == "RssFile"@));
    assert((field == Some(ProcStatusField::Virtual)) == (key@ == "VmSize"@));
    assert((field == Some(ProcStatusField::Threads)) == (key@ == "Threads"@));
    assert(rss == Some(ProcStatusField::Resident) && unsupported.is_none());
}

pub fn check_proc_kib(value: Option<u64>, unit: &str, extra: bool) {
    let bytes = proc_kib_bytes(value, unit, extra);
    let boundary = proc_kib_bytes(Some(18_014_398_509_481_983), "kB", false);
    let overflow = proc_kib_bytes(Some(18_014_398_509_481_984), "kB", false);
    let wrong_unit = proc_kib_bytes(Some(1), "KiB", false);
    proof { reveal_strlit("kB"); reveal_strlit("KiB"); }
    let ghost allowed = value.is_some() && value.unwrap() <= 18_014_398_509_481_983 && unit@ == "kB"@ && !extra;
    assert(bytes == if allowed { Some((value.unwrap() as int * 1024) as u64) } else { None }); // checks proc_kib_rule as proc_kib_rule with observation_client::check_proc_kib in observation_boundary::process_snapshot_reports_coherent_commit
    assert(boundary == Some(18_446_744_073_709_550_592) && overflow.is_none() && wrong_unit.is_none());
}

pub fn check_proc_count(value: Option<u64>, extra: bool) {
    let count = proc_count(value, extra);
    let exact = proc_count(Some(18), false);
    let two = proc_count(Some(18), true);
    assert(count == if extra { None } else { value }); // checks proc_count_rule as proc_count_rule with observation_client::check_proc_count in observation_boundary::process_snapshot_reports_coherent_commit
    assert(exact == Some(18) && two.is_none());
}

pub fn check_peak(current: u64, peak: u64) {
    let coherent = coherent_peak_commit(current, peak);
    let fell = coherent_peak_commit(10, 2);
    let rose = coherent_peak_commit(10, 12);
    assert(coherent == if peak > current { peak } else { current }); // checks allocator_peak_rule as allocator_peak_rule with observation_client::check_peak in observation_boundary::process_snapshot_reports_coherent_commit
    assert(fell == 10 && rose == 12);
}

pub fn check_cohort_reason(recorded: &str, label: &str) {
    let active = cohort_reason_active(recorded, label);
    let timeout = cohort_reason_active("timeout", "timeout");
    let unknown = cohort_reason_active("TIMEOUT", "timeout");
    proof { reveal_strlit("TIMEOUT"); reveal_strlit("timeout"); }
    assert(active == if recorded@ == label@ { 1u8 } else { 0u8 }); // checks cohort_reason_rule as cohort_reason_rule with observation_client::check_cohort_reason in observation_boundary::cohort_labels_use_only_the_exact_fixed_reason
    assert(timeout == 1 && unknown == 0);
}

}
