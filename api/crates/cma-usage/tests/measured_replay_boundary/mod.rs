use cma_usage::measured_replay_rules::{measured_refresh_stage, MeasuredRefreshStage};

#[test]
fn refresh_first_checks_for_prior_evidence_then_source() {
    assert!(matches!(
        measured_refresh_stage(None::<u8>, Some(6), false, Some(12)),
        MeasuredRefreshStage::Initial
    ));
    assert!(matches!(
        measured_refresh_stage(Some(1), None::<u8>, false, None::<u8>),
        MeasuredRefreshStage::Corrupt
    ));
    assert!(matches!(
        measured_refresh_stage(Some(1), Some(6), false, None::<u8>),
        MeasuredRefreshStage::Unavailable
    ));
    assert!(matches!(
        measured_refresh_stage(Some(1), Some(6), true, None::<u8>),
        MeasuredRefreshStage::Corrupt
    ));
    assert!(matches!(
        measured_refresh_stage(Some(1), Some(6), true, Some(12)),
        MeasuredRefreshStage::Compare {
            previous: 6,
            frozen: 12
        }
    ));
}

#[test]
fn retained_identity_rejects_foreign_issuer_sandbox_and_fact_minute() {
    use cma_usage::{
        completeness_publication_rules::CompletenessBindings,
        measured_completeness_rules::{MeasuredManifestScope, MeasuredRebuildScope},
        measured_replay_rules::{
            measured_replay_scope, MeasuredReplayManifest, MeasuredReplayTarget,
        },
    };

    let bindings = || CompletenessBindings {
        compute: None,
        compute_generation: None,
        home: Some("retained-home"),
        home_generation: Some("generation"),
    };
    let mut manifest = MeasuredReplayManifest {
        scope: MeasuredManifestScope {
            version: 1,
            hold: None,
            minute: 60,
            stream: "stream",
            source: "source",
            epoch: "epoch",
            owner: "owner",
            namespace: "namespace",
            resource: bindings(),
        },
        fact_minute: 60,
        issuer: "issuer",
        sandbox: "sandbox",
    };
    let target = MeasuredReplayTarget {
        scope: MeasuredRebuildScope {
            minute: 60,
            stream: "stream",
            source: "source",
            epoch: "epoch",
            owner: "owner",
            namespace: "namespace",
            resource: bindings(),
        },
        issuer: "issuer",
        sandbox: "sandbox",
    };
    assert!(measured_replay_scope(&manifest, &target));
    manifest.fact_minute = 120;
    assert!(!measured_replay_scope(&manifest, &target));
    manifest.fact_minute = 60;
    manifest.issuer = "foreign";
    assert!(!measured_replay_scope(&manifest, &target));
    manifest.issuer = "issuer";
    manifest.sandbox = "other";
    assert!(!measured_replay_scope(&manifest, &target));
    manifest.sandbox = "sandbox";
    manifest.scope.hold = Some("");
    assert!(!measured_replay_scope(&manifest, &target));
    manifest.scope.hold = None;
    manifest.scope.resource.home_generation = Some("different");
    assert!(!measured_replay_scope(&manifest, &target));
}

#[test]
fn refresh_loss_and_preserved_coverage_select_the_original_work() {
    use cma_usage::measured_replay_rules::{measured_refresh_metric, MeasuredRefreshMetric};

    assert_eq!(
        measured_refresh_metric(10, 9, None, None),
        MeasuredRefreshMetric::RequireInvalidation
    );
    assert_eq!(
        measured_refresh_metric(10, 10, None, Some("0")),
        MeasuredRefreshMetric::Retained
    );
    assert_eq!(
        measured_refresh_metric(10, 11, Some("0"), None),
        MeasuredRefreshMetric::RequireInvalidation
    );
    assert_eq!(
        measured_refresh_metric(u128::MAX, u128::MAX, Some("0"), Some("0")),
        MeasuredRefreshMetric::CheckSupport
    );
}

#[cfg(feature = "reporting")]
mod retained;
