use crate::feature_validation::strict_switch;

const KEY: &str = "CHRONO_LIFECYCLE_FAILURE_METADATA_ENABLED";

// formal: core — Read the exact lifecycle metadata switch using the false default. | feature_validation::strict_switch
pub fn enabled(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
) -> Result<bool, String> {
    strict_switch(lookup(KEY)?.as_deref(), false)
        .ok_or_else(|| format!("{KEY} must be true or false"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_metadata_writer_requires_explicit_activation() {
        for (value, expected) in [(None, false), (Some("false"), false), (Some("true"), true)] {
            assert_eq!(enabled(&mut |_| Ok(value.map(str::to_owned))), Ok(expected));
        }
        for value in ["", "1", "TRUE", " true", "false "] {
            assert!(enabled(&mut |_| Ok(Some(value.into()))).is_err());
        }
        assert!(enabled(&mut |_| Err("lookup failed".into())).is_err());
    }
}
