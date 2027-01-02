use super::FeatureFlags;

#[test]
fn automatic_notifications_are_opt_in() {
    const KEY: &str = "CHRONO_AUTOMATIC_NOTIFICATIONS_ENABLED";

    for (value, expected) in [(None, false), (Some("false"), false), (Some("true"), true)] {
        let flags = FeatureFlags::from_lookup(&mut |key| {
            Ok(if key == KEY {
                value.map(str::to_owned)
            } else {
                None
            })
        })
        .unwrap();
        assert_eq!(flags.automatic_notifications, expected);
    }
    let invalid = FeatureFlags::from_lookup(&mut |key| {
        Ok(if key == KEY {
            Some("yes".to_owned())
        } else {
            None
        })
    });
    assert_eq!(invalid.unwrap_err(), format!("{KEY} must be true or false"));
}

#[test]
fn notification_routes_are_opt_in() {
    const KEY: &str = "CHRONO_NOTIFICATIONS_ENABLED";
    for (value, expected) in [(None, false), (Some("false"), false), (Some("true"), true)] {
        let flags = FeatureFlags::from_lookup(&mut |key| {
            Ok(if key == KEY {
                value.map(str::to_owned)
            } else {
                None
            })
        })
        .unwrap();
        assert_eq!(flags.notifications_enabled, expected);
        assert!(!flags.automatic_notifications);
    }
}

#[test]
fn notification_storage_requires_either_enabled_switch() {
    for (manual, automatic, expected) in [
        (false, false, false),
        (false, true, true),
        (true, false, true),
        (true, true, true),
    ] {
        let flags = FeatureFlags::from_lookup(&mut |key| {
            Ok(match key {
                "CHRONO_NOTIFICATIONS_ENABLED" => Some(manual.to_string()),
                "CHRONO_AUTOMATIC_NOTIFICATIONS_ENABLED" => Some(automatic.to_string()),
                _ => None,
            })
        })
        .unwrap();

        assert_eq!(
            crate::config::notifications_storage_required(&flags),
            expected
        );
    }
}
