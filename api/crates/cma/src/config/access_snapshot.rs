//! Authorization joins lineage and shares in a snapshot session by default.

#[cfg(test)]
mod tests {
    use crate::config::FeatureFlags;

    const KEY: &str = "CHRONO_ACCESS_SNAPSHOT_SESSION_ENABLED";

    #[test]
    fn access_snapshot_defaults_on_and_can_be_disabled_independently() {
        for (value, expected) in [(None, true), (Some("false"), false), (Some("true"), true)] {
            let flags = FeatureFlags::from_lookup(&mut |key| {
                Ok((key == KEY).then_some(value).flatten().map(str::to_owned))
            })
            .unwrap();
            assert_eq!(flags.access_snapshot_session, expected);
            assert!(flags.single_fence_event_pages);
            assert!(!flags.sandbox_snapshot_reads);
            assert!(!flags.sandbox_batched_reads);
        }
    }

    #[test]
    fn access_snapshot_rejects_invalid_values_and_lookup_failures() {
        for value in ["", "1", "0", "TRUE", "False", " true "] {
            assert_eq!(
                FeatureFlags::from_lookup(&mut |key| Ok((key == KEY).then(|| value.into()))),
                Err(format!("{KEY} must be true or false"))
            );
        }
        assert_eq!(
            FeatureFlags::from_lookup(&mut |key| {
                if key == KEY {
                    Err("lookup failed".into())
                } else {
                    Ok(None)
                }
            }),
            Err("lookup failed".into())
        );
    }
}
