//! Independent, default-off public observation admission.

use crate::scalar_config_decision::{unsigned_decimal, unsigned_in_range};

// formal: blocked — Read the optional fallback and convert milliseconds to Duration. | scalar_boundary::configuration_scalar_boundaries
pub(super) fn event_fallback(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
) -> Result<std::time::Duration, String> {
    const KEY: &str = "CHRONO_AGENT_EVENT_STREAM_FALLBACK_POLL_MS";
    let Some(value) = lookup(KEY)? else {
        return Ok(std::time::Duration::from_secs(1));
    };
    let millis = unsigned_decimal(value.as_bytes(), false)
        .filter(|&value| unsigned_in_range(value, 100, u64::from(u32::MAX)))
        .ok_or_else(|| format!("{KEY} must be an integer from 100 through {}", u32::MAX))?;
    Ok(std::time::Duration::from_millis(millis))
}

// formal: blocked — Read the optional public stream cap and enforce its bounded decimal grammar. | scalar_boundary::configuration_scalar_boundaries
pub fn from_lookup(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
) -> Result<usize, String> {
    const KEY: &str = "CHRONO_PUBLIC_STREAM_LIMIT";
    let Some(value) = lookup(KEY)? else {
        return Ok(0);
    };
    unsigned_decimal(value.as_bytes(), false)
        .filter(|&limit| unsigned_in_range(limit, 0, 4096))
        .map(|limit| limit as usize)
        .ok_or_else(|| format!("{KEY} must be an integer from 0 through 4096"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_replay_is_independent_default_off_and_strict() {
        use super::super::features::FeatureFlags;
        assert!(
            !FeatureFlags::from_lookup(&mut |_| Ok(None))
                .unwrap()
                .agui_bounded_replay
        );
        for (value, expected) in [
            ("true", Some(true)),
            ("false", Some(false)),
            ("TRUE", None),
            ("1", None),
            ("", None),
            (" true ", None),
        ] {
            let flags = FeatureFlags::from_lookup(&mut |key| {
                Ok((key == "CHRONO_AGUI_BOUNDED_REPLAY_ENABLED").then(|| value.into()))
            });
            assert_eq!(flags.as_ref().ok().map(|f| f.agui_bounded_replay), expected);
            if let Ok(flags) = flags {
                assert!(!flags.agent_event_stream_wake);
            }
        }
    }

    #[test]
    fn event_wake_defaults_and_fallback_are_strict() {
        use super::super::features::FeatureFlags;
        let flags = FeatureFlags::from_lookup(&mut |_| Ok(None)).unwrap();
        assert!(!flags.agent_event_stream_wake);
        assert_eq!(flags.agent_event_stream_fallback.as_millis(), 1000);
        for value in ["100", "1000", "4294967295"] {
            assert_eq!(
                event_fallback(&mut |_| Ok(Some(value.into())))
                    .unwrap()
                    .as_millis(),
                value.parse::<u128>().unwrap()
            );
        }
        for value in [
            "",
            "99",
            "-100",
            "+100",
            " 100",
            "100 ",
            "100.0",
            "4294967296",
        ] {
            assert!(
                event_fallback(&mut |_| Ok(Some(value.into()))).is_err(),
                "{value}"
            );
        }
        assert!(event_fallback(&mut |_| Err("lookup failed".into())).is_err());
        for (value, expected) in [
            ("true", Some(true)),
            ("false", Some(false)),
            ("TRUE", None),
            ("1", None),
        ] {
            let result = FeatureFlags::from_lookup(&mut |key| {
                Ok((key == "CHRONO_AGENT_EVENT_STREAM_WAKE_ENABLED").then(|| value.into()))
            });
            assert_eq!(
                result.ok().map(|flags| flags.agent_event_stream_wake),
                expected
            );
        }
    }

    #[test]
    fn public_stream_admission_is_off_by_default_and_strictly_bounded() {
        assert_eq!(from_lookup(&mut |_| Ok(None)).unwrap(), 0);
        for value in ["0", "1", "64", "4096"] {
            assert_eq!(
                from_lookup(&mut |_| Ok(Some(value.into()))).unwrap(),
                value.parse::<usize>().unwrap()
            );
        }
        for value in [
            "",
            "-1",
            "+1",
            " 1",
            "1 ",
            "true",
            "1.0",
            "4097",
            "9999999999999999999999",
        ] {
            assert!(from_lookup(&mut |_| Ok(Some(value.into()))).is_err());
        }
        assert!(from_lookup(&mut |_| Err("lookup failed".into())).is_err());
    }
}
