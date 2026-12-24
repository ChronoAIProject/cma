//! Guild launch settings: whether an owner can let Guild start a shared
//! Agent, and how many starts one grant allows.
use layer2_core::guild_shares::launch::GuildLaunchPolicy;
use std::num::NonZeroU32;

const ENABLED: &str = "CHRONO_GUILD_LAUNCH_ENABLED";
const SHARES: &str = "CHRONO_GUILD_SHARES_ENABLED";
/// Starts one grant allows in one UTC day. The count returns to zero at
/// 00:00 UTC, not at midnight in the owner's or Guild's time zone.
const DAILY_LIMIT: &str = "CHRONO_GUILD_LAUNCH_DAILY_LIMIT";
/// Starts one grant allows over its whole life.
const TOTAL_LIMIT: &str = "CHRONO_GUILD_LAUNCH_TOTAL_LIMIT";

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
