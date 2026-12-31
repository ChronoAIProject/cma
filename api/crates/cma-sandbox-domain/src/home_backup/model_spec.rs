use cma_types::clock::checked::{day_index, positional, timestamp as utc_timestamp};
use vstd::utf8::encode_utf8;
use vstd::prelude::proof_decl;

verus! {

pub open spec fn backup_control(scalar: char) -> bool {
    (scalar as u32) < 32 || 127 <= (scalar as u32) < 160
}

pub open spec fn backup_timestamp_rule(value: &str, result: Result<u64, HomeBackupError>) -> bool {
    result == backup_timestamp_value(value@)
}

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

pub mod backup_clock_value {
    use super::*;

    pub closed spec fn backup_timestamp_value(text: Seq<char>) -> Result<u64, HomeBackupError> {
        match deletion_timestamp(text) {
            Some(time) => Ok(time),
            None => Err(HomeBackupError::Invalid("noncanonical timestamp")),
        }
    }

    pub proof fn backup_timestamp_decodes(text: Seq<char>, decoded: Option<u64>)
        requires utc_timestamp(encode_utf8(text), decoded),
        ensures backup_timestamp_value(text) == match decoded {
            Some(time) => Ok(time),
            None => Err(HomeBackupError::Invalid("noncanonical timestamp")),
        },
    {
        assert(deletion_timestamp(text) == decoded);
    }
}

pub use backup_clock_value::{backup_timestamp_decodes, backup_timestamp_value};

pub open spec fn backup_identifier_rule(value: &str, result: Result<(), HomeBackupError>) -> bool {
    result == if backup_identifier_view(value@) { Ok(()) } else {
        Err(HomeBackupError::Invalid("invalid identifier"))
    }
}

pub open spec fn backup_identifier_view(text: Seq<char>) -> bool {
    text.len() > 0 && !text[0].is_whitespace() && !text.last().is_whitespace()
        && !(exists|i: int| 0 <= i < text.len() && backup_control(#[trigger] text[i]))
}

pub open spec fn backup_counter_rule(value: u64, result: Result<(), HomeBackupError>) -> bool {
    result == if 0 < value <= i64::MAX as u64 {
        Ok(())
    } else {
        Err(HomeBackupError::Invalid("invalid counter"))
    }
}

pub open spec fn backup_lease_fields_rule(
    fence: u64, expires_at: &str, result: Result<(), HomeBackupError>,
) -> bool {
    if !backup_counter_rule(fence, Ok(())) {
        result == Err(HomeBackupError::Invalid("invalid counter"))
    } else {
        match backup_timestamp_value(expires_at@) {
                Ok(_) => result == Ok(()),
                Err(error) => result == Err(error),
            }
    }
}

pub open spec fn backup_holder_split(holder: Seq<char>, split: Option<(&str, &str)>) -> bool {
    match split {
        Some((prefix, suffix)) => holder == prefix@ + seq![':'] + suffix@
            && !(exists|i: int| 0 <= i < suffix@.len() && #[trigger] suffix@[i] == ':'),
        None => !(exists|i: int| 0 <= i < holder.len() && #[trigger] holder[i] == ':'),
    }
}

#[verifier::prophetic]
pub open spec fn backup_lease_rule<Attempt, Token>(
    lease: &HomeBackupLease, split: Option<(&str, &str)>, parse_attempt: Attempt, parse_token: Token,
    result: Result<(), HomeBackupError>,
) -> bool
where
    Attempt: FnOnce(&str) -> bool,
    Token: FnOnce(&str) -> bool,
{
    match split {
        None => result == Err(HomeBackupError::Invalid("invalid lease holder")),
        Some((deployment, attempt)) => {
            if !backup_identifier_rule(deployment, Ok(())) {
                result == Err(HomeBackupError::Invalid("invalid identifier"))
            } else {
                exists|valid: bool| #[trigger] parse_attempt.ensures((attempt,), valid) && if !valid {
                    result == Err(HomeBackupError::Invalid("invalid holder attempt"))
                } else {
                    exists|valid: bool, token: &str| token@ == lease.token@
                        && #[trigger] parse_token.ensures((token,), valid) && if !valid {
                            result == Err(HomeBackupError::Invalid("invalid lease token"))
                        } else {
                            exists|expiry: &str| expiry@ == lease.expires_at@
                                && #[trigger] backup_lease_fields_rule(lease.fence, expiry, result)
                        }
                }
            }
        },
    }
}

#[verifier::prophetic]
pub open spec fn backup_authority_rule<Validate>(
    lease: &Option<HomeBackupLease>, next: u64, validate: Validate, result: Result<(), HomeBackupError>,
) -> bool
where Validate: FnOnce(&HomeBackupLease) -> Result<(), HomeBackupError>,
{
    match lease {
        None => result == Ok(()),
        Some(current) => exists|checked: Result<(), HomeBackupError>| #[trigger] validate.ensures((current,), checked)
            && match checked {
                Err(error) => result == Err(error),
                Ok(()) if current.fence < next => result == Ok(()),
                Ok(()) => result == Err(HomeBackupError::Invalid("lease exceeds fence high water")),
            },
    }
}

pub open spec fn backup_schedule_prefix_rule(
    schedule: &HomeBackupSchedule, result: Result<(), HomeBackupError>,
) -> bool {
    let home = schedule.home;
    let fields_valid = backup_identifier_view(schedule.id@) && backup_identifier_view(home.mode@)
        && backup_identifier_view(home.home_source_id@) && backup_identifier_view(home.home_identity@)
        && (home.source_reference is None || backup_identifier_view(home.source_reference->Some_0@));
    if !fields_valid {
        result == Err(HomeBackupError::Invalid("invalid identifier"))
    } else {
        match backup_timestamp_value(schedule.next_due_at@) {
                Err(error) => result == Err(error),
                Ok(_) if !backup_counter_rule(schedule.revision, Ok(())) || !backup_counter_rule(schedule.next_fence, Ok(())) =>
                    result == Err(HomeBackupError::Invalid("invalid counter")),
                Ok(_) if (schedule.last_ready_at is Some) != (schedule.last_ready_backup_id is Some) =>
                    result == Err(HomeBackupError::Invalid("incomplete latest ready point")),
                Ok(_) => match (schedule.last_ready_at, schedule.last_ready_backup_id) {
                    (Some(last_ready), Some(last_id)) =>
                        match backup_timestamp_value(last_ready@) {
                                Err(error) => result == Err(error),
                                Ok(_) if !backup_identifier_view(last_id@) =>
                                    result == Err(HomeBackupError::Invalid("invalid identifier")),
                                Ok(_) => result == Ok(()),
                            },
                    _ => result == Ok(()),
                },
            }
    }
}

pub open spec fn backup_schedule_closed_result(
    schedule: &HomeBackupSchedule, result: Result<(), HomeBackupError>,
) -> bool {
    if schedule.state is Closed && (schedule.lease is Some || schedule.in_flight is Some) {
        result == Err(HomeBackupError::Invalid("closed schedule retains capture authority"))
    } else {
        result == Ok(())
    }
}

pub open spec fn backup_schedule_suffix_rule(
    schedule: &HomeBackupSchedule, result: Result<(), HomeBackupError>,
) -> bool {
    match schedule.in_flight {
        Some(flight) if !backup_identifier_view(flight.backup_id@) =>
            result == Err(HomeBackupError::Invalid("invalid identifier")),
        Some(flight) => match backup_timestamp_value(flight.started_at@) {
                Err(error) => result == Err(error),
                Ok(_) => backup_schedule_closed_result(schedule, result),
            },
        None => backup_schedule_closed_result(schedule, result),
    }
}

#[verifier::prophetic]
pub open spec fn backup_schedule_validation_rule<Validate>(
    schedule: &HomeBackupSchedule, validate: Validate, result: Result<(), HomeBackupError>,
) -> bool
where Validate: FnOnce(&HomeBackupLease) -> Result<(), HomeBackupError>,
{
    exists|prefix: Result<(), HomeBackupError>| #[trigger] backup_schedule_prefix_rule(schedule, prefix)
        && match prefix {
            Err(error) => result == Err(error),
            Ok(()) => exists|authority: Result<(), HomeBackupError>|
                #[trigger] backup_authority_rule(&schedule.lease, schedule.next_fence, validate, authority)
                && match authority {
                    Err(error) => result == Err(error),
                    Ok(()) => backup_schedule_suffix_rule(schedule, result),
                },
        }
}

pub open spec fn backup_record_state_rule(
    backup: &HomeBackup, result: Result<(), HomeBackupError>,
) -> bool {
    let ready = backup.state is Ready;
    let failed = backup.state is Failed;
    let reasons_allowed = failed || backup.state is Expiring || backup.state is Deleted;
    let erased = backup.state is Deleted;
    if ready && (backup.cut.ready_at is None || backup.storage.source_reference is None) {
        result == Err(HomeBackupError::Invalid("completed backup lacks evidence"))
    } else if (failed && backup.failure is None) || (!reasons_allowed && backup.failure is Some) {
        result == Err(HomeBackupError::Invalid("failure state and reason disagree"))
    } else if !ready && backup.restore_pins != 0 {
        result == Err(HomeBackupError::Invalid("unavailable backup retains restore pins"))
    } else if erased != (backup.erasure is Some) {
        result == Err(HomeBackupError::Invalid("erasure receipt and state disagree"))
    } else {
        match backup.erasure {
            None => result == Ok(()),
            Some(receipt) => match backup_timestamp_value(receipt.erased_at@) {
                    Err(error) => result == Err(error),
                    Ok(_) if !backup_identifier_view(receipt.receipt@) =>
                        result == Err(HomeBackupError::Invalid("invalid identifier")),
                    Ok(_) => result == Ok(()),
                },
        }
    }
}

pub open spec fn backup_capture_window_rule(
    backup: &HomeBackup, requested: u64, expires: u64, captured: Option<u64>,
    result: Result<(), HomeBackupError>,
) -> bool {
    match backup.cut.ready_at {
        None => result == if expires as int - (requested as int) < 0
            || expires as int - (requested as int) > MAX_RETENTION_SECONDS {
                Err(HomeBackupError::Invalid("unbounded pending capture"))
            } else {
                Ok(())
            },
        Some(text) => match backup_timestamp_value(text@) {
                Err(error) => result == Err(error),
                Ok(ready) if captured is None => result == Err(HomeBackupError::Invalid("ready point lacks capture time")),
                Ok(ready) => result == if ready < captured->Some_0
                    || expires as int - (ready as int) < 0
                    || expires as int - (ready as int) > MAX_RETENTION_SECONDS {
                        Err(HomeBackupError::Invalid("invalid ready point or retention deadline"))
                    } else {
                        Ok(())
                    },
            },
    }
}

pub open spec fn backup_capture_history_rule(
    backup: &HomeBackup, result: Result<(), HomeBackupError>,
) -> bool {
    match backup_timestamp_value(backup.cut.requested_at@) {
        Err(error) => result == Err(error),
        Ok(requested) => match backup_timestamp_value(backup.retention.expires_at@) {
            Err(error) => result == Err(error),
            Ok(expires) => match backup.cut.source_creation_time {
                None => backup_capture_window_rule(backup, requested, expires, None, result),
                Some(text) => match backup_timestamp_value(text@) {
                    Err(error) => result == Err(error),
                    Ok(captured) if captured < requested =>
                        result == Err(HomeBackupError::Invalid("capture predates request")),
                    Ok(captured) => backup_capture_window_rule(backup, requested, expires, Some(captured), result),
                },
            },
        },
    }
}

pub open spec fn backup_decimal_encoding(epoch: u64) -> Seq<u8>
    decreases epoch,
{
    let digit = (b'0' + epoch % 10) as u8;
    if epoch < 10 {
        seq![digit]
    } else {
        backup_decimal_encoding(epoch / 10).push(digit)
    }
}

pub open spec fn backup_decimal_suffix_rule(
    bytes: Seq<u8>, start: usize, epoch: u64, result: bool,
) -> bool {
    result == (start < bytes.len()
        && bytes.subrange(start as int, bytes.len() as int) == backup_decimal_encoding(epoch))
}

pub open spec fn backup_identity_rule(
    id: Seq<u8>, sandbox: Seq<u8>, epoch: u64, result: bool,
) -> bool {
    let separator = sandbox.len() as int + 3;
    result == (
        id.len() > sandbox.len() + 4
            && id[0] == b'h' && id[1] == b'b' && id[2] == b'-'
            && id[separator] == b'-'
            && (forall|i: int| 0 <= i < sandbox.len() ==> #[trigger] id[i + 3] == sandbox[i])
            && id.subrange(separator + 1, id.len() as int) == backup_decimal_encoding(epoch)
    )
}

pub open spec fn backup_custody_key_views(keys: Seq<String>) -> Seq<Seq<char>> {
    keys.map_values(|key: String| key@)
}

pub open spec fn backup_custody_key_unique(keys: Seq<String>) -> bool {
    forall|i: int, j: int| 0 <= i < j < keys.len() ==> #[trigger] keys[i]@ != #[trigger] keys[j]@
}

pub open spec fn backup_custody_keys_rule(
    keys: Seq<String>, result: Result<(), HomeBackupError>,
) -> bool {
    if !(forall|i: int| 0 <= i < keys.len() ==> #[trigger] backup_identifier_view(keys[i]@)) {
        result == Err(HomeBackupError::Invalid("invalid identifier"))
    } else if !backup_custody_key_unique(keys) {
        result == Err(HomeBackupError::Invalid("duplicate custody key identity"))
    } else {
        result == Ok(())
    }
}

pub open spec fn backup_record_header_rule(
    backup: &HomeBackup, result: Result<(), HomeBackupError>,
) -> bool {
    let source = backup.source;
    let storage = backup.storage;
    let custody = backup.custody;
    let named_source = backup_identifier_view(source.home_source_id@)
        && backup_identifier_view(source.home_identity@)
        && backup_identifier_view(source.runtime_version@)
        && backup_identifier_view(source.boot_id@);
    let bounded_counters = backup_counter_rule(source.runtime_generation, Ok(()))
        && backup_counter_rule(backup.revision, Ok(()))
        && backup_counter_rule(backup.next_fence, Ok(()));
    let named_storage = backup_identifier_view(storage.snapshot_name@)
        && backup_identifier_view(storage.snapshot_class@)
        && (storage.source_reference is None || backup_identifier_view(storage.source_reference->Some_0@))
        && (custody.encryption_key_version_id is None || backup_identifier_view(custody.encryption_key_version_id->Some_0@));
    if !backup_identifier_view(backup.sandbox_id@) {
        result == Err(HomeBackupError::Invalid("invalid identifier"))
    } else if !backup_counter_rule(backup.epoch, Ok(())) {
        result == Err(HomeBackupError::Invalid("invalid counter"))
    } else if !backup_identity_rule(encode_utf8(backup.id@), encode_utf8(backup.sandbox_id@), backup.epoch, true) {
        result == Err(HomeBackupError::Invalid("non-deterministic backup identity"))
    } else if !named_source {
        result == Err(HomeBackupError::Invalid("invalid identifier"))
    } else if !bounded_counters {
        result == Err(HomeBackupError::Invalid("invalid counter"))
    } else if !named_storage {
        result == Err(HomeBackupError::Invalid("invalid identifier"))
    } else {
        exists|checked: Result<(), HomeBackupError>| #[trigger] backup_custody_keys_rule(custody.auth_key_ids@, checked)
            && match checked {
                Err(error) => result == Err(error),
                Ok(()) if storage.restore_size_bytes == Some(0) =>
                    result == Err(HomeBackupError::Invalid("empty restore size")),
                Ok(()) => result == Ok(()),
            }
    }
}

#[verifier::prophetic]
pub open spec fn backup_record_validation_rule<Validate>(
    backup: &HomeBackup, validate: Validate, result: Result<(), HomeBackupError>,
) -> bool
where Validate: FnOnce(&HomeBackupLease) -> Result<(), HomeBackupError>,
{
    exists|header: Result<(), HomeBackupError>| #[trigger] backup_record_header_rule(backup, header)
        && match header {
            Err(error) => result == Err(error),
            Ok(()) => exists|history: Result<(), HomeBackupError>| #[trigger] backup_capture_history_rule(backup, history)
                && match history {
                    Err(error) => result == Err(error),
                    Ok(()) => exists|evidence: Result<(), HomeBackupError>| #[trigger] backup_record_state_rule(backup, evidence)
                        && match evidence {
                            Err(error) => result == Err(error),
                            Ok(()) => backup_authority_rule(&backup.lease, backup.next_fence, validate, result),
                        },
                },
        }
}

}
