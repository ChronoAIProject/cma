verus! {

pub open spec fn home_backup_version_rule(version: i32, accepted: bool) -> bool {
    accepted == (version == 1)
}

pub open spec fn home_backup_id_rule(record_id: &str, envelope_id: &str, accepted: bool) -> bool {
    accepted == (record_id@ == envelope_id@)
}

pub open spec fn home_backup_envelope_rule(
    observed_fields: usize, encoded_fields: usize, fields: Seq<Option<bool>>, accepted: bool,
) -> bool {
    accepted == (
        observed_fields == encoded_fields && fields.len() == encoded_fields
        && (forall |i: int| 0 <= i < fields.len() ==> #[trigger] fields[i] == Some(true))
    )
}

pub open spec fn home_backup_restore_pins_rule(value: i64, pins: Option<u32>) -> bool {
    match pins {
        Some(count) => count as int == value as int,
        None => !(0 <= value <= u32::MAX as i64),
    }
}

pub open spec fn home_backup_error_message_rule(error: &HomeBackupError, message: Seq<char>) -> bool {
    message == match error {
        HomeBackupError::Invalid(reason) => "invalid home backup: "@ + reason@,
        HomeBackupError::Conflict => "home backup authority changed"@,
        HomeBackupError::Exhausted => "home backup counter exhausted"@,
        HomeBackupError::Unavailable => "home backup store unavailable"@,
        HomeBackupError::CommitUnknown => "home backup transaction outcome unknown"@,
    }
}

}
