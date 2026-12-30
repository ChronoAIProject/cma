//! Startup enforcement never authorizes schema mutation or retention changes.

pub const KEY: &str = "CHRONO_AM_STARTUP_SCHEMA_ENFORCEMENT_ENABLED";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StartupSchemaMode {
    #[default]
    Observe,
    Enforce,
}

impl StartupSchemaMode {
    pub fn from_lookup(
        lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    ) -> Result<Self, String> {
        match lookup(KEY)?.as_deref() {
            None | Some("false") => Ok(Self::Observe),
            Some("true") => Ok(Self::Enforce),
            _ => Err(format!("{KEY} must be true or false")),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Observe => "observe",
            Self::Enforce => "enforce",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforcement_is_default_off_and_only_accepts_exact_booleans() {
        for (value, expected) in [
            (None, StartupSchemaMode::Observe),
            (Some("false"), StartupSchemaMode::Observe),
            (Some("true"), StartupSchemaMode::Enforce),
        ] {
            let mut calls = 0;
            let actual = StartupSchemaMode::from_lookup(&mut |key| {
                assert_eq!(key, KEY);
                calls += 1;
                Ok(value.map(str::to_owned))
            });
            assert_eq!(actual, Ok(expected));
            assert_eq!(calls, 1);
        }
        for value in [
            "",
            "0",
            "1",
            "TRUE",
            "False",
            " true",
            "false ",
            "untrusted-input",
        ] {
            assert_eq!(
                StartupSchemaMode::from_lookup(&mut |_| Ok(Some(value.into()))),
                Err(format!("{KEY} must be true or false")),
            );
        }
        assert_eq!(
            StartupSchemaMode::from_lookup(&mut |_| Err("lookup failed".into())),
            Err("lookup failed".into()),
        );
    }
}
