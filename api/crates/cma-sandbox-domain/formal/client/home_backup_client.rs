use cma_sandbox_domain::home_backup::{
    timestamp, HomeBackup, HomeBackupDeletionMode, HomeBackupDeletionObservation, HomeBackupError, HomeBackupLease,
};

verus! {

/// Tie a stored text to the clock through the public parser.
fn home_backup_clock_reads(text: &str, seconds: Ghost<Option<u64>>)
    requires cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(text@), seconds@),
    ensures cma_sandbox_domain::home_backup::backup_timestamp_value(text@) == match seconds@ {
        Some(time) => Ok(time),
        None => Err(HomeBackupError::Invalid("noncanonical timestamp")),
    },
{
    let _read = timestamp(text);
}

pub fn deletion_claim_preserves_record(
    record: HomeBackup, now: &str, lease: HomeBackupLease,
    at: Ghost<u64>, due: Ghost<u64>, expires: Ghost<u64>,
)
    requires
        record.state is Ready || record.state is Failed,
        record.restore_pins == 0,
        record.lease is None,
        lease.fence == record.next_fence,
        record.revision < i64::MAX as u64,
        record.next_fence < i64::MAX as u64,
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(now@), Some(at@)),
        cma_types::clock::checked::timestamp(
            vstd::utf8::encode_utf8(record.retention.expires_at@), Some(due@)),
        cma_types::clock::checked::timestamp(
            vstd::utf8::encode_utf8(lease.expires_at@), Some(expires@)),
        due@ <= at@ < expires@,
{
    let ghost offered = lease;
    let ghost retained = record;
    let result = record.plan_deletion_claim(HomeBackupDeletionMode::Expiry, now, lease);
    let ghost exact = result is Ok && {
        let next = result->Ok_0;
        &&& next.state is Expiring
        &&& next.revision as int == retained.revision as int + 1
        &&& next.next_fence as int == retained.next_fence as int + 1
        &&& next.lease == Some(offered)
        &&& next.id == retained.id
        &&& next.sandbox_id == retained.sandbox_id
        &&& next.epoch == retained.epoch
        &&& next.source == retained.source
        &&& next.cut == retained.cut
        &&& next.storage == retained.storage
        &&& next.custody == retained.custody
        &&& next.retention == retained.retention
        &&& next.restore_pins == retained.restore_pins
        &&& next.failure == retained.failure
        &&& next.erasure == retained.erasure
    };
    assert(exact);
}

pub fn deletion_claim_requires_fence_even_for_erasure(
    record: HomeBackup, now: &str, lease: HomeBackupLease, at: Ghost<u64>,
)
    requires
        lease.fence != record.next_fence,
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(now@), Some(at@)),
{
    let result = record.plan_deletion_claim(HomeBackupDeletionMode::Erasure, now, lease);
    assert(result == Err(HomeBackupError::Conflict)); // checks home_backup_deletion_claim with deletion_claim_requires_fence_even_for_erasure in home_backup_cases::deletion_claim_refusal_precedence_and_independent_counter_limits
}


pub fn deletion_completion_requires_live_authority(
    record: HomeBackup, observed: &HomeBackupDeletionObservation, now: &str,
)
    requires
        record.state is Expiring, record.lease is Some, observed.absent,
        record.revision < i64::MAX as u64,
        record.storage.snapshot_name@ == observed.snapshot_name@,
        record.storage.source_reference is None, observed.source_reference is None,
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(now@), Some(30)),
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(observed.observed_at@), Some(30)),
        cma_types::clock::checked::timestamp(
            vstd::utf8::encode_utf8(record.lease->Some_0.expires_at@), Some(30)),
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(record.cut.requested_at@), Some(10)),
{
    home_backup_clock_reads(now, Ghost(Some(30)));
    home_backup_clock_reads(observed.observed_at.as_str(), Ghost(Some(30)));
    if let Some(present) = &record.lease {
        home_backup_clock_reads(present.expires_at.as_str(), Ghost(Some(30)));
    }
    home_backup_clock_reads(record.cut.requested_at.as_str(), Ghost(Some(10)));
    let result = record.plan_deletion_completion(observed, now);
    assert(result == Err(HomeBackupError::Conflict)); // checks home_backup_deletion_completion with deletion_completion_requires_live_authority in home_backup_cases::deletion_completion_checks_cutoff_and_keeps_the_record
}

pub fn deletion_completion_rejects_the_holder_at_its_deadline(
    record: HomeBackup, observed: &HomeBackupDeletionObservation, now: &str,
)
    requires
        record.state is Expiring, record.lease is Some, observed.absent,
        record.revision < i64::MAX as u64,
        record.storage.snapshot_name@ == observed.snapshot_name@,
        record.storage.source_reference is None, observed.source_reference is None,
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(now@), Some(30)),
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(observed.observed_at@), Some(30)),
        cma_types::clock::checked::timestamp(
            vstd::utf8::encode_utf8(record.lease->Some_0.expires_at@), Some(30)),
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(record.cut.requested_at@), Some(10)),
{
    home_backup_clock_reads(now, Ghost(Some(30)));
    home_backup_clock_reads(observed.observed_at.as_str(), Ghost(Some(30)));
    if let Some(present) = &record.lease {
        home_backup_clock_reads(present.expires_at.as_str(), Ghost(Some(30)));
    }
    home_backup_clock_reads(record.cut.requested_at.as_str(), Ghost(Some(10)));
    let result = record.plan_deletion_completion(observed, now);
    assert(result == Err(HomeBackupError::Conflict)); // checks deletion_completion_authority with deletion_completion_rejects_the_holder_at_its_deadline in home_backup_cases::deletion_completion_checks_cutoff_and_keeps_the_record
}

pub fn deletion_completion_keeps_the_receipt_and_record(
    record: HomeBackup, observed: &HomeBackupDeletionObservation, now: &str,
)
    requires
        record.state is Expiring, record.lease is Some, observed.absent,
        record.revision < i64::MAX as u64,
        record.storage.snapshot_name@ == observed.snapshot_name@,
        record.storage.source_reference is None, observed.source_reference is None,
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(now@), Some(30)),
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(observed.observed_at@), Some(10)),
        cma_types::clock::checked::timestamp(
            vstd::utf8::encode_utf8(record.lease->Some_0.expires_at@), Some(31)),
        cma_types::clock::checked::timestamp(vstd::utf8::encode_utf8(record.cut.requested_at@), Some(10)),
{
    home_backup_clock_reads(now, Ghost(Some(30)));
    home_backup_clock_reads(observed.observed_at.as_str(), Ghost(Some(10)));
    if let Some(present) = &record.lease {
        home_backup_clock_reads(present.expires_at.as_str(), Ghost(Some(31)));
    }
    home_backup_clock_reads(record.cut.requested_at.as_str(), Ghost(Some(10)));
    let ghost stored = record;
    let result = record.plan_deletion_completion(observed, now);
    assert(result is Ok);
    let ghost deleted = result->Ok_0;
    assert(deleted.state is Deleted && deleted.lease is None); // checks deletion_completion_publication with deletion_completion_keeps_the_receipt_and_record in home_backup_cases::deletion_completion_checks_cutoff_and_keeps_the_record
    assert(deleted.revision as int == stored.revision as int + 1 && deleted.next_fence == stored.next_fence);
    assert(deleted.erasure is Some && deleted.erasure->Some_0.erased_at@ == observed.observed_at@
        && deleted.erasure->Some_0.receipt@ == observed.receipt@);
    assert(deleted.storage == stored.storage && deleted.cut == stored.cut && deleted.custody == stored.custody);
    assert(deleted.source == stored.source && deleted.retention == stored.retention
        && deleted.restore_pins == stored.restore_pins && deleted.failure == stored.failure);
}

}
