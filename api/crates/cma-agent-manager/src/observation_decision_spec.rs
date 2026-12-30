verus! {

pub open spec fn waiting_worker_rule(observed_turn: bool, status: &str) -> bool {
    (status@ == "starting"@ && !observed_turn) || (status@ == "running"@ && observed_turn)
}

pub open spec fn proc_status_field_rule(key: &str, field: Option<ProcStatusField>) -> bool {
    match field {
        Some(ProcStatusField::Resident) => key@ == "VmRSS"@,
        Some(ProcStatusField::Anonymous) => key@ == "RssAnon"@,
        Some(ProcStatusField::File) => key@ == "RssFile"@,
        Some(ProcStatusField::Virtual) => key@ == "VmSize"@,
        Some(ProcStatusField::Threads) => key@ == "Threads"@,
        None => key@ != "VmRSS"@ && key@ != "RssAnon"@ && key@ != "RssFile"@
            && key@ != "VmSize"@ && key@ != "Threads"@,
    }
}

pub open spec fn proc_kib_rule(
    value: Option<u64>, unit: &str, extra: bool, bytes: Option<u64>,
) -> bool {
    let eligible = value.is_some() && unit@ == "kB"@ && !extra
        && value.unwrap() as int * 1024 <= u64::MAX;
    match bytes {
        Some(bytes) => eligible && bytes as int == value.unwrap() as int * 1024,
        None => !eligible,
    }
}

pub open spec fn proc_count_rule(value: Option<u64>, extra: bool, count: Option<u64>) -> bool {
    match count {
        Some(_) => !extra && count == value,
        None => extra || value.is_none(),
    }
}

pub open spec fn allocator_peak_rule(current: u64, measured_peak: u64, peak: u64) -> bool {
    peak >= current && peak >= measured_peak && (peak == current || peak == measured_peak)
}

pub open spec fn cohort_reason_rule(recorded: &str, label: &str, active: u8) -> bool {
    (active == 1 && recorded@ == label@) || (active == 0 && recorded@ != label@)
}

}
