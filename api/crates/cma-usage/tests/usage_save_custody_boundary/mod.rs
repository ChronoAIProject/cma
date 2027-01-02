use cma_types::{SandboxId, SubjectId};
use cma_usage::{
    sandbox_metrics::Status,
    sandbox_usage::{observe, Observation},
    usage_save_custody_rules::*,
};
use mongodb::bson::doc;

#[test]
fn save_custody_keeps_the_actual_filter_and_authority_flag() {
    let filter = doc! {"lease": 17};
    let acquired = usage_save_custody(Some(&filter), true);
    assert!(acquired.retain_authority_floor);
    assert!(matches!(acquired.write, UsageSaveWrite::Acquisition(selected) if std::ptr::eq(selected, &filter)));
    let legacy = usage_save_custody(Some(&filter), false);
    assert!(!legacy.retain_authority_floor);
    assert!(matches!(legacy.write, UsageSaveWrite::Acquisition(selected) if std::ptr::eq(selected, &filter)));
    let replacement = usage_save_custody::<mongodb::bson::Document>(None, true);
    assert!(!replacement.retain_authority_floor);
    assert!(matches!(replacement.write, UsageSaveWrite::Replacement));
}

#[test]
fn save_fences_each_original_image_field() {
    assert!(usage_save_image_fence(Some(2), Some(2), Some("old"), Some("new")));
    assert!(usage_save_image_fence(Some(2), Some(1), Some("same"), Some("same")));
    assert!(usage_save_image_fence(None, None, None, Some("new")));
    assert!(!usage_save_image_fence(Some(2), Some(2), Some("same"), Some("same")));
}

#[test]
fn source_dispatch_keeps_the_original_retained_state() {
    let id = SandboxId("sbx_fixture".into());
    let owner = SubjectId::new("owner-fixture");
    let input = Observation {
        id: &id,
        owner: &owner,
        name: "fixture",
        status: Status::Active,
        created_at: "2023-11-14T22:13:20Z",
        revision: 7,
        has_runtime: true,
        cpu_millis: 250,
        memory_mib: 512,
        home: None,
    };
    let prior = observe(None, &input, 1, input.created_at, false).unwrap().unwrap().0;
    let revision_only = (prior.source_seq, prior.source_revision + 1);
    let sequence_only = (prior.source_seq + 1, prior.source_revision);
    let same = (prior.source_seq, prior.source_revision);
    for source in [revision_only, sequence_only] {
        assert!(matches!(usage_source_dispatch(Some(&prior), source), UsageSourceDispatch::Rebaseline(state) if std::ptr::eq(state, &prior)));
    }
    assert!(matches!(usage_source_dispatch(Some(&prior), same), UsageSourceDispatch::ReadMode(Some(state)) if std::ptr::eq(state, &prior)));
    assert!(matches!(usage_source_dispatch(None, same), UsageSourceDispatch::ReadMode(None)));
}
