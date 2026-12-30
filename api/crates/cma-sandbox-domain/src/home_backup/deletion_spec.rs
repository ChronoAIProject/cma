use cma_types::clock::checked::{day_index, positional, timestamp as utc_timestamp};
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn deletion_timestamp(text: Seq<char>) -> Option<u64> {
    let bytes = encode_utf8(text);
    if utc_timestamp(bytes, None) {
        None
    } else {
        Some((day_index(positional(bytes.subrange(0, 4)), positional(bytes.subrange(5, 7)),
            positional(bytes.subrange(8, 10))) * 86400
            + positional(bytes.subrange(11, 13)) * 3600
            + positional(bytes.subrange(14, 16)) * 60
            + positional(bytes.subrange(17, 19))) as u64)
    }
}

pub open spec fn home_backup_deletion_claim(
    record: &HomeBackup, mode: HomeBackupDeletionMode, now: &str,
    lease: &HomeBackupLease, result: &Result<HomeBackup, HomeBackupError>,
) -> bool {
    let at = deletion_timestamp(now@);
    let deadline = deletion_timestamp(record.retention.expires_at@);
    let previous_until = match record.lease {
        Some(old) => deletion_timestamp(old.expires_at@),
        None => None,
    };
    let until = deletion_timestamp(lease.expires_at@);
    let needs_retention = mode is Expiry && (record.state is Ready || record.state is Failed);
    let now = at->Some_0;
    let eligible = record.state is Expiring
        || mode is Erasure && !(record.state is Deleted)
        || needs_retention && deadline is Some && deadline->Some_0 <= now;
    let authority = eligible && record.restore_pins == 0 && lease.fence == record.next_fence
        && (previous_until is None || previous_until->Some_0 <= now);
    if at is None || needs_retention && deadline is None {
        *result == Err(HomeBackupError::Invalid("noncanonical timestamp"))
    } else if !authority {
        *result == Err(HomeBackupError::Conflict)
    } else if until is None {
        *result == Err(HomeBackupError::Invalid("noncanonical timestamp"))
    } else if until->Some_0 <= now {
        *result == Err(HomeBackupError::Conflict)
    } else if record.revision >= i64::MAX as u64 || record.next_fence >= i64::MAX as u64 {
        *result == Err(HomeBackupError::Exhausted)
    } else {
        match result {
            Ok(next) => {
                &&& next.state is Expiring
                &&& next.revision as int == record.revision as int + 1
                &&& next.next_fence as int == record.next_fence as int + 1
                &&& next.lease == Some(*lease)
                &&& next.id == record.id
                &&& next.sandbox_id == record.sandbox_id
                &&& next.epoch == record.epoch
                &&& next.source == record.source
                &&& next.cut == record.cut
                &&& next.storage == record.storage
                &&& next.custody == record.custody
                &&& next.retention == record.retention
                &&& next.restore_pins == record.restore_pins
                &&& next.failure == record.failure
                &&& next.erasure == record.erasure
            },
            Err(_) => false,
        }
    }
}

}
