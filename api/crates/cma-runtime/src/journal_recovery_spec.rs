use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn home_scan_rule(home: Option<&str>, result: bool) -> bool {
    result <==> !(home is None)
}

pub open spec fn journal_generation_rule(home: Option<&str>, process: JournalOperation, generation: u64, result: Option<u64>) -> bool {
    (result is Some <==> home is Some && (process is AgentOpen || process is AgentClose)) && (result is Some ==> result->Some_0 == generation)
}

pub open spec fn journal_directory_rule(directory: bool, symlink: bool, result: bool) -> bool {
    result <==> !(!directory || symlink)
}

pub open spec fn journal_extent_rule(length: u64, result: bool) -> bool {
    result <==> length <= 1048576
}

pub open spec fn journal_handle_rule(regular: bool, size: u64, result: bool) -> bool {
    result <==> !(size > 1048576 || !regular)
}

pub open spec fn digest_name_rule(name: &[u8], result: bool) -> bool {
    result <==> name@.len() == 69 && crate::enforcement::matches_at(name@, b".json"@, 64) && (forall|i: int| 0 <= i < 64 ==> crate::enforcement::lower_hex_digit(#[trigger] name@[i]))
}

pub open spec fn scratch_octet_rule(byte: u8, result: bool) -> bool {
    result <==> 48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122 || byte == 46 || byte == 45
}

pub open spec fn scratch_name_rule(name: &[u8], result: bool) -> bool {
    result <==> 4 <= name@.len() <= 240 && crate::enforcement::matches_at(name@, b".mutation-journal-"@, 0) && crate::enforcement::matches_at(name@, b".tmp"@, name@.len() - 4) && (forall|i: int| 0 <= i < name@.len() ==> scratch_octet_rule(#[trigger] name@[i], true))
}

pub open spec fn journal_close_rule(operation: JournalOperation, status: JournalStatus, result: bool) -> bool {
    result <==> operation is AgentClose && status is Completed
}

pub open spec fn living_open_rule(status: JournalStatus, closed: bool, result: bool) -> bool {
    result <==> !(status is Failed || closed)
}

pub open spec fn synchronize_process_rule(operation: JournalOperation, result: bool) -> bool {
    result <==> operation is AgentOpen || operation is AgentClose
}

pub open spec fn terminal_barrier_rule(status: JournalStatus, result: bool) -> bool {
    result <==> status is Completed || status is Failed || status is Indeterminate
}

pub open spec fn replacement_header_rule(old: (u32, &str, Option<u64>, &str, &str, &str), next: (u32, &str, Option<u64>, &str, &str, &str), result: bool) -> bool {
    result <==> old.0 == next.0 && old.1@ == next.1@ && old.2 == next.2 && old.3@ == next.3@ && old.4@ == next.4@ && old.5@ == next.5@
}

pub open spec fn terminal_replacement_rule(status: JournalStatus, old: (u32, &str, Option<u64>, &str, &str, &str), next: (u32, &str, Option<u64>, &str, &str, &str), result: bool) -> bool {
    result <==> !(status is Started) && old.0 == next.0 && old.1@ == next.1@ && old.2 == next.2 && old.3@ == next.3@ && old.4@ == next.4@ && old.5@ == next.5@
}
}
