//! Select the same raw input as the original parser and carry its provenance.

use cma_effective_config::{BundleId, Origin};

pub(super) fn standalone_origin(present: bool) -> Origin {
    if present {
        Origin::Env
    } else {
        Origin::Default
    }
}

pub(super) fn select(
    standalone: Option<String>,
    bundled: Option<&String>,
    id: BundleId,
    observe: impl FnOnce(Origin),
) -> Option<String> {
    observe(match (standalone.is_some(), bundled.is_some()) {
        (true, true) => Origin::StandaloneOverride(id),
        (false, true) => Origin::FeatureBundle(id),
        (present, false) => standalone_origin(present),
    });
    standalone.or_else(|| bundled.cloned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{feature_switches, repository_runtime_images};

    #[test]
    fn source_is_reported_at_selection_even_for_false_or_empty_overrides() {
        const BUNDLE: &str = "CHRONO_FEATURE_SWITCHES";
        const FLAG: &str = "CHRONO_AGENT_INCREMENTAL_TEXT_ENABLED";
        for (standalone, bundle, expected, origin) in [
            (None, None, None, Origin::Default),
            (Some("false"), None, Some("false"), Origin::Env),
            (
                None,
                Some("CHRONO_AGENT_INCREMENTAL_TEXT_ENABLED=true"),
                Some("true"),
                Origin::FeatureBundle(BundleId::FeatureSwitches),
            ),
            (
                Some("false"),
                Some("CHRONO_AGENT_INCREMENTAL_TEXT_ENABLED=true"),
                Some("false"),
                Origin::StandaloneOverride(BundleId::FeatureSwitches),
            ),
            (
                Some(""),
                Some("CHRONO_AGENT_INCREMENTAL_TEXT_ENABLED=true"),
                Some(""),
                Origin::StandaloneOverride(BundleId::FeatureSwitches),
            ),
        ] {
            let mut observations = Vec::new();
            let mut reads = Vec::new();
            let mut lookup = feature_switches::with_observation(
                |key| {
                    reads.push(key.to_owned());
                    Ok(match key {
                        BUNDLE => bundle,
                        FLAG => standalone,
                        other => panic!("unexpected read: {other}"),
                    }
                    .map(str::to_owned))
                },
                [],
                |key, source| observations.push((key.to_owned(), source)),
            )
            .unwrap();
            assert_eq!(lookup(FLAG).unwrap().as_deref(), expected);
            drop(lookup);
            assert_eq!(reads, [BUNDLE, FLAG]);
            assert!(
                observations
                    == [
                        (BUNDLE.into(), standalone_origin(bundle.is_some())),
                        (FLAG.into(), origin),
                    ]
            );
        }
    }

    #[test]
    fn repository_bundle_reports_its_own_source_within_the_original_lookup_order() {
        const BUNDLE: &str = "CHRONO_REPOSITORY_RUNTIME_IMAGES";
        const PUBLIC: &str = "CHRONO_PUBLIC_REPOSITORY_VERIFIED_RUNTIME_IMAGES";
        const MANAGED: &str = "CHRONO_GITHUB_REPOSITORY_RUNTIME_IMAGES";
        let mut observations = Vec::new();
        let mut reads = Vec::new();
        let mut lookup = repository_runtime_images::with_observation(
            |key| {
                reads.push(key.to_owned());
                Ok(match key {
                    BUNDLE => Some(r#"{"public":"public","managed":"managed"}"#.into()),
                    PUBLIC => Some("".into()),
                    MANAGED => None,
                    other => panic!("unexpected read: {other}"),
                })
            },
            |key, origin| observations.push((key.to_owned(), origin)),
        )
        .unwrap();
        assert_eq!(lookup(PUBLIC).unwrap().as_deref(), Some(""));
        assert_eq!(lookup(MANAGED).unwrap().as_deref(), Some("managed"));
        drop(lookup);
        assert_eq!(reads, [BUNDLE, PUBLIC, MANAGED]);
        assert!(
            observations
                == [
                    (BUNDLE.into(), Origin::Env),
                    (
                        PUBLIC.into(),
                        Origin::StandaloneOverride(BundleId::RepositoryRuntimeImages),
                    ),
                    (
                        MANAGED.into(),
                        Origin::FeatureBundle(BundleId::RepositoryRuntimeImages),
                    ),
                ]
        );
    }
}
