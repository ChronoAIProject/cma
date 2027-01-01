verus! {

pub open spec fn archive_read_advance_rule(
    read: u64,
    observed: u64,
    length: u64,
    result: ArchiveReadAdvance,
) -> bool {
    let total = read as int + observed as int;
    match result {
        ArchiveReadAdvance::Overflow => total > u64::MAX as int,
        ArchiveReadAdvance::BeyondLength(recorded) => recorded as int == total && total > length as int,
        ArchiveReadAdvance::WithinLength(recorded) => recorded as int == total && total <= length as int,
    }
}

pub open spec fn archive_read_step_rule(
    chunk_bytes: usize,
    read: u64,
    expected: u64,
    step: ArchiveReadStep,
) -> bool {
    match step {
        ArchiveReadStep::YieldChunk => chunk_bytes > 0,
        ArchiveReadStep::VerifyEnd => chunk_bytes == 0 && read == expected,
        ArchiveReadStep::RefuseEnd => chunk_bytes == 0 && read != expected,
    }
}


pub open spec fn archive_restore_length_rule(observed: u64, expected: u64, matches: bool) -> bool {
    matches == (observed == expected)
}

pub open spec fn archive_restore_digest_rule(observed: &str, expected: &str, matches: bool) -> bool {
    matches == (observed@ == expected@)
}
pub open spec fn archive_buffer_room_rule(position: usize, capacity: usize, result: bool) -> bool {
    !result <==> capacity <= position
}

pub open spec fn archive_buffer_read_rule(position: usize, observed: usize, capacity: usize, result: ArchiveBufferRead) -> bool {
    let end = position as int + observed as int;
    match result {
        ArchiveBufferRead::Refuse => end > capacity as int,
        ArchiveBufferRead::Finished => end <= capacity as int && observed == 0,
        ArchiveBufferRead::Advance(next) => observed != 0 && next as int == end && next <= capacity,
    }
}

}
