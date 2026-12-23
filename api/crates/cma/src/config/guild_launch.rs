//! Guild launch settings. Launches cannot be enabled in this version: a
//! started launch could not yet be stopped when its grant ends.
use layer2_core::guild_shares::launch::GuildLaunchPolicy;
use std::num::NonZeroU32;

const ENABLED: &str = "CHRONO_GUILD_LAUNCH_ENABLED";
/// Starts one grant allows in one UTC day. The count returns to zero at
/// 00:00 UTC, not at midnight in the owner's or Guild's time zone.
const DAILY_LIMIT: &str = "CHRONO_GUILD_LAUNCH_DAILY_LIMIT";
/// Starts one grant allows over its whole life.
const TOTAL_LIMIT: &str = "CHRONO_GUILD_LAUNCH_TOTAL_LIMIT";

pub(super) fn from_lookup(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
) -> Result<GuildLaunchPolicy, String> {
    if super::features::flag(lookup, ENABLED)? {
        return Err(format!(
            "{ENABLED} cannot be true in this version: a Guild launch cannot yet be stopped when its grant ends"
        ));
    }
    Ok(GuildLaunchPolicy {
        enabled: false,
        daily_limit: limit(DAILY_LIMIT, lookup(DAILY_LIMIT)?)?,
        total_limit: limit(TOTAL_LIMIT, lookup(TOTAL_LIMIT)?)?,
    })
}

/// Unset stays unset. Neither limit has a default, and no grant is given
/// until both are configured.
fn limit(key: &str, value: Option<String>) -> Result<Option<NonZeroU32>, String> {
    value
        .map(|value| {
            value
                .parse::<NonZeroU32>()
                .ok()
                .filter(|_| value.bytes().all(|byte| byte.is_ascii_digit()))
                .ok_or_else(|| format!("{key} must be an integer from 1 to {}", u32::MAX))
        })
        .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(
        enabled: Option<&str>,
        daily: Option<&str>,
        total: Option<&str>,
    ) -> Result<GuildLaunchPolicy, String> {
        from_lookup(&mut |key| {
            Ok(match key {
                ENABLED => enabled,
                DAILY_LIMIT => daily,
                TOTAL_LIMIT => total,
                _ => panic!("unexpected configuration key {key}"),
            }
            .map(str::to_owned))
        })
    }

    #[test]
    fn launches_cannot_be_enabled_in_this_version() {
        for off in [None, Some("false")] {
            assert!(!parse(off, Some("5"), Some("20")).unwrap().enabled);
        }
        let refusal = parse(Some("true"), Some("5"), Some("20")).unwrap_err();
        assert!(refusal.contains(ENABLED) && refusal.contains("cannot be true in this version"));
        assert!(parse(Some("yes"), None, None)
            .unwrap_err()
            .contains(ENABLED));
    }

    #[test]
    fn limits_have_no_default_and_must_be_positive_integers() {
        let limits = |daily, total| {
            let policy = parse(None, daily, total).unwrap();
            (
                policy.daily_limit.map(NonZeroU32::get),
                policy.total_limit.map(NonZeroU32::get),
            )
        };
        assert_eq!(limits(None, None), (None, None));
        assert_eq!(limits(Some("5"), None), (Some(5), None));
        assert_eq!(limits(None, Some("20")), (None, Some(20)));
        assert_eq!(
            limits(Some("1"), Some("4294967295")),
            (Some(1), Some(u32::MAX))
        );
        for invalid in ["", "0", "-1", "+1", " 2", "2.0", "4294967296", "many"] {
            assert!(parse(None, Some(invalid), Some("20"))
                .unwrap_err()
                .contains(DAILY_LIMIT));
            assert!(parse(None, Some("5"), Some(invalid))
                .unwrap_err()
                .contains(TOTAL_LIMIT));
        }
    }
}
