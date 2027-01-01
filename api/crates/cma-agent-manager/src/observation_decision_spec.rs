verus! {

pub open spec fn waiting_worker_rule(observed_turn: bool, status: &str) -> bool {
    (status@ == "starting"@ && !observed_turn) || (status@ == "running"@ && observed_turn)
}

pub open spec fn cohort_update_rule<T>(
    previous: Option<(T, String)>, now: T, result: Result<String, &str>, sample: CohortSample<T>,
) -> bool {
    sample.attempted == now && match result {
        Ok(value) => sample.success && sample.error@ == "none"@
            && match sample.last_good {
                Some((observed, text)) => observed == now && text@ == value@,
                None => false,
            },
        Err(error) => !sample.success && sample.error@ == error@ && sample.last_good == previous,
    }
}

pub open spec fn last_proc_status_field(
    fields: Seq<(ProcStatusField, Option<u64>)>, wanted: ProcStatusField,
) -> Option<u64>
    decreases fields.len(),
{
    if fields.len() == 0 {
        None
    } else if fields.last().0 == wanted {
        fields.last().1
    } else {
        last_proc_status_field(fields.drop_last(), wanted)
    }
}

pub open spec fn proc_status_fold_rule(
    fields: Seq<(ProcStatusField, Option<u64>)>, memory: ProcStatusMemory,
) -> bool {
    memory.rss_bytes == last_proc_status_field(fields, ProcStatusField::Resident)
        && memory.rss_anon_bytes == last_proc_status_field(fields, ProcStatusField::Anonymous)
        && memory.rss_file_bytes == last_proc_status_field(fields, ProcStatusField::File)
        && memory.vsize_bytes == last_proc_status_field(fields, ProcStatusField::Virtual)
        && memory.threads == last_proc_status_field(fields, ProcStatusField::Threads)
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

pub open spec fn proc_status_record_rule(
    key: &str, tokens: Seq<&str>, record: Option<(ProcStatusField, Option<u64>)>,
) -> bool {
    match record {
        None => proc_status_field_rule(key, None),
        Some((field, parsed)) => proc_status_field_rule(key, Some(field)) && {
            let valid_shape = if field == ProcStatusField::Threads {
                tokens.len() == 1
            } else {
                tokens.len() == 2 && tokens[1]@ == "kB"@
            };
            if !valid_shape {
                parsed is None
            } else {
                let digits = vstd::utf8::encode_utf8(tokens[0]@);
                if field == ProcStatusField::Threads {
                    crate::scalar_config_decision::unsigned_decimal_rule(digits, false, parsed)
                } else {
                    crate::scalar_config_decision::unsigned_decimal_rule(digits, false, None) && parsed is None
                    || exists|n: u64| #[trigger] crate::scalar_config_decision::unsigned_decimal_rule(digits, false, Some(n))
                        && proc_kib_rule(Some(n), tokens[1], false, parsed)
                }
            }
        },
    }
}

pub open spec fn allocator_peak_rule(current: u64, measured_peak: u64, peak: u64) -> bool {
    peak >= current && peak >= measured_peak && (peak == current || peak == measured_peak)
}

pub open spec fn cohort_reason_rule(recorded: &str, label: &str, active: u8) -> bool {
    (active == 1 && recorded@ == label@) || (active == 0 && recorded@ != label@)
}

}
