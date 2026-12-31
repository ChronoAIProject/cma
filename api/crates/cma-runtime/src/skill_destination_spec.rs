use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn resume_publication_rule(published: bool, prepared: Option<bool>, result: bool) -> bool {
    result <==> (published || (prepared is Some && !prepared->Some_0))
}

pub open spec fn pending_record_rule(regular: bool, links: u64, result: bool) -> bool {
    result <==> (regular && 0 < links < 2)
}

pub open spec fn marker_conflict_rule(fault: FileFault, result: bool) -> bool {
    result <==> (fault is Occupied)
}

pub open spec fn pending_upgrade_rule(upgrade: Option<u64>, result: bool) -> bool {
    result <==> (upgrade is Some)
}

pub open spec fn commit_status_rule(status: i64, result: bool) -> bool {
    result <==> (-1 < status < 1)
}

pub open spec fn stage_sibling_rule(target: Option<&[PathPart<'_>]>, stage: Option<&[PathPart<'_>]>, result: bool) -> bool {
    result <==> (match (target, stage) { (Some(a), Some(b)) => a@.len() == b@.len() && crate::filesystem_rules::path_window(a@, 0, b@, 0, a@.len() as int), (None, None) => true, _ => false })
}

pub open spec fn stage_absent_rule(fault: FileFault, result: bool) -> bool {
    result <==> (fault is Absent)
}

pub open spec fn stage_collision_rule(fault: FileFault, result: bool) -> bool {
    result <==> (fault is Occupied)
}

pub open spec fn probe_allowed_rule(code: Option<&str>, result: bool) -> bool {
    result <==> (code is Some && code->Some_0@ == "file_not_found"@)
}

pub open spec fn stage_root_ready_rule(failure: Option<FileFault>, result: bool) -> bool {
    result <==> (failure is None || failure->Some_0 is Occupied)
}

pub open spec fn open_directory_rule(mode: u32, mask: u32, directory: u32, result: bool) -> bool {
    result <==> ((mode & mask) == directory)
}

pub open spec fn marker_expected_rule(receipt: Option<()>, observed: Option<&str>, result: bool) -> bool {
    result <==> (receipt is Some ==> observed is Some)
}

pub open spec fn held_child_rule(observed: (u64, u64), opened: (u64, u64), result: bool) -> bool {
    result <==> (observed.0 == opened.0 && observed.1 == opened.1)
}

pub open spec fn archive_flags_rule(directory: bool, read: i32, flag: i32, result: i32) -> bool {
    (!directory ==> result == read) && (directory ==> result == (read | flag))
}
}
