use cma_usage::{
    completeness_contract::Dimension,
    completeness_outcomes::Outcome,
    completeness_publication_rules::{CompletenessBindings, CompletenessResource},
    sandbox_metrics::{BindingKind, ProofStatus, Range},
    sandbox_usage_evidence::MeasuredQuality,
    measured_completeness_rules::*,
};
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};

verus! {

pub fn measured_scope_binds_actual_source_and_closed_minute() {
    proof { reveal_strlit("epoch"); reveal_strlit("other"); }
    let allocated = MeasuredSource { epoch: "epoch", owner: "owner", sandbox: "sandbox" };
    let changed = MeasuredSource { epoch: "other", owner: "owner", sandbox: "sandbox" };
    let exact = measured_source_scope(&allocated, &allocated, 60, 60_000, 120_000);
    let wrong_epoch = measured_source_scope(&allocated, &changed, 60, 60_000, 120_000);
    let short = measured_source_scope(&allocated, &allocated, 60, 60_000, 119_999);
    let far = u64::MAX;
    let overflow = measured_source_scope(&allocated, &allocated, far, 0, 0);
    let skipped = measured_source_scope(&allocated, &changed, far, 0, 0);
    assert(exact.source_matches && !wrong_epoch.source_matches && !short.source_matches // checks measured_source_scope_rule as measured_source_scope with measured_completeness_rules::measured_scope_binds_actual_source_and_closed_minute in measured_rebuild_boundary::source_scope_preserves_legacy_arithmetic_order_and_release_values
        && !overflow.source_matches && overflow.clock_overflow && !skipped.clock_overflow);
}

pub fn only_a_newer_held_mapping_blocks_publication() {
    let newer = MeasuredHold { reason: Some("hold"), mapping_revision: Some(8) };
    let clear = MeasuredHold { reason: None, mapping_revision: Some(8) };
    let refused = newer_measured_hold(&newer, 7);
    let unknown = newer_measured_hold(&clear, 7);
    let same = newer_measured_hold(&newer, 8);
    assert(refused && !unknown && !same); // checks newer_measured_hold_rule as newer_measured_hold with measured_completeness_rules::only_a_newer_held_mapping_blocks_publication in measured_rebuild_boundary::retained_heads_and_manifests_require_exact_custody
}

pub fn measured_hold_needs_both_a_prior_statement_and_a_reason() {
    let absent = measured_hold_write(None::<u8>, Some("held"), -1);
    let clear = measured_hold_write(Some(42u8), None, -1);
    let corrupt = measured_hold_write(Some(42u8), Some("held"), -1);
    let zero = measured_hold_write(Some(42u8), Some("held"), 0);
    assert(absent is Skip && clear is Skip && corrupt is Corrupt // checks measured_hold_write_rule as measured_hold_write with measured_completeness_rules::measured_hold_needs_both_a_prior_statement_and_a_reason in measured_rebuild_boundary::measured_hold_requires_an_existing_statement
        && (zero matches MeasuredHoldWrite::Stage { previous, reason, revision }
            && previous == 42u8 && reason@ == "held"@ && revision == 0));
}

pub fn optional_text_requires_the_original_present_value() {
    proof { reveal_strlit("id"); reveal_strlit("different"); }
    let same = optional_measured_text(Some("id"), Some("id"));
    let changed = optional_measured_text(Some("id"), Some("different"));
    let absent = optional_measured_text(Some("id"), None);
    assert(same && !changed && !absent); // checks optional_measured_text_rule as optional_measured_text with measured_completeness_rules::optional_text_requires_the_original_present_value in measured_rebuild_boundary::retained_heads_and_manifests_require_exact_custody
}

pub fn resource_custody_includes_both_generations() {
    let kept = CompletenessBindings {
        compute: Some("runtime"), compute_generation: Some(17),
        home: Some("home"), home_generation: Some("generation"),
    };
    let replaced = CompletenessBindings { compute_generation: Some(18), ..kept };
    let same = measured_resource_matches(&kept, &kept);
    let other = measured_resource_matches(&kept, &replaced);
    assert(same && !other); // checks measured_resource_matches_rule as measured_resource_matches with measured_completeness_rules::resource_custody_includes_both_generations in measured_rebuild_boundary::retained_heads_and_manifests_require_exact_custody
}

pub fn rebuild_accepts_only_the_same_head_or_a_newer_revision_of_its_fact() {
    proof { reveal_strlit("digest"); reveal_strlit("other"); reveal_strlit("fact"); reveal_strlit("different-fact"); }
    let kept = MeasuredHead {
        fact_id: "fact", revision: 7, event: "event", digest: "digest",
        evidence: "evidence", input_digest: "input",
        resource: CompletenessBindings { compute: None, compute_generation: None, home: None, home_generation: None },
    };
    let replacement = MeasuredHead { digest: "other", resource: CompletenessBindings { compute: None, compute_generation: None, home: None, home_generation: None }, ..kept };
    let successor = MeasuredHead { revision: 8, digest: "other", resource: CompletenessBindings { compute: None, compute_generation: None, home: None, home_generation: None }, ..kept };
    let unrelated = MeasuredHead { fact_id: "different-fact", revision: 9, resource: CompletenessBindings { compute: None, compute_generation: None, home: None, home_generation: None }, ..kept };
    let exact = measured_rebuild_head(&kept, &kept);
    let changed = measured_rebuild_head(&kept, &replacement);
    let advance = measured_rebuild_head(&kept, &successor);
    let wrong_fact = measured_rebuild_head(&kept, &unrelated);
    assert(exact && !changed && advance && !wrong_fact); // checks measured_rebuild_head_rule as measured_rebuild_head with measured_completeness_rules::rebuild_accepts_only_the_same_head_or_a_newer_revision_of_its_fact in measured_rebuild_boundary::retained_heads_and_manifests_require_exact_custody
}

pub fn overlap_uses_whole_half_open_cells(intervals: &[Range])
    requires intervals@ == seq![Range { from: 10, to: 30 }],
{
    let inside = Range { from: 10, to: 30 };
    let outside = Range { from: 10, to: 31 };
    proof {
        assert(intervals@[0] == inside);
        assert(exists |i: int| 0 <= i < intervals@.len() && encloses_cell(#[trigger] intervals@[i], inside));
        assert forall |i: int| 0 <= i < intervals@.len() implies !encloses_cell(#[trigger] intervals@[i], outside) by {
            assert(i == 0);
        }
    }
    let covered = measured_any_contains(intervals, inside);
    let beyond = measured_any_contains(intervals, outside);
    assert(covered && !beyond); // checks measured_any_contains_rule as measured_any_contains with measured_completeness_rules::overlap_uses_whole_half_open_cells in measured_rebuild_boundary::only_unclaimed_measured_ranges_are_residual
}

pub fn residual_requires_physical_coverage_without_lifecycle_ownership(
    physical: &[Range], lifecycle: &[Range],
)
    requires
        physical@ == seq![Range { from: 10, to: 50 }],
        lifecycle@ == seq![Range { from: 15, to: 25 }],
{
    let bucket = Range { from: 10, to: 70 };
    let unclaimed = Range { from: 25, to: 50 };
    let claimed = Range { from: 15, to: 25 };
    proof {
        assert(physical@[0] == Range { from: 10, to: 50 });
        assert(lifecycle@[0] == claimed);
        assert(exists |i: int| 0 <= i < physical@.len() && encloses_cell(#[trigger] physical@[i], unclaimed));
        assert(exists |i: int| 0 <= i < lifecycle@.len() && encloses_cell(#[trigger] lifecycle@[i], claimed));
        assert forall |i: int| 0 <= i < lifecycle@.len() implies !encloses_cell(#[trigger] lifecycle@[i], unclaimed) by {
            assert(i == 0);
        }
    }
    let residual = measured_residual_cell(physical, lifecycle, bucket, unclaimed);
    let owned = measured_residual_cell(physical, lifecycle, bucket, claimed);
    let empty = measured_residual_cell(physical, lifecycle, bucket, Range { from: 30, to: 30 });
    assert(residual && !owned && !empty); // checks measured_residual_cell_rule as measured_residual_cell with measured_completeness_rules::residual_requires_physical_coverage_without_lifecycle_ownership in measured_rebuild_boundary::only_unclaimed_measured_ranges_are_residual
}

pub fn partition_emits_the_unowned_second_only(physical: &[Range], owned: &[Range])
    requires physical@ == seq![Range { from: 7, to: 14 }],
        owned@ == seq![Range { from: 10, to: 11 }],
{
    let bucket = Range { from: 10, to: 11 };
    let empty: &[Range] = &[];
    let unowned = measured_residual_ranges(physical, empty, bucket);
    let removed = measured_residual_ranges(physical, owned, bucket);
    proof {
        assert(physical@[0] == Range { from: 7, to: 14 });
        assert(owned@[0] == Range { from: 10, to: 11 });
        assert(contains_second(physical@, 10));
        assert(contains_second(owned@, 10));
        assert(empty@.len() == 0);
        assert(measured_residual_second(physical@, empty@, 10));
        assert(!measured_residual_second(physical@, owned@, 10));
        assert(measured_residual_second(physical@, empty@, 10)
            ==> contains_second(unowned@, 10));
        if removed@.len() > 0 {
            assert(removed@[0].from == 10 && removed@[0].to == 11);
            assert(contains_second(removed@, 10));
        }
        if unowned@.len() > 1 {
            assert(unowned@[0].from == 10 && unowned@[0].to == 11);
            assert(unowned@[1].from == 10 && unowned@[1].to == 11);
            assert(unowned@[0].to < unowned@[1].from);
        }
    }
    assert(unowned@ == seq![Range { from: 10, to: 11 }] && removed@.len() == 0); // checks measured_residual_ranges_rule as measured_residual_ranges with measured_completeness_rules::partition_emits_the_unowned_second_only in measured_rebuild_boundary::only_unclaimed_measured_ranges_are_residual
}

pub fn manifest_cannot_reassign_the_retained_fact() {
    proof { reveal_strlit("owner"); reveal_strlit("other"); }
    let claim = MeasuredRebuildScope {
        minute: 60, stream: "stream", source: "source", epoch: "epoch", owner: "owner", namespace: "namespace",
        resource: CompletenessBindings { compute: None, compute_generation: None, home: None, home_generation: None },
    };
    let stored = MeasuredManifestScope {
        version: 1, hold: None, minute: 60, stream: "stream", source: "source",
        epoch: "epoch", owner: "owner", namespace: "namespace",
        resource: CompletenessBindings { compute: None, compute_generation: None, home: None, home_generation: None },
    };
    let changed = MeasuredManifestScope { owner: "other", resource: CompletenessBindings { compute: None, compute_generation: None, home: None, home_generation: None }, ..stored };
    let held = MeasuredManifestScope { hold: Some("hold"), resource: CompletenessBindings { compute: None, compute_generation: None, home: None, home_generation: None }, ..stored };
    let same = measured_manifest_scope(&stored, &claim);
    let reassigned = measured_manifest_scope(&changed, &claim);
    let refresh_hold = measured_manifest_scope(&held, &claim);
    assert(same && !reassigned && !refresh_hold); // checks measured_manifest_scope_rule as measured_manifest_scope with measured_completeness_rules::manifest_cannot_reassign_the_retained_fact in measured_rebuild_boundary::retained_heads_and_manifests_require_exact_custody
}

pub fn both_the_revision_and_digest_bind_the_capture() {
    proof { reveal_strlit("digest"); reveal_strlit("other"); }
    let capture = (7u64, "digest");
    let revision = |value: &(u64, &str)| -> (result: u64)
        ensures result == value.0
    { value.0 };
    let digest = |value: &(u64, &str)| -> (result: Result<String, u8>)
        ensures result is Ok && result->Ok_0@ == value.1@
    { Ok(value.1.to_owned()) };
    let unavailable = |_value: &(u64, &str)| -> (result: Result<String, u8>)
        ensures result == Err(19)
    { Err(19) };
    let correct = measured_capture_digest(&capture, 7, "digest", revision, digest);
    let changed = measured_capture_digest(&capture, 7, "other", revision, digest);
    let wrong_revision = measured_capture_digest(&capture, 8, "digest", revision, unavailable);
    let failed = measured_capture_digest(&capture, 7, "digest", revision, unavailable);
    assert(correct == Ok(true) && changed == Ok(false) && wrong_revision == Ok(false) && failed == Err(19)); // checks measured_capture_digest_rule as measured_capture_digest with measured_completeness_rules::both_the_revision_and_digest_bind_the_capture in measured_rebuild_boundary::capture_checks_revision_before_reading_the_original_bytes
}

pub fn observed_without_quantity_keeps_the_original_quality() {
    let absent = measured_metric_quality(MeasuredQuality::Observed, None);
    let zero = measured_metric_quality(MeasuredQuality::Observed, Some("0"));
    let missing = measured_metric_quality(MeasuredQuality::Missing, Some("0"));
    assert(absent is Observed && zero is ObservedZero && missing is Missing); // checks measured_metric_quality_rule as measured_metric_quality with measured_completeness_rules::observed_without_quantity_keeps_the_original_quality in measured_rebuild_boundary::measured_binding_quality_and_retry_keep_the_original_case
}

pub fn source_dimension_selects_the_original_binding_lane() {
    let cpu = measured_binding_kind(Dimension::Cpu);
    let memory = measured_binding_kind(Dimension::Memory);
    let disk = measured_binding_kind(Dimension::Disk);
    assert(cpu is Compute && memory is Compute && disk is Home); // checks measured_binding_kind_rule as measured_binding_kind with measured_completeness_rules::source_dimension_selects_the_original_binding_lane in measured_rebuild_boundary::measured_binding_quality_and_retry_keep_the_original_case
}

pub fn binding_scope_checks_actual_owner_and_incarnation_kind() {
    proof { reveal_strlit("owner"); reveal_strlit("other"); }
    let expected = MeasuredBindingScope { kind: BindingKind::Compute, sandbox: "sandbox", owner: "owner" };
    let wrong = MeasuredBindingScope { kind: BindingKind::Compute, sandbox: "sandbox", owner: "other" };
    let home = MeasuredBindingScope { kind: BindingKind::Home, sandbox: "sandbox", owner: "owner" };
    let exact = measured_binding_scope(&expected, &expected);
    let changed = measured_binding_scope(&wrong, &expected);
    let wrong_kind = measured_binding_scope(&home, &expected);
    assert(exact && !changed && !wrong_kind); // checks measured_binding_scope_rule as measured_binding_scope with measured_completeness_rules::binding_scope_checks_actual_owner_and_incarnation_kind in measured_rebuild_boundary::measured_binding_quality_and_retry_keep_the_original_case
}

pub fn only_verified_binding_supplies_physical_extent() {
    let keys = MeasuredBindingScope { kind: BindingKind::Home, sandbox: "sandbox", owner: "owner" };
    let verified = measured_physical_binding(&keys, &keys, ProofStatus::Verified);
    let unattributed = measured_physical_binding(&keys, &keys, ProofStatus::Unattributed);
    assert(verified && !unattributed); // checks measured_physical_binding_rule as measured_physical_binding with measured_completeness_rules::only_verified_binding_supplies_physical_extent in measured_rebuild_boundary::measured_binding_quality_and_retry_keep_the_original_case
}

pub fn binding_revisions_keep_only_the_matching_scope_and_order() {
    proof { reveal_strlit("owner"); reveal_strlit("other"); }
    let expected = MeasuredBindingScope { kind: BindingKind::Compute, sandbox: "sandbox", owner: "owner" };
    let entries = [
        MeasuredBindingRevision { scope: MeasuredBindingScope { kind: BindingKind::Compute, sandbox: "sandbox", owner: "owner" }, revision: 9 },
        MeasuredBindingRevision { scope: MeasuredBindingScope { kind: BindingKind::Compute, sandbox: "sandbox", owner: "other" }, revision: 6 },
        MeasuredBindingRevision { scope: MeasuredBindingScope { kind: BindingKind::Compute, sandbox: "sandbox", owner: "owner" }, revision: 2 },
        MeasuredBindingRevision { scope: MeasuredBindingScope { kind: BindingKind::Compute, sandbox: "sandbox", owner: "owner" }, revision: 9 },
    ];
    let selected = measured_binding_revisions(&entries, &expected);
    proof {
        assert(entries@[0].revision == 9 && entries@[2].revision == 2);
        assert(measured_binding_scope_rule(&entries@[0].scope, &expected, true));
        assert(measured_binding_scope_rule(&entries@[2].scope, &expected, true));
        assert(selected_binding_revision(entries@, &expected, 4, 9));
        assert(selected_binding_revision(entries@, &expected, 4, 2));
        assert(!selected_binding_revision(entries@, &expected, 4, 6)) by {
            if selected_binding_revision(entries@, &expected, 4, 6) {
                let i = choose |i: int| 0 <= i < 4 && i < entries@.len()
                    && (#[trigger] entries@[i]).revision == 6
                    && measured_binding_scope_rule(&entries@[i].scope, &expected, true);
                assert(i == 1);
                assert(entries@[1].scope.owner@ != expected.owner@);
            }
        }
    }
    assert(selected@.contains(9) && selected@.contains(2) && !selected@.contains(6)); // checks measured_binding_revisions_rule as measured_binding_revisions with measured_completeness_rules::binding_revisions_keep_only_the_matching_scope_and_order in measured_rebuild_boundary::binding_revisions_match_legacy_sort_and_dedup
    assert(forall |i: int, j: int| 0 <= i < j < selected@.len() ==> (#[trigger] selected@[i]) < (#[trigger] selected@[j]));
}

pub fn wrong_source_precedes_timeline_change() {
    proof { reveal_strlit("actual"); reveal_strlit("foreign"); }
    let actual = MeasuredSource { epoch: "epoch", owner: "actual", sandbox: "sandbox" };
    let foreign = MeasuredSource { epoch: "epoch", owner: "foreign", sandbox: "sandbox" };
    let bounds = Range { from: 60_000, to: 120_000 };
    let wrong = measured_stage_scope(&foreign, &actual, 60, bounds, 3, 2);
    let changed = measured_stage_scope(&actual, &actual, 60, bounds, 3, 2);
    let ready = measured_stage_scope(&actual, &actual, 60, bounds, 2, 2);
    assert(wrong.0 is SourceMismatch && changed.0 is TimelineChanged && !ready.1 // checks measured_stage_scope_rule as measured_stage_scope with measured_completeness_rules::wrong_source_precedes_timeline_change in measured_rebuild_boundary::staging_refuses_scope_before_timeline_changes
        && (ready.0 matches MeasuredStageScope::Ready(bucket) && bucket.from == 60 && bucket.to == 120));
}

pub fn measured_stage_reasons_preserve_hold_and_retry_distinction() {
    let foreign = measured_stage_outcome(MeasuredStageScope::SourceMismatch);
    let gap = measured_stage_outcome(MeasuredStageScope::TimelineChanged);
    let bucket = Range { from: 60, to: 120 };
    let ready = measured_stage_outcome(MeasuredStageScope::Ready(bucket));
    assert(ready == Ok(bucket) // checks measured_stage_outcome_rule as measured_stage_outcome with measured_completeness_rules::measured_stage_reasons_preserve_hold_and_retry_distinction in measured_rebuild_boundary::publication_requires_a_revision_and_retained_digest
        && (foreign matches Err(Outcome::Held(reason)) && reason@ == "source_scope_mismatch"@)
        && (gap matches Err(Outcome::Retry(reason)) && reason@ == "timeline_count_changed"@));
}

pub fn measured_position_keeps_the_retained_predecessor() {
    let accepted = measured_publish_position(0, Some("previous"));
    let negative = measured_publish_position(-1, Some("previous"));
    let missing = measured_publish_position(3, None);
    assert(negative.is_none() && missing.is_none() // checks measured_publish_position_rule as measured_publish_position with measured_completeness_rules::measured_position_keeps_the_retained_predecessor in measured_rebuild_boundary::publication_requires_a_revision_and_retained_digest
        && (accepted matches Some(position) && position.revision == 0 && position.digest@ == "previous"@));
}

pub fn selected_resource_keeps_the_generation_of_the_requested_dimension() {
    let both = CompletenessBindings {
        compute: Some("runtime"), compute_generation: Some(7),
        home: Some("home"), home_generation: Some("generation"),
    };
    let incomplete = CompletenessBindings {
        compute: Some("runtime"), compute_generation: None,
        home: Some("home"), home_generation: Some("generation"),
    };
    let cpu = measured_selected_resource(Dimension::Cpu, &both);
    let disk = measured_selected_resource(Dimension::Disk, &both);
    let memory = measured_selected_resource(Dimension::Memory, &incomplete);
    assert((cpu matches CompletenessResource::Compute { id, generation } && id@ == "runtime"@ && generation == 7) // checks measured_selected_resource_rule as measured_selected_resource with measured_completeness_rules::selected_resource_keeps_the_generation_of_the_requested_dimension in measured_rebuild_boundary::measured_binding_quality_and_retry_keep_the_original_case
        && (disk matches CompletenessResource::Home { id, generation } && id@ == "home"@ && generation@ == "generation"@)
        && memory is None);
}

pub fn contribution_rejects_absent_and_replaced_resources() {
    proof { reveal_strlit("7"); reveal_strlit("8"); }
    let exact = measured_same_contribution(Some(("runtime", "7")), "runtime", "7");
    let replaced = measured_same_contribution(Some(("runtime", "7")), "runtime", "8");
    let absent = measured_same_contribution(None, "runtime", "7");
    assert(exact && !replaced && !absent); // checks measured_same_contribution_rule as measured_same_contribution with measured_completeness_rules::contribution_rejects_absent_and_replaced_resources in measured_rebuild_boundary::measured_binding_quality_and_retry_keep_the_original_case
}

pub fn measured_metric_slots_preserve_the_wire_order() {
    let slots = measured_metric_slots();
    assert(slots@ == seq![(Dimension::Cpu, 0usize), (Dimension::Memory, 1usize), (Dimension::Disk, 2usize)]); // checks measured_metric_slots_rule as measured_metric_slots with measured_completeness_rules::measured_metric_slots_preserve_the_wire_order in measured_rebuild_boundary::measured_contribution_order_and_scope_are_exact
}

pub fn only_a_matching_dimension_updates_or_holds_its_contribution() {
    proof { reveal_strlit("runtime"); reveal_strlit("7"); reveal_strlit("8"); }
    let row = MeasuredContribution {
        dimension: Dimension::Cpu, id: "runtime", generation: "7",
        interval_ms: Range { from: 1_250, to: 3_501 },
    };
    let skipped = measured_contribution_plan(Dimension::Disk, &row, Some(("runtime", "8")));
    let held = measured_contribution_plan(Dimension::Cpu, &row, Some(("runtime", "8")));
    let updated = measured_contribution_plan(Dimension::Cpu, &row, Some(("runtime", "7")));
    assert(skipped is Skip && held is Hold && (updated matches MeasuredContributionAction::Update(range) && range.from == 1 && range.to == 3)); // checks measured_contribution_plan_rule as measured_contribution_plan with measured_completeness_rules::only_a_matching_dimension_updates_or_holds_its_contribution in measured_rebuild_boundary::measured_contribution_order_and_scope_are_exact
}

pub fn measured_extent_counts_each_half_open_range_and_detects_overflow(
    lifecycle: &[Range], residual: &[Range], overflowing: &[Range],
)
    requires lifecycle@ == seq![Range { from: 3, to: 7 }, Range { from: 8, to: 7 }],
        residual@ == seq![Range { from: 7, to: 10 }],
        overflowing@ == seq![Range { from: 0, to: u64::MAX }],
{
    proof {
        reveal_with_fuel(measured_range_seconds, 4);
        assert(lifecycle@.drop_first() =~= seq![Range { from: 8, to: 7 }]);
        assert(lifecycle@.drop_first().drop_first() =~= seq![]);
        assert(residual@.drop_first() =~= seq![]);
        assert(overflowing@.drop_first() =~= seq![]);
    }
    let exact = measured_extent_millis(lifecycle, residual);
    let overflow = measured_extent_millis(lifecycle, overflowing);
    assert(exact == Some(7_000) && overflow.is_none()); // checks measured_extent_millis_rule as measured_extent_millis with measured_completeness_rules::measured_extent_counts_each_half_open_range_and_detects_overflow in measured_rebuild_boundary::only_unclaimed_measured_ranges_are_residual
}

pub fn measured_extent_uses_canonical_text() {
    proof { reveal_strlit("1000"); reveal_strlit("01000"); }
    let exact = measured_extent_matches("1000", "1000");
    let padded = measured_extent_matches("1000", "01000");
    assert(exact && !padded); // checks measured_extent_matches_rule as measured_extent_matches with measured_completeness_rules::measured_extent_uses_canonical_text in measured_rebuild_boundary::measured_binding_quality_and_retry_keep_the_original_case
}

pub fn measured_record_absence_keeps_its_exact_retry_reason() {
    let allocated = measured_record_ready::<u8>(MeasuredRecordRead::AllocatedStatement(None));
    let frozen = measured_record_ready::<u8>(MeasuredRecordRead::FrozenFact(None));
    let resource = measured_record_ready::<u8>(MeasuredRecordRead::ResidualResource(None));
    let manifest = measured_record_ready::<u8>(MeasuredRecordRead::RetainedManifest(None));
    let available = measured_record_ready(MeasuredRecordRead::RetainedManifest(Some(9u8)));
    assert(available == Ok(9u8) // checks measured_record_ready_rule as measured_record_ready with measured_completeness_rules::measured_record_absence_keeps_its_exact_retry_reason in measured_rebuild_boundary::missing_records_and_refresh_holds_keep_separate_retry_reasons
        && (allocated matches Err(Outcome::Retry(reason)) && reason@ == "allocated_statement_pending"@)
        && (frozen matches Err(Outcome::Retry(reason)) && reason@ == "measured_manifest_missing"@)
        && (resource matches Err(Outcome::Retry(reason)) && reason@ == "residual_resource_missing"@)
        && (manifest matches Err(Outcome::Retry(reason)) && reason@ == "retained_manifest_pending"@));
}

pub fn refresh_hold_always_stops_the_retained_rebuild() {
    let hold = measured_refresh_wait(Some(7u8));
    let vacant = measured_refresh_wait::<u8>(None);
    assert(vacant.is_none() && (hold matches Some(Outcome::Retry(reason)) && reason@ == "refresh_hold_pending"@)); // checks measured_refresh_wait_rule as measured_refresh_wait with measured_completeness_rules::refresh_hold_always_stops_the_retained_rebuild in measured_rebuild_boundary::missing_records_and_refresh_holds_keep_separate_retry_reasons
}

pub fn only_retry_sets_the_minute_rebuild_deadline() {
    let retry = measured_rebuild_write(Outcome::Retry("pending"));
    let held = measured_rebuild_write(Outcome::Held("hold"));
    let staged = measured_rebuild_write(Outcome::Staged);
    assert((retry matches MeasuredRebuildWrite::Upsert { delay_ms } && delay_ms == 60_000) // checks measured_rebuild_write_rule as measured_rebuild_write with measured_completeness_rules::only_retry_sets_the_minute_rebuild_deadline in measured_rebuild_boundary::measured_binding_quality_and_retry_keep_the_original_case
        && held is Delete && staged is Delete);
}

pub fn rebuild_coordinates_distinguish_bad_storage_from_bad_scope(
    source: &str,
    malformed: &str,
)
    requires source.spec_bytes() == seq![
        b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'-',
        b'0', b'0', b'0', b'0', b'-', b'4', b'0', b'0', b'0', b'-',
        b'0', b'0', b'0', b'0', b'-', b'0', b'0', b'0', b'0', b'0',
        b'0', b'0', b'0', b'0', b'0', b'0', b'1'
    ],
    malformed.spec_bytes().len() != 36,
{
    proof {
        use cma_usage::measured_completeness_rules::measured_id_byte;
        assert(source.spec_bytes().len() == 36);
        assert forall |i: int| 0 <= i < 36 implies measured_id_byte(i, #[trigger] source.spec_bytes()[i]) by {
            if i == 8 || i == 13 || i == 18 || i == 23 {
                assert(source.spec_bytes()[i] == b'-');
            } else if i == 14 {
                assert(source.spec_bytes()[i] == b'4');
            } else if i == 35 {
                assert(source.spec_bytes()[i] == b'1');
            } else {
                assert(source.spec_bytes()[i] == b'0');
            }
        }
    }
    let valid = measured_rebuild_coordinate(Some(source), Some(120));
    let missing = measured_rebuild_coordinate(Some(source), None);
    let negative = measured_rebuild_coordinate(Some(malformed), Some(-60));
    let invalid_id = measured_rebuild_coordinate(Some(malformed), Some(120));
    let partial = measured_rebuild_coordinate(Some(source), Some(121));
    assert((valid matches MeasuredRebuildCoordinate::Ready { source: accepted, minute } // checks measured_rebuild_coordinate_rule as measured_rebuild_coordinate with measured_completeness_rules::rebuild_coordinates_distinguish_bad_storage_from_bad_scope in measured_rebuild_boundary::rebuild_coordinates_keep_the_stored_error_precedence
            && accepted@ == source@ && minute == 120)
        && missing is Unavailable && negative is Unavailable
        && invalid_id is Corrupt && partial is Corrupt);
}

pub fn rebuild_queue_key_keeps_prefix_slashes_and_fixed_lower_hex() {
    proof {
        reveal_strlit("ns");
        reveal_strlit("source");
        reveal_strlit("ns/source/");
        assert("ns"@ + seq!['/'] + "source"@ + seq!['/'] =~= "ns/source/"@);
        assert(((0x1au64 >> 60u32) & 15u64) == 0u64) by(bit_vector);
        assert(((0x1au64 >> 4u32) & 15u64) == 1u64) by(bit_vector);
        assert(((0x1au64 >> 0u32) & 15u64) == 10u64) by(bit_vector);
    }
    let key = measured_rebuild_key("ns", "source", 0x1a);
    assert(key@.len() == 26 && key@.take(10) == "ns/source/"@ && key@[10] == '0' && key@[24] == '1' && key@[25] == 'a'); // checks measured_rebuild_key_rule as measured_rebuild_key with measured_completeness_rules::rebuild_queue_key_keeps_prefix_slashes_and_fixed_lower_hex in measured_rebuild_boundary::rebuild_key_keeps_legacy_bytes_and_fixed_lower_hex
}

pub fn rebuild_queue_key_requires_the_exact_single_field() {
    proof { reveal_strlit("namespace/source/000000000000003c"); reveal_strlit("different"); }
    let id = "namespace/source/000000000000003c";
    let valid = measured_rebuild_stored_key(1, Some(id), id);
    let extra = measured_rebuild_stored_key(2, Some(id), id);
    let missing = measured_rebuild_stored_key(1, None, id);
    let wrong = measured_rebuild_stored_key(1, Some("different"), id);
    assert(valid && !extra && !missing && !wrong); // checks measured_rebuild_stored_key_rule as measured_rebuild_stored_key with measured_completeness_rules::rebuild_queue_key_requires_the_exact_single_field in measured_rebuild_boundary::projected_rebuild_id_matches_the_original_bson_comparison
}

pub fn rebuild_scan_stays_inside_the_namespace_interval() {
    proof { reveal_strlit("/"); reveal_strlit("0"); }
    let disabled = measured_rebuild_scan(false);
    let enabled = measured_rebuild_scan(true);
    assert(disabled.is_none() && (enabled matches Some(scan) // checks measured_rebuild_scan_rule as measured_rebuild_scan with measured_completeness_rules::rebuild_scan_stays_inside_the_namespace_interval in measured_rebuild_boundary::rebuild_scan_and_deadlines_keep_the_existing_boundaries
        && scan.lower_suffix@ == "/"@ && scan.upper_suffix@ == "0"@));
}

pub fn rebuild_failed_work_precedes_failed_release() {
    let both = measured_rebuild_finish(Err(17u8), Err(23u8));
    let release_only = measured_rebuild_finish(Ok(()), Err(23u8));
    let work_only = measured_rebuild_finish(Err(17u8), Ok(()));
    let complete = measured_rebuild_finish::<u8>(Ok(()), Ok(()));
    assert(both == Err(17u8) && release_only == Err(23u8) // checks measured_rebuild_finish_rule as measured_rebuild_finish with measured_completeness_rules::rebuild_failed_work_precedes_failed_release in measured_rebuild_boundary::rebuild_keeps_the_first_error_after_attempting_release
        && work_only == Err(17u8) && complete == Ok(()));
}

pub fn measured_rebuild_keeps_both_delays_and_legacy_overflow() {
    let normal = measured_rebuild_due(1_000, 60_000);
    let contention = measured_rebuild_due(1_000, 30_000);
    let maximum = measured_rebuild_due(i64::MAX - 30_000, 30_000);
    let overflow = measured_rebuild_due(i64::MAX, 30_000);
    assert(normal == (61_000, false) && contention == (31_000, false) // checks measured_rebuild_due_rule as measured_rebuild_due with measured_completeness_rules::measured_rebuild_keeps_both_delays_and_legacy_overflow in measured_rebuild_boundary::rebuild_scan_and_deadlines_keep_the_existing_boundaries
        && maximum == (i64::MAX, false) && overflow.0 as int == i64::MIN as int + 29_999 && overflow.1);
}

}
