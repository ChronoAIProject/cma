use cma_sandbox_domain::home_backup::{
    HomeBackup, HomeBackupDeletionMode, HomeBackupError, HomeBackupLease,
};

verus! {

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

}
