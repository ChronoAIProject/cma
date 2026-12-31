//! Startup enforcement never authorizes schema mutation or retention changes.

use crate::feature_validation::strict_switch;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_schema_spec.rs");

pub const KEY: &str = "CHRONO_AM_STARTUP_SCHEMA_ENFORCEMENT_ENABLED";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StartupSchemaMode {
    #[default]
    Observe,
    Enforce,
}

impl StartupSchemaMode {
    // formal: core — Read the exact opted-in switch and select the proved schema mode. | config::startup_schema::select_mode
    pub fn from_lookup(
        lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    ) -> Result<Self, String> {
        let enabled = strict_switch(lookup(KEY)?.as_deref(), false)
            .ok_or_else(|| format!("{KEY} must be true or false"))?;
        Ok(select_mode(enabled))
    }

    // Rule — Identify Observe and Enforce with their exact readiness labels.
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures startup_schema_label_rule(self, result),
    ))]
    pub fn label(self) -> &'static str {
        match self {
            Self::Observe => "observe",
            Self::Enforce => "enforce",
        }
    }
}

// Rule — An enabled schema switch means Enforce. A disabled switch means Observe.
#[cfg_attr(verus_keep_ghost, verus_spec(mode => ensures startup_schema_mode_rule(enabled, mode)))]
#[doc(hidden)]
pub fn select_mode(enabled: bool) -> StartupSchemaMode {
    if enabled {
        StartupSchemaMode::Enforce
    } else {
        StartupSchemaMode::Observe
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
