use cma_agent_manager::{last_proc_status_field, proc_status_fold, proc_status_record, ProcStatusField};
use vstd::prelude::*;

verus! {
pub fn check_proc_fold() {
    let fields = [
        (ProcStatusField::Resident, Some(8u64)),
        (ProcStatusField::Threads, Some(6u64)),
        (ProcStatusField::Resident, None),
        (ProcStatusField::Anonymous, Some(2u64)),
    ];
    let memory = proc_status_fold(&fields);
    proof { reveal_with_fuel(last_proc_status_field, 6); }
    let ghost claim = memory.rss_bytes is None && memory.threads == Some(6u64)
        && memory.rss_anon_bytes == Some(2u64) && memory.rss_file_bytes is None
        && memory.vsize_bytes is None;
    assert(claim); // checks proc_status_fold_rule as proc_status_fold_rule with proc_fold_client::check_proc_fold in observation_boundary::process_snapshot_reports_coherent_commit
}
pub fn check_proc_record(key: &str, tokens: &[&str]) {
    let record = proc_status_record(key, tokens);
    let ghost binds_count = match record {
        Some((ProcStatusField::Threads, value)) => key@ == "Threads"@
            && (tokens.len() != 1 ==> value is None),
        _ => key@ != "Threads"@,
    };
    assert(binds_count); // checks proc_status_record_rule as proc_status_record_rule with proc_fold_client::check_proc_record in observation_boundary::process_snapshot_reports_coherent_commit

    let threads = proc_status_record("Threads", &["6"]);
    let memory = proc_status_record("VmRSS", &["6", "kB"]);
    let malformed = proc_status_record("VmRSS", &["6"]);
    let misleading = proc_status_record("Threads", &["6", "kB"]);
    let unknown = proc_status_record("Other", &["6", "kB"]);
    proof {
        reveal_strlit("Threads");
        reveal_strlit("VmRSS");
        reveal_strlit("Other");
        reveal_strlit("kB");
        reveal_strlit("6");
        assert("6"@ =~= seq!['6']);
        assert(vstd::utf8::is_ascii_chars("6"@));
        vstd::utf8::is_ascii_chars_encode_utf8("6"@);
        assert(vstd::utf8::encode_utf8("6"@) =~= seq![54u8]);
        reveal_with_fuel(cma_agent_manager::unsigned_value, 3);
    }
    assert(threads == Some((ProcStatusField::Threads, Some(6u64))));
    assert(memory == Some((ProcStatusField::Resident, Some(6_144u64))));
    assert(malformed == Some((ProcStatusField::Resident, None)));
    assert(misleading == Some((ProcStatusField::Threads, None)));
    assert(unknown is None);
}
}
