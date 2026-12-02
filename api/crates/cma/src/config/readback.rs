//! Startup gate for the optional runtime readback projection.

pub(super) fn enabled(
    lookup: &mut impl FnMut(&str) -> super::input::LookupResult,
) -> Result<bool, String> {
    match lookup("CHRONO_EFFECTIVE_CONFIG_READBACK_ENABLED")?.as_deref() {
        None | Some("false") => Ok(false),
        Some("true") => Ok(true),
        _ => Err("CHRONO_EFFECTIVE_CONFIG_READBACK_ENABLED must be true or false".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_off_and_requires_strict_boolean() {
        for (value, expected) in [(None, false), (Some("false"), false), (Some("true"), true)] {
            assert_eq!(enabled(&mut |_| Ok(value.map(str::to_owned))), Ok(expected));
        }
        for value in ["", "TRUE", " true", "1"] {
            assert!(enabled(&mut |_| Ok(Some(value.into()))).is_err());
        }
    }
}
