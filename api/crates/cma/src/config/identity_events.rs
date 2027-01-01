//! Identity event settings: whether this deployment takes the identity
//! source's signed account events and acts on them, and the secret their
//! signatures are checked with.
const ENABLED: &str = "CHRONO_IDENTITY_EVENTS_ENABLED";
const CREDIT_STOP: &str = "CHRONO_CREDIT_STOP_ENABLED";
const BILLING_SERVICE_ID: &str = "CHRONO_NYXID_SANDBOX_BILLING_SERVICE_ID";
const SHARES: &str = "CHRONO_GUILD_SHARES_ENABLED";
const LAUNCHES: &str = "CHRONO_GUILD_LAUNCH_ENABLED";
/// The secret the identity source issued for this receiver. Only its
/// presence is looked at when configuration is read. The value is read
/// again each time a delivery is verified and is kept nowhere.
const SIGNING_SECRET: &str = "CHRONO_IDENTITY_EVENTS_SIGNING_SECRET";

/// Off unless configured. What the events end are launch grants, which
/// live with shares, so the events cannot be on while shares are off.
///
/// Launches cannot be on without them: a grant is the word of a person who
/// can sign in, and this is how the service learns that they no longer
/// can. Switching launches off does not need this switched off, and a
/// grant given earlier is still ended by an event while it stays on.
///
/// On, the signing secret has to be there, or every delivery would be
/// refused and the source would give up on it after a day.
pub(super) fn from_lookup(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
    shares: bool,
    launches: bool,
) -> Result<bool, String> {
    let enabled = super::features::flag(lookup, ENABLED)?;
    if launches && !enabled {
        return Err(format!("{LAUNCHES} requires {ENABLED}"));
    }
    if !enabled {
        return Ok(false);
    }
    if !shares {
        return Err(format!("{ENABLED} requires {SHARES}"));
    }
    if lookup(SIGNING_SECRET)?.is_none_or(|secret| secret.trim().is_empty()) {
        return Err(format!("{ENABLED} requires {SIGNING_SECRET}"));
    }
    Ok(true)
}

/// Credit hints use the same signing secret, even with Guild notices disabled.
pub(super) fn credit_stop_from_lookup(
    lookup: &mut impl FnMut(&str) -> Result<Option<String>, String>,
) -> Result<Option<String>, String> {
    if !super::features::flag(lookup, CREDIT_STOP)? {
        return Ok(None);
    }
    if lookup(SIGNING_SECRET)?.is_none_or(|secret| secret.trim().is_empty()) {
        return Err(format!("{CREDIT_STOP} requires {SIGNING_SECRET}"));
    }
    let service_id = super::required(lookup, BILLING_SERVICE_ID)?;
    if service_id.len() > 256
        || service_id.trim() != service_id
        || service_id.chars().any(char::is_control)
    {
        return Err(format!(
            "{BILLING_SERVICE_ID} must be a bounded nonempty identity"
        ));
    }
    Ok(Some(service_id))
}

/// The signing secret as the process has it now, or nothing.
pub(crate) fn signing_secret() -> Option<String> {
    std::env::var(SIGNING_SECRET)
        .ok()
        .filter(|secret| !secret.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(
        shares: bool,
        launches: bool,
        enabled: Option<&str>,
        secret: Option<&str>,
    ) -> Result<bool, String> {
        from_lookup(
            &mut |key| {
                Ok(match key {
                    ENABLED => enabled,
                    SIGNING_SECRET => secret,
                    _ => panic!("unexpected configuration key {key}"),
                }
                .map(str::to_owned))
            },
            shares,
            launches,
        )
    }

    #[test]
    fn identity_events_are_off_unless_configured_and_need_shares_and_a_secret() {
        for shares in [false, true] {
            for off in [None, Some("false")] {
                // Off, the secret is not looked at.
                assert_eq!(read(shares, false, off, None), Ok(false));
                assert_eq!(read(shares, false, off, Some("value")), Ok(false));
            }
        }
        assert_eq!(read(true, false, Some("true"), Some("value")), Ok(true));
        assert_eq!(read(true, true, Some("true"), Some("value")), Ok(true));
        let refusal = read(false, false, Some("true"), Some("value")).unwrap_err();
        assert!(refusal.contains(ENABLED) && refusal.contains(SHARES));
        for missing in [None, Some(""), Some("  ")] {
            let refusal = read(true, false, Some("true"), missing).unwrap_err();
            assert!(refusal.contains(ENABLED) && refusal.contains(SIGNING_SECRET));
            // What was configured is never repeated in the refusal.
            assert!(!refusal.contains("value"));
        }
        assert!(read(true, false, Some("yes"), Some("value"))
            .unwrap_err()
            .contains(ENABLED));
    }

    #[test]
    fn launches_cannot_be_on_while_identity_events_are_off() {
        for off in [None, Some("false")] {
            let refusal = read(true, true, off, Some("value")).unwrap_err();
            assert!(refusal.contains(LAUNCHES) && refusal.contains(ENABLED));
        }
        // The other way round is allowed: events on, launches off.
        assert_eq!(read(true, false, Some("true"), Some("value")), Ok(true));
    }
}

#[cfg(test)]
mod credit_tests {
    use super::*;

    #[test]
    fn credit_stop_defaults_off_and_does_not_require_guild_notices() {
        assert_eq!(credit_stop_from_lookup(&mut |_| Ok(None)), Ok(None));
        let enabled = credit_stop_from_lookup(&mut |name| {
            Ok(match name {
                CREDIT_STOP => Some("true".to_owned()),
                SIGNING_SECRET => Some("synthetic".to_owned()),
                BILLING_SERVICE_ID => Some("fixture-billing-id".to_owned()),
                unexpected => panic!("unexpected key {unexpected}"),
            })
        });
        assert_eq!(enabled, Ok(Some("fixture-billing-id".to_owned())));
    }

    #[test]
    fn disabled_credit_stop_does_not_read_standing_credentials() {
        for switch in [None, Some("false")] {
            let configured = credit_stop_from_lookup(&mut |name| {
                assert_eq!(name, CREDIT_STOP);
                Ok(switch.map(str::to_owned))
            });
            assert_eq!(configured, Ok(None));
        }

        let invalid = credit_stop_from_lookup(&mut |name| {
            assert_eq!(name, CREDIT_STOP);
            Ok(Some("yes".into()))
        });
        assert_eq!(invalid, Err(format!("{CREDIT_STOP} must be true or false")));
    }

    #[test]
    fn enabled_credit_stop_requires_the_signing_secret_before_the_service_id() {
        for value in [None, Some(""), Some(" \n ")] {
            let configured = credit_stop_from_lookup(&mut |name| {
                Ok(match name {
                    CREDIT_STOP => Some("true".to_owned()),
                    SIGNING_SECRET => value.map(str::to_owned),
                    unexpected => panic!("unexpected key {unexpected}"),
                })
            });
            assert_eq!(
                configured,
                Err(format!("{CREDIT_STOP} requires {SIGNING_SECRET}"))
            );
        }
    }

    #[test]
    fn credit_stop_preserves_the_configured_billing_identity_and_its_byte_limit() {
        let read = |service_id: Option<&str>| {
            credit_stop_from_lookup(&mut |name| {
                Ok(match name {
                    CREDIT_STOP => Some("true".to_owned()),
                    SIGNING_SECRET => Some("fixture-secret".to_owned()),
                    BILLING_SERVICE_ID => service_id.map(str::to_owned),
                    unexpected => panic!("unexpected key {unexpected}"),
                })
            })
        };
        for id in [
            "Fixture-Billing-Id".to_owned(),
            "x".repeat(256),
            "é".repeat(128),
        ] {
            assert_eq!(read(Some(&id)), Ok(Some(id.clone())));
        }
        for missing in [None, Some(""), Some(" \t")] {
            assert_eq!(
                read(missing),
                Err(format!("{BILLING_SERVICE_ID} is required"))
            );
        }
        for id in [
            "x".repeat(257),
            "é".repeat(129),
            " fixture".into(),
            "fixture ".into(),
            "fixture\nservice".into(),
            "fixture\0service".into(),
        ] {
            let refusal = read(Some(&id)).unwrap_err();
            assert_eq!(
                refusal,
                format!("{BILLING_SERVICE_ID} must be a bounded nonempty identity")
            );
            assert!(!refusal.contains("fixture-secret"));
            assert!(!refusal.contains(&id));
        }
    }
}
