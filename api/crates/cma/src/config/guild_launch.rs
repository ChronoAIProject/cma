//! Guild launch settings: whether an owner can let Guild start a shared
//! Agent, how many starts one grant allows, and how long a turn begun
//! under a grant may wait for an approval.
use layer2_core::guild_shares::launch::GuildLaunchPolicy;
use std::{num::NonZeroU32, ops::RangeInclusive, time::Duration};

const ENABLED: &str = "CHRONO_GUILD_LAUNCH_ENABLED";
const SHARES: &str = "CHRONO_GUILD_SHARES_ENABLED";
/// Starts one grant allows in one UTC day. The count returns to zero at
/// 00:00 UTC, not at midnight in the owner's or Guild's time zone.
const DAILY_LIMIT: &str = "CHRONO_GUILD_LAUNCH_DAILY_LIMIT";
/// Starts one grant allows over its whole life.
const TOTAL_LIMIT: &str = "CHRONO_GUILD_LAUNCH_TOTAL_LIMIT";
/// Seconds a turn begun under a grant may wait for one approval before it
/// is stopped. Each approval the turn asks for is timed by itself.
const APPROVAL_WAIT: &str = "CHRONO_GUILD_LAUNCH_APPROVAL_WAIT_SECONDS";
const APPROVAL_WAIT_SECONDS: RangeInclusive<u64> = 60..=3600;

/// Off unless configured. A launch grant is given on a share, so launches
/// cannot be on while shares are off. Turning launches off gives no new
/// grant and starts nothing; ending a grant and stopping what it started
/// do not depend on this switch.
pub(super) fn from_lookup(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    shares: bool,
) -> Result<GuildLaunchPolicy, String> {
    let enabled = super::features::flag(lookup, ENABLED)?;
    if enabled && !shares {
        return Err(format!("{ENABLED} requires {SHARES}"));
    }
    Ok(GuildLaunchPolicy {
        enabled,
        daily_limit: limit(DAILY_LIMIT, lookup(DAILY_LIMIT)?)?,
        total_limit: limit(TOTAL_LIMIT, lookup(TOTAL_LIMIT)?)?,
    })
}

/// The wait has no default, and launches cannot be on without it: a turn
/// whose approval nobody answers would hold its share for as long as the
/// grant lasts. It is read with launches off as well, so a turn begun
/// before they were switched off is still held to it. Switching launches
/// off therefore leaves this set until every turn begun under a grant has
/// ended; removed together with the switch, those turns are no longer timed.
pub(super) fn approval_wait(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    enabled: bool,
) -> Result<Option<Duration>, String> {
    let Some(value) = lookup(APPROVAL_WAIT)? else {
        return if enabled {
            Err(format!("{ENABLED} requires {APPROVAL_WAIT}"))
        } else {
            Ok(None)
        };
    };
    value
        .parse::<u64>()
        .ok()
        .filter(|seconds| {
            value.bytes().all(|byte| byte.is_ascii_digit())
                && APPROVAL_WAIT_SECONDS.contains(seconds)
        })
        .map(|seconds| Some(Duration::from_secs(seconds)))
        .ok_or_else(|| {
            format!(
                "{APPROVAL_WAIT} must be an integer from {} to {}",
                APPROVAL_WAIT_SECONDS.start(),
                APPROVAL_WAIT_SECONDS.end()
            )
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

    fn read(
        shares: bool,
        enabled: Option<&str>,
        daily: Option<&str>,
        total: Option<&str>,
    ) -> Result<GuildLaunchPolicy, String> {
        from_lookup(
            &mut |key| {
                Ok(match key {
                    ENABLED => enabled,
                    DAILY_LIMIT => daily,
                    TOTAL_LIMIT => total,
                    _ => panic!("unexpected configuration key {key}"),
                }
                .map(str::to_owned))
            },
            shares,
        )
    }

    fn parse(
        enabled: Option<&str>,
        daily: Option<&str>,
        total: Option<&str>,
    ) -> Result<GuildLaunchPolicy, String> {
        read(true, enabled, daily, total)
    }

    #[test]
    fn launches_are_off_unless_configured_and_need_shares() {
        for shares in [false, true] {
            for off in [None, Some("false")] {
                assert!(!read(shares, off, Some("5"), Some("20")).unwrap().enabled);
            }
        }
        // On needs no limit to parse: unconfigured limits give no grant.
        assert!(parse(Some("true"), None, None).unwrap().enabled);
        assert!(parse(Some("true"), Some("5"), Some("20")).unwrap().enabled);
        let refusal = read(false, Some("true"), Some("5"), Some("20")).unwrap_err();
        assert!(refusal.contains(ENABLED) && refusal.contains(SHARES));
        assert!(parse(Some("yes"), None, None)
            .unwrap_err()
            .contains(ENABLED));
    }

    #[test]
    fn the_approval_wait_has_no_default_and_launches_need_it() {
        let wait = |enabled, value: Option<&str>| {
            approval_wait(
                &mut |key| {
                    assert_eq!(key, APPROVAL_WAIT);
                    Ok(value.map(str::to_owned))
                },
                enabled,
            )
        };
        let seconds = |value| Ok(Some(Duration::from_secs(value)));
        assert_eq!(wait(false, None), Ok(None));
        let refusal = wait(true, None).unwrap_err();
        assert!(refusal.contains(ENABLED) && refusal.contains(APPROVAL_WAIT));
        // Read with launches off too: a turn already begun is still timed.
        for enabled in [false, true] {
            assert_eq!(wait(enabled, Some("60")), seconds(60));
            assert_eq!(wait(enabled, Some("1800")), seconds(1800));
            assert_eq!(wait(enabled, Some("3600")), seconds(3600));
            for invalid in ["", "0", "59", "3601", "-60", "+60", " 60", "60.0", "1h"] {
                let refusal = wait(enabled, Some(invalid)).unwrap_err();
                assert!(refusal.contains(APPROVAL_WAIT), "{invalid}: {refusal}");
            }
        }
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
