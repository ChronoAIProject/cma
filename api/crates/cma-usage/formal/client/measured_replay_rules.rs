use cma_usage::{
    completeness_publication_rules::CompletenessBindings,
    measured_completeness_rules::{MeasuredManifestScope, MeasuredRebuildScope},
    measured_replay_rules::{
        measured_refresh_metric, measured_refresh_stage, measured_replay_scope, MeasuredRefreshStage,
        MeasuredReplayManifest, MeasuredReplayTarget,
    },
};
use vstd::prelude::*;

verus! {

pub fn prior_evidence_precedes_availability_and_the_replacement_is_exact() {
    let initial = measured_refresh_stage(None::<u8>, None::<u8>, false, None::<u8>);
    let missing_both = measured_refresh_stage(Some(1u8), None::<u8>, false, None::<u8>);
    let unavailable = measured_refresh_stage(Some(1u8), Some(2u8), false, None::<u8>);
    let missing_replacement = measured_refresh_stage(Some(1u8), Some(2u8), true, None::<u8>);
    let compare = measured_refresh_stage(Some(1u8), Some(2u8), true, Some(3u8));
    assert(initial is Initial && missing_both is Corrupt && unavailable is Unavailable // checks measured_refresh_stage_rule as measured_refresh_stage with measured_replay_rules::prior_evidence_precedes_availability_and_the_replacement_is_exact in measured_replay_boundary::refresh_first_checks_for_prior_evidence_then_source
        && missing_replacement is Corrupt
        && (compare matches MeasuredRefreshStage::Compare { previous: 2u8, frozen: 3u8 }));
}

pub fn replay_requires_the_original_issuer_sandbox_and_fact_minute() {
    proof { reveal_strlit("issuer"); reveal_strlit("sandbox"); reveal_strlit("other"); }
    let mut manifest = MeasuredReplayManifest {
        scope: MeasuredManifestScope {
            version: 1, hold: None, minute: 60,
            stream: "stream", source: "source", epoch: "epoch", owner: "owner", namespace: "namespace",
            resource: CompletenessBindings { compute: None, compute_generation: None, home: None, home_generation: None },
        },
        fact_minute: 60, issuer: "issuer", sandbox: "sandbox",
    };
    let target = MeasuredReplayTarget {
        scope: MeasuredRebuildScope {
            minute: 60, stream: "stream", source: "source", epoch: "epoch", owner: "owner", namespace: "namespace",
            resource: CompletenessBindings { compute: None, compute_generation: None, home: None, home_generation: None },
        },
        issuer: "issuer", sandbox: "sandbox",
    };
    let matches = measured_replay_scope(&manifest, &target);
    manifest.issuer = "other";
    let wrong_issuer = measured_replay_scope(&manifest, &target);
    manifest.issuer = "issuer";
    manifest.sandbox = "other";
    let wrong_sandbox = measured_replay_scope(&manifest, &target);
    manifest.sandbox = "sandbox";
    manifest.fact_minute = 120;
    let wrong_minute = measured_replay_scope(&manifest, &target);
    assert(matches && !wrong_issuer && !wrong_sandbox && !wrong_minute); // checks measured_replay_scope_rule as measured_replay_scope with measured_replay_rules::replay_requires_the_original_issuer_sandbox_and_fact_minute in measured_replay_boundary::retained_identity_rejects_foreign_issuer_sandbox_and_fact_minute
}

pub fn refresh_coverage_loss_requires_invalidation_before_support() {
    let lost = measured_refresh_metric(3, 2, None, None);
    let unseen = measured_refresh_metric(3, 3, None, Some("0"));
    let withdrawn = measured_refresh_metric(3, 4, Some("0"), None);
    let supported = measured_refresh_metric(u128::MAX, u128::MAX, Some("0"), Some("0"));
    assert(lost is RequireInvalidation && unseen is Retained && withdrawn is RequireInvalidation && supported is CheckSupport); // checks measured_refresh_metric_rule as measured_refresh_metric with measured_replay_rules::refresh_coverage_loss_requires_invalidation_before_support in measured_replay_boundary::refresh_loss_and_preserved_coverage_select_the_original_work
}

}
