//! A deployment ceiling is opt-in; no guessed cluster capacity is enabled.

// formal: core — Read an optional decimal value, then apply the exact grammar and inclusive global limit. | scalar_config_decision::unsigned_in_range
pub fn from_lookup(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
) -> Result<u16, String> {
    const KEY: &str = "CHRONO_SANDBOX_GLOBAL_LIMIT";
    let value = lookup(KEY)?.unwrap_or_else(|| "0".into());
    let invalid = || format!("{KEY} must be an integer from 0 to 4096");
    let limit = crate::scalar_config_decision::unsigned_decimal(value.as_bytes(), false)
        .ok_or_else(invalid)?;
    if !crate::scalar_config_decision::unsigned_in_range(limit, 0, 4096) {
        return Err(invalid());
    }
    Ok(limit as u16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn global_admission_is_off_until_an_explicit_bounded_limit_is_set() {
        assert_eq!(from_lookup(&mut |_| Ok(None)).unwrap(), 0);
        for (value, expected) in [("0", 0), ("1", 1), ("30", 30), ("4096", 4096)] {
            assert_eq!(
                from_lookup(&mut |_| Ok(Some(value.into()))).unwrap(),
                expected
            );
        }
        for value in ["", "-1", "+1", "1.0", "true", " 30", "4097", "65536"] {
            assert!(from_lookup(&mut |_| Ok(Some(value.into()))).is_err());
        }
        assert!(from_lookup(&mut |_| Err("lookup failed".into())).is_err());
    }
}
