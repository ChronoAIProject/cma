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

/// The value stays closed so that a check over several stored times does not unfold the calendar.
pub closed spec fn backup_timestamp_value(text: Seq<char>) -> Result<u64, HomeBackupError> {
    match deletion_timestamp(text) {
        Some(time) => Ok(time),
        None => Err(HomeBackupError::Invalid("noncanonical timestamp")),
    }
}

pub open spec fn stored_timestamp_rule(value: &str, result: Result<u64, HomeBackupError>) -> bool {
    result == backup_timestamp_value(value@)
}

pub open spec fn backup_timestamp_rule(value: &str, result: Result<u64, HomeBackupError>) -> bool {
    &&& result == backup_timestamp_value(value@)
    &&& match result {
        Ok(time) => utc_timestamp(encode_utf8(value@), Some(time)),
        Err(error) => utc_timestamp(encode_utf8(value@), None)
            && error == HomeBackupError::Invalid("noncanonical timestamp"),
    }
}

}
