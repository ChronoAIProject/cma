verus! {

pub open spec fn export_read_limit_rule(maximum: u64, probe: Option<u64>) -> bool {
    if maximum < u64::MAX {
        probe is Some && probe->Some_0 as int == maximum as int + 1
    } else {
        probe is None
    }
}

pub open spec fn export_receipt_fits_rule(length: u64, maximum: u64, fits: bool) -> bool {
    fits == (length <= maximum)
}

pub open spec fn export_archive_advance_rule(total: u64, chunk: u64, size: u64, next: Option<u64>) -> bool {
    let sum = total as int + chunk as int;
    if sum <= size as int {
        next is Some && next->Some_0 as int == sum
    } else {
        next is None
    }
}

pub open spec fn export_exec_status_rule(status: Option<&str>, success: bool) -> bool {
    success == (status is Some && status->Some_0@ == "Success"@)
}

pub open spec fn export_archive_identity_rule(
    expected: ExportArchiveIdentity, actual: ExportArchiveIdentity, matches: bool,
) -> bool {
    matches == (expected.object_reference@ == actual.object_reference@
        && expected.sha256@ == actual.sha256@
        && expected.size_bytes == actual.size_bytes)
}

pub open spec fn export_archive_size_rule(observed: u64, expected: u64, matches: bool) -> bool {
    matches == (observed == expected)
}

pub open spec fn export_archive_digest_rule(observed: &str, expected: &str, matches: bool) -> bool {
    matches == (observed@ == expected@)
}

pub open spec fn export_archive_source_ready_rule(phase: u8, volume: Option<&str>, ready: bool) -> bool {
    ready == (phase == 2 && volume is Some)
}

pub open spec fn export_archive_eof_rule(observed: usize, eof: bool) -> bool {
    eof == (observed == 0)
}

pub open spec fn export_lifecycle_tag_rule(phase: ExportLifecycle, tag: u8) -> bool {
    &&& (tag == 0) == (phase is Pending)
    &&& (tag == 1) == (phase is Exporting)
    &&& (tag == 2) == (phase is Ready)
    &&& (tag == 3) == (phase is Failed)
    &&& tag <= 3
}

}
