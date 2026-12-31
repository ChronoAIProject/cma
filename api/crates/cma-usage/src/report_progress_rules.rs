use crate::sandbox_metrics::{MetricsError, Result};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("report_progress_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures progress_decode_rule(has_record_field, result)))]
pub fn progress_should_decode(has_record_field: bool) -> bool {
    has_record_field
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures progress_read_rule(has_record_field, decoded, empty, result)))]
pub fn progress_read<T>(has_record_field: bool, decoded: Option<Result<T>>, empty: T) -> Result<T> {
    if !has_record_field {
        return Ok(empty);
    }
    decoded.unwrap_or(Err(MetricsError::Unavailable))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures progress_write_rule(matched, result)))]
pub fn progress_write(matched: u64) -> Result<()> {
    if matched == 1 {
        Ok(())
    } else {
        Err(MetricsError::Unavailable)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_timestamp_rule(value, result)))]
pub fn binding_timestamp(value: i64) -> u64 {
    if value >= 0 {
        value as u64
    } else {
        (value as i128 + 18446744073709551616i128) as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_record_and_lease_boundaries() {
        assert_eq!(progress_read(false, None, 0u64).unwrap(), 0);
        assert_eq!(progress_read(true, Some(Ok(8u64)), 0).unwrap(), 8);
        assert!(matches!(
            progress_read(true, Some(Err::<u64, _>(MetricsError::Unavailable)), 0),
            Err(MetricsError::Unavailable)
        ));
        assert!(!progress_should_decode(false));
        assert!(progress_should_decode(true));
        assert!(matches!(
            progress_read(true, None, 0),
            Err(MetricsError::Unavailable)
        ));
        assert_eq!(progress_read(false, Some(Ok(9)), 0).unwrap(), 0);
        assert!(progress_write(1).is_ok());
        assert!(matches!(progress_write(0), Err(MetricsError::Unavailable)));
        assert!(matches!(progress_write(2), Err(MetricsError::Unavailable)));
        assert_eq!(binding_timestamp(0), 0);
        assert_eq!(binding_timestamp(39), 39);
        assert_eq!(binding_timestamp(-1), u64::MAX);
        assert_eq!(binding_timestamp(i64::MIN), 1u64 << 63);
    }
}
