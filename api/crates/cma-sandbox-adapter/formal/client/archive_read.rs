use cma_sandbox_adapter::archive_source::read_policy::{
    archive_read_advance, archive_read_step, ArchiveReadAdvance, ArchiveReadStep,
};
use vstd::prelude::*;

verus! {

pub fn check_archive_read_advance(read: u64, observed: u64, length: u64) {
    let next = archive_read_advance(read, observed, length);
    let ghost accurate = match next {
        ArchiveReadAdvance::Overflow => u64::MAX - read < observed,
        ArchiveReadAdvance::BeyondLength(recorded) => recorded >= length + 1
            && recorded >= read && recorded as int - read as int == observed as int,
        ArchiveReadAdvance::WithinLength(recorded) => recorded <= length
            && recorded >= read && recorded as int - read as int == observed as int,
    };
    assert(accurate); // checks archive_read_advance_rule with check_archive_read_advance in archive_reads_preserve_representable_progress
    let exact = archive_read_advance(9, 1, 10);
    let growth = archive_read_advance(10, 1, 10);
    let overflow = archive_read_advance(u64::MAX, 1, u64::MAX);
    assert(exact == ArchiveReadAdvance::WithinLength(10));
    assert(growth == ArchiveReadAdvance::BeyondLength(11));
    assert(overflow == ArchiveReadAdvance::Overflow);
}

pub fn check_archive_read_step(chunk_bytes: usize, read: u64, expected: u64) {
    let step = archive_read_step(chunk_bytes, read, expected);
    let ghost decided = ((step is YieldChunk) == (chunk_bytes != 0))
        && ((step is VerifyEnd) == (chunk_bytes == 0 && read >= expected && read <= expected))
        && ((step is RefuseEnd) == (chunk_bytes == 0 && (read < expected || read > expected)));
    assert(decided); // checks archive_read_step_rule with check_archive_read_step in archive_eof_requires_the_recorded_length
    let data = archive_read_step(1, 5, 10);
    let exact = archive_read_step(0, 10, 10);
    let short = archive_read_step(0, 9, 10);
    let excess = archive_read_step(0, 11, 10);
    assert(data is YieldChunk && exact is VerifyEnd && short is RefuseEnd && excess is RefuseEnd);
}


pub fn check_archive_restore_length(observed: u64, expected: u64) {
    let same = cma_sandbox_adapter::archive_source::read_policy::archive_restore_length_matches(observed, expected);
    assert(!same == (observed < expected || expected < observed)); // checks archive_restore_length_rule with check_archive_restore_length in archive_restored_file_requires_original_length_and_digest
    let empty = cma_sandbox_adapter::archive_source::read_policy::archive_restore_length_matches(0, 0);
    let short = cma_sandbox_adapter::archive_source::read_policy::archive_restore_length_matches(2, 3);
    let long = cma_sandbox_adapter::archive_source::read_policy::archive_restore_length_matches(4, 3);
    assert(empty && !short && !long);
}

pub fn check_archive_restore_digest(observed: &str, expected: &str) {
    let same = cma_sandbox_adapter::archive_source::read_policy::archive_restore_digest_matches(observed, expected);
    let ghost changed = observed@.len() != expected@.len()
        || exists |i: int| 0 <= i < observed@.len() && i < expected@.len()
            && #[trigger] observed@[i] != expected@[i];
    assert(!same == changed) by { // checks archive_restore_digest_rule with check_archive_restore_digest in archive_restored_file_requires_original_length_and_digest
        if !changed {
            assert(observed@ =~= expected@);
        }
    }
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let exact = cma_sandbox_adapter::archive_source::read_policy::archive_restore_digest_matches("a", "a");
    let wrong = cma_sandbox_adapter::archive_source::read_policy::archive_restore_digest_matches("a", "b");
    assert(exact && !wrong);
}
}
